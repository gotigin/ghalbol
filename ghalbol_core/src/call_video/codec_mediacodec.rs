//! Android NDK `AMediaCodec` H.264 encode/decode (I420 in, Annex-B bitstream like OpenH264).
//!
//! `create_h264_codecs()` uses these on Android; [`AndroidEncoder`] and [`AndroidDecoder`] switch
//! to OpenH264 on any failure. MediaCodec speaks Annex-B in both directions, like OpenH264.

use std::ffi::CString;
use std::os::raw::{c_char, c_void};
use std::ptr::null_mut;

use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};
use super::codec_h264::{DEFAULT_BITRATE_BPS, H264Decoder, H264Encoder, annexb_has_keyframe};
use super::h264_nal::{find_nal, sps_picture_size};
use super::i420_downscale_max_edge;

const MIME_AVC: &str = "video/avc";
/// How long to wait for a free input buffer, and for the picture that was just put in.
const TIMEOUT_US: i64 = 20_000;
const MIN_BITRATE_BPS: u32 = 100_000;
const BITRATE_MODE_CBR: i32 = 2;
/// Largest side the software encoder can keep up with on a phone.
const SOFTWARE_MAX_EDGE: u32 = 640;
const DEFAULT_FPS: i32 = 30;
/// The receiver asks for a keyframe when it needs one; regular ones only cost picture quality.
const IFRAME_INTERVAL_SEC: i32 = 10;

const COLOR_YUV420_PLANAR: i32 = 19;
const COLOR_YUV420_SEMIPLANAR: i32 = 21;

const BUFFER_FLAG_KEY_FRAME: u32 = 1;
const BUFFER_FLAG_CODEC_CONFIG: u32 = 2;

const AMEDIACODEC_CONFIGURE_FLAG_ENCODE: u32 = 1;

const AMEDIA_OK: i32 = 0;

const INFO_TRY_AGAIN_LATER: isize = -1;
const INFO_OUTPUT_BUFFERS_CHANGED: isize = -2;
const INFO_OUTPUT_FORMAT_CHANGED: isize = -3;

#[repr(C)]
struct AMediaCodec {
    _unused: [u8; 0],
}
#[repr(C)]
struct AMediaFormat {
    _unused: [u8; 0],
}
#[repr(C)]
struct AMediaCodecBufferInfo {
    offset: i32,
    size: i32,
    presentation_time_us: i64,
    flags: u32,
}

#[link(name = "mediandk")]
unsafe extern "C" {
    fn AMediaCodec_createEncoderByType(name: *const c_char) -> *mut AMediaCodec;
    fn AMediaCodec_createDecoderByType(name: *const c_char) -> *mut AMediaCodec;
    fn AMediaCodec_delete(codec: *mut AMediaCodec);

    fn AMediaCodec_configure(
        codec: *mut AMediaCodec,
        format: *mut AMediaFormat,
        surface: *mut c_void,
        crypto: *mut c_void,
        flags: u32,
    ) -> i32;
    fn AMediaCodec_start(codec: *mut AMediaCodec) -> i32;
    fn AMediaCodec_stop(codec: *mut AMediaCodec) -> i32;

    fn AMediaCodec_dequeueInputBuffer(codec: *mut AMediaCodec, timeout_us: i64) -> isize;
    fn AMediaCodec_queueInputBuffer(
        codec: *mut AMediaCodec,
        index: isize,
        offset: usize,
        size: usize,
        time_us: u64,
        flags: u32,
    ) -> i32;
    fn AMediaCodec_getInputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        out_size: *mut usize,
    ) -> *mut u8;

    fn AMediaCodec_dequeueOutputBuffer(
        codec: *mut AMediaCodec,
        info: *mut AMediaCodecBufferInfo,
        timeout_us: i64,
    ) -> isize;
    fn AMediaCodec_getOutputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        out_size: *mut usize,
    ) -> *mut u8;
    fn AMediaCodec_releaseOutputBuffer(codec: *mut AMediaCodec, index: isize, render: bool)
    -> i32;

    fn AMediaCodec_getOutputFormat(codec: *mut AMediaCodec) -> *mut AMediaFormat;
    fn AMediaCodec_setParameters(codec: *mut AMediaCodec, params: *mut AMediaFormat) -> i32;

    fn AMediaFormat_new() -> *mut AMediaFormat;
    fn AMediaFormat_delete(format: *mut AMediaFormat);
    fn AMediaFormat_setString(format: *mut AMediaFormat, name: *const c_char, value: *const c_char);
    fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
    fn AMediaFormat_setBuffer(
        format: *mut AMediaFormat,
        name: *const c_char,
        data: *const c_void,
        size: usize,
    );
    fn AMediaFormat_getInt32(format: *mut AMediaFormat, name: *const c_char, out: *mut i32)
    -> bool;
}

fn key(s: &'static str) -> CString {
    CString::new(s).expect("static format key")
}

fn media_err(op: &str, st: i32) -> String {
    format!("mediacodec {op}: status {st}")
}

fn i420_len(width: usize, height: usize) -> usize {
    width * height + 2 * ((width / 2) * (height / 2))
}

fn delete_codec(codec: *mut AMediaCodec) {
    if codec.is_null() {
        return;
    }
    unsafe {
        let _ = AMediaCodec_stop(codec);
        AMediaCodec_delete(codec);
    }
}

/// MediaCodec's AVC `csd-0` / `csd-1` are the SPS / PPS **with** an Annex-B start code.
fn csd_with_start_code(nal: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + nal.len());
    v.extend_from_slice(&[0, 0, 0, 1]);
    v.extend_from_slice(nal);
    v
}

fn mime_format(width: i32, height: i32, bitrate: i32, color: Option<i32>) -> *mut AMediaFormat {
    unsafe {
        let format = AMediaFormat_new();
        let mime = CString::new(MIME_AVC).unwrap();
        AMediaFormat_setString(format, key("mime").as_ptr(), mime.as_ptr());
        AMediaFormat_setInt32(format, key("width").as_ptr(), width);
        AMediaFormat_setInt32(format, key("height").as_ptr(), height);
        AMediaFormat_setInt32(format, key("bitrate").as_ptr(), bitrate);
        AMediaFormat_setInt32(format, key("frame-rate").as_ptr(), DEFAULT_FPS);
        AMediaFormat_setInt32(format, key("i-frame-interval").as_ptr(), IFRAME_INTERVAL_SEC);
        if let Some(c) = color {
            AMediaFormat_setInt32(format, key("color-format").as_ptr(), c);
        }
        format
    }
}

/// I420 → NV12 (Y plane, then interleaved U/V) for encoders that only take semi-planar input.
fn i420_to_nv12(width: usize, height: usize, src: &[u8], dst: &mut [u8]) {
    let y = width * height;
    let c = (width / 2) * (height / 2);
    dst[..y].copy_from_slice(&src[..y]);
    let (u, v) = (&src[y..y + c], &src[y + c..y + 2 * c]);
    for ((uv, u), v) in dst[y..].chunks_exact_mut(2).zip(u).zip(v) {
        uv[0] = *u;
        uv[1] = *v;
    }
}

/// Decoder output (semi-planar, `stride` x `slice_height` layout) → tight I420.
/// `None` when the buffer is smaller than the layout says (never index past it).
fn nv12_to_i420(
    width: usize,
    height: usize,
    src: &[u8],
    stride: usize,
    slice_height: usize,
) -> Option<Vec<u8>> {
    let (cw, ch) = (width / 2, height / 2);
    let uv_plane = stride.checked_mul(slice_height)?;
    let need = uv_plane.checked_add(stride.checked_mul(ch.saturating_sub(1))?)?
        .checked_add(cw * 2)?;
    if stride < width || src.len() < need {
        return None;
    }
    let mut out = vec![0u8; i420_len(width, height)];
    for row in 0..height {
        let s = row * stride;
        out[row * width..(row + 1) * width].copy_from_slice(&src[s..s + width]);
    }
    let (us, vs) = out[width * height..].split_at_mut(cw * ch);
    // Codec memory is often uncached: copy each row once instead of reading it byte by byte.
    let mut uv = vec![0u8; cw * 2];
    for row in 0..ch {
        uv.copy_from_slice(&src[uv_plane + row * stride..][..cw * 2]);
        let (us, vs) = (&mut us[row * cw..][..cw], &mut vs[row * cw..][..cw]);
        for ((uv, u), v) in uv.chunks_exact(2).zip(us).zip(vs) {
            *u = uv[0];
            *v = uv[1];
        }
    }
    Some(out)
}

/// Decoder output (planar, `stride` x `slice_height`, chroma stride `stride / 2`) → tight I420.
fn planar_to_i420(
    width: usize,
    height: usize,
    src: &[u8],
    stride: usize,
    slice_height: usize,
) -> Option<Vec<u8>> {
    let (cw, ch) = (width / 2, height / 2);
    let c_stride = stride / 2;
    let y_size = stride.checked_mul(slice_height)?;
    let c_size = c_stride.checked_mul(slice_height / 2)?;
    if stride < width || src.len() < y_size + c_size + c_stride * ch.saturating_sub(1) + cw {
        return None;
    }
    let mut out = vec![0u8; i420_len(width, height)];
    for row in 0..height {
        let s = row * stride;
        out[row * width..(row + 1) * width].copy_from_slice(&src[s..s + width]);
    }
    let u_out = width * height;
    let v_out = u_out + cw * ch;
    for row in 0..ch {
        let u = y_size + row * c_stride;
        let v = y_size + c_size + row * c_stride;
        out[u_out + row * cw..u_out + (row + 1) * cw].copy_from_slice(&src[u..u + cw]);
        out[v_out + row * cw..v_out + (row + 1) * cw].copy_from_slice(&src[v..v + cw]);
    }
    Some(out)
}

struct MediaCodecH264Encoder {
    codec: *mut AMediaCodec,
    width: u32,
    height: u32,
    bitrate_bps: u32,
    /// Presentation time of the newest picture put in: its capture time, so that the encoder
    /// shares its bitrate out over the pictures that really come.
    pts_us: u64,
    started: bool,
    /// Input is NV12 (semi-planar) instead of I420 (planar).
    nv12_input: bool,
    /// Last codec-config output (SPS + PPS, Annex-B). Prepended to keyframes that lack it,
    /// so a peer joining at any IDR can start decoding.
    csd: Vec<u8>,
}

// NDK codec handles are used only on the call video encode thread.
unsafe impl Send for MediaCodecH264Encoder {}

impl MediaCodecH264Encoder {
    /// Opened by the first frame, which gives the picture size.
    fn new() -> Self {
        Self {
            codec: null_mut(),
            width: 0,
            height: 0,
            bitrate_bps: DEFAULT_BITRATE_BPS,
            pts_us: 0,
            started: false,
            nv12_input: false,
            csd: Vec::new(),
        }
    }

    fn try_configure(
        codec: *mut AMediaCodec,
        width: u32,
        height: u32,
        bitrate_bps: u32,
        color: i32,
        constant_bitrate: bool,
    ) -> i32 {
        let format = mime_format(
            width as i32,
            height as i32,
            bitrate_bps.max(MIN_BITRATE_BPS) as i32,
            Some(color),
        );
        if constant_bitrate {
            unsafe {
                AMediaFormat_setInt32(format, key("bitrate-mode").as_ptr(), BITRATE_MODE_CBR);
            }
        }
        let st = unsafe {
            AMediaCodec_configure(
                codec,
                format,
                null_mut(),
                null_mut(),
                AMEDIACODEC_CONFIGURE_FLAG_ENCODE,
            )
        };
        unsafe {
            AMediaFormat_delete(format);
        }
        st
    }

    /// Planar I420 first (no conversion), then NV12. `COLOR_FormatYUV420Flexible` is not
    /// used: its byte layout is device-specific and we would have to read it back per frame.
    fn open_encoder(
        width: u32,
        height: u32,
        bitrate_bps: u32,
    ) -> Result<(*mut AMediaCodec, bool), String> {
        let mime = CString::new(MIME_AVC).map_err(|e| e.to_string())?;
        let mut status = AMEDIA_OK;
        for (color, nv12) in [(COLOR_YUV420_PLANAR, false), (COLOR_YUV420_SEMIPLANAR, true)] {
            // Constant bitrate keeps the send queue short, but not every encoder offers it.
            for constant in [true, false] {
                // A codec that refused one format takes no other: start from a fresh one.
                let codec = unsafe { AMediaCodec_createEncoderByType(mime.as_ptr()) };
                if codec.is_null() {
                    return Err("mediacodec: create H.264 encoder failed".to_string());
                }
                status = Self::try_configure(codec, width, height, bitrate_bps, color, constant);
                if status == AMEDIA_OK {
                    return Ok((codec, nv12));
                }
                delete_codec(codec);
            }
        }
        Err(media_err("configure encoder (I420 and NV12 refused)", status))
    }

    fn configure_start(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("mediacodec encoder: width/height must be non-zero and even".to_string());
        }
        if self.started {
            delete_codec(self.codec);
            self.codec = null_mut();
            self.started = false;
        }
        let (codec, nv12) = Self::open_encoder(width, height, self.bitrate_bps)?;
        let st = unsafe { AMediaCodec_start(codec) };
        if st != AMEDIA_OK {
            delete_codec(codec);
            return Err(media_err("start encoder", st));
        }
        self.codec = codec;
        self.width = width;
        self.height = height;
        self.nv12_input = nv12;
        self.started = true;
        self.pts_us = 0;
        self.csd.clear();
        crate::p2p::native_log::info(
            "call_video",
            format!("hardware encoder {width}x{height} nv12={nv12} bps={}", self.bitrate_bps),
        );
        Ok(())
    }

    fn set_int_param(&mut self, name: &'static str, value: i32) -> Result<(), String> {
        unsafe {
            let params = AMediaFormat_new();
            AMediaFormat_setInt32(params, key(name).as_ptr(), value);
            let st = AMediaCodec_setParameters(self.codec, params);
            AMediaFormat_delete(params);
            if st != AMEDIA_OK {
                return Err(media_err(name, st));
            }
        }
        Ok(())
    }

    /// Pictures the encoder has finished (already Annex-B on Android), waiting up to `wait_us`
    /// for the first one.
    fn drain_output(&mut self, wait_us: i64) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        let mut pictures = Vec::new();
        loop {
            let mut info = AMediaCodecBufferInfo {
                offset: 0,
                size: 0,
                presentation_time_us: 0,
                flags: 0,
            };
            let wait = if pictures.is_empty() { wait_us } else { 0 };
            let idx = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, wait) };
            match idx {
                INFO_TRY_AGAIN_LATER => return Ok(pictures),
                INFO_OUTPUT_BUFFERS_CHANGED | INFO_OUTPUT_FORMAT_CHANGED => continue,
                _ if idx < 0 => return Err(format!("mediacodec encoder dequeue out: {idx}")),
                _ => {}
            }
            let mut data = Vec::new();
            unsafe {
                let mut sz = 0usize;
                let ptr = AMediaCodec_getOutputBuffer(self.codec, idx as usize, &mut sz);
                let off = info.offset.max(0) as usize;
                let len = info.size.max(0) as usize;
                if !ptr.is_null() && len > 0 && off.saturating_add(len) <= sz {
                    data = std::slice::from_raw_parts(ptr.add(off), len).to_vec();
                }
                let _ = AMediaCodec_releaseOutputBuffer(self.codec, idx, false);
            }
            if info.flags & BUFFER_FLAG_CODEC_CONFIG != 0 {
                self.csd = data;
                continue;
            }
            if data.is_empty() {
                continue;
            }
            let keyframe =
                info.flags & BUFFER_FLAG_KEY_FRAME != 0 || annexb_has_keyframe(&data);
            if keyframe && find_nal(&data, 7).is_none() {
                data.splice(0..0, self.csd.iter().copied());
            }
            let captured = (info.presentation_time_us / 1_000) as u32;
            pictures.push((captured, EncodedVideoFrame { keyframe, data }));
        }
    }
}

impl Drop for MediaCodecH264Encoder {
    fn drop(&mut self) {
        delete_codec(self.codec);
        self.codec = null_mut();
    }
}

impl VideoEncoder for MediaCodecH264Encoder {
    fn encode(
        &mut self,
        frame: &RawVideoFrame,
        force_keyframe: bool,
        captured: u32,
    ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        let w = frame.width;
        let h = frame.height;
        if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
            return Err("mediacodec encoder: width/height must be non-zero and even".to_string());
        }
        let expected = i420_len(w as usize, h as usize);
        if frame.data.len() != expected {
            return Err(format!(
                "mediacodec encoder: expected {expected} I420 bytes for {w}x{h}, got {}",
                frame.data.len()
            ));
        }
        if !self.started || w != self.width || h != self.height {
            self.configure_start(w, h)?;
        }
        if force_keyframe {
            self.set_int_param("request-sync", 0)?;
        }
        let idx = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, TIMEOUT_US) };
        if idx == INFO_TRY_AGAIN_LATER {
            // Busy: skip this picture. A requested keyframe comes with the next one.
            return self.drain_output(0);
        }
        if idx < 0 {
            return Err(format!("mediacodec encoder dequeue in: {idx}"));
        }
        unsafe {
            let mut cap = 0usize;
            let ptr = AMediaCodec_getInputBuffer(self.codec, idx as usize, &mut cap);
            if ptr.is_null() || cap < expected {
                return Err("mediacodec encoder: input buffer too small".to_string());
            }
            let dst = std::slice::from_raw_parts_mut(ptr, expected);
            if self.nv12_input {
                i420_to_nv12(w as usize, h as usize, &frame.data, dst);
            } else {
                dst.copy_from_slice(&frame.data);
            }
            // Encoders want times that rise.
            self.pts_us = (u64::from(captured) * 1_000).max(self.pts_us + 1);
            let st = AMediaCodec_queueInputBuffer(self.codec, idx, 0, expected, self.pts_us, 0);
            if st != AMEDIA_OK {
                return Err(media_err("queueInputBuffer", st));
            }
        }
        self.drain_output(TIMEOUT_US)
    }

    fn set_rate(&mut self, bps: u32, _fps: u32) -> Result<(), String> {
        self.bitrate_bps = bps;
        if !self.started {
            return Ok(());
        }
        // Live change first; only rebuild the codec when the device refuses it.
        if self.set_int_param("video-bitrate", bps.max(MIN_BITRATE_BPS) as i32).is_ok() {
            return Ok(());
        }
        self.configure_start(self.width, self.height)
    }
}

struct MediaCodecH264Decoder {
    codec: *mut AMediaCodec,
    /// Parameter set and picture size the codec was opened for.
    sps: Vec<u8>,
    size: (usize, usize),
    pts_us: u64,
    logged: bool,
}

// NDK codec handles are used only on the call video decode thread.
unsafe impl Send for MediaCodecH264Decoder {}

impl MediaCodecH264Decoder {
    /// Opened by the first keyframe, which carries the picture size.
    fn new() -> Self {
        Self {
            codec: null_mut(),
            sps: Vec::new(),
            size: (0, 0),
            pts_us: 0,
            logged: false,
        }
    }

    /// Open the codec for this keyframe, again when the peer changed the picture size.
    fn open_for(&mut self, keyframe: &[u8]) -> Result<(), String> {
        let (Some(sps), Some(pps)) = (find_nal(keyframe, 7), find_nal(keyframe, 8)) else {
            return if self.codec.is_null() {
                Err("mediacodec decoder: keyframe missing SPS/PPS".to_string())
            } else {
                Ok(())
            };
        };
        if !self.codec.is_null() && self.sps == sps {
            return Ok(());
        }
        let size = sps_picture_size(sps)
            .ok_or_else(|| "mediacodec decoder: unknown picture size".to_string())?;
        delete_codec(std::mem::replace(&mut self.codec, null_mut()));
        let mime = CString::new(MIME_AVC).map_err(|e| e.to_string())?;
        let codec = unsafe { AMediaCodec_createDecoderByType(mime.as_ptr()) };
        if codec.is_null() {
            return Err("mediacodec: create H.264 decoder failed".to_string());
        }
        let (csd0, csd1) = (csd_with_start_code(sps), csd_with_start_code(pps));
        let format = mime_format(size.0 as i32, size.1 as i32, DEFAULT_BITRATE_BPS as i32, None);
        let status = unsafe {
            for (name, csd) in [("csd-0", &csd0), ("csd-1", &csd1)] {
                AMediaFormat_setBuffer(
                    format,
                    key(name).as_ptr(),
                    csd.as_ptr() as *const c_void,
                    csd.len(),
                );
            }
            // Android 11+: give each picture back at once. Older versions ignore it.
            AMediaFormat_setInt32(format, key("low-latency").as_ptr(), 1);
            let mut status = AMediaCodec_configure(codec, format, null_mut(), null_mut(), 0);
            AMediaFormat_delete(format);
            if status == AMEDIA_OK {
                status = AMediaCodec_start(codec);
            }
            status
        };
        if status != AMEDIA_OK {
            delete_codec(codec);
            return Err(media_err("open decoder", status));
        }
        self.codec = codec;
        self.sps = sps.to_vec();
        self.size = size;
        self.logged = false;
        Ok(())
    }

    /// Newest finished picture, if any.
    fn drain_picture(&mut self) -> Result<Option<RawVideoFrame>, String> {
        let mut newest = None;
        loop {
            let mut info = AMediaCodecBufferInfo {
                offset: 0,
                size: 0,
                presentation_time_us: 0,
                flags: 0,
            };
            let idx = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, 0) };
            match idx {
                INFO_TRY_AGAIN_LATER => return Ok(newest),
                INFO_OUTPUT_BUFFERS_CHANGED | INFO_OUTPUT_FORMAT_CHANGED => continue,
                _ if idx < 0 => return Err(format!("mediacodec decoder dequeue out: {idx}")),
                _ => {}
            }
            let picture = unsafe {
                let mut buf_sz = 0usize;
                let ptr = AMediaCodec_getOutputBuffer(self.codec, idx as usize, &mut buf_sz);
                let off = info.offset.max(0) as usize;
                let sz = info.size.max(0) as usize;
                let picture = if ptr.is_null() || sz == 0 || off.saturating_add(sz) > buf_sz {
                    None
                } else {
                    Some(self.read_picture(std::slice::from_raw_parts(ptr.add(off), sz)))
                };
                let _ = AMediaCodec_releaseOutputBuffer(self.codec, idx, false);
                picture
            };
            if let Some(picture) = picture {
                newest = Some(picture?);
            }
        }
    }

    fn read_picture(&mut self, buf: &[u8]) -> Result<RawVideoFrame, String> {
        let get = |format, name| {
            let mut v = 0i32;
            let found = unsafe { AMediaFormat_getInt32(format, key(name).as_ptr(), &mut v) };
            if found { v.max(0) as usize } else { 0 }
        };
        let format = unsafe { AMediaCodec_getOutputFormat(self.codec) };
        let color = get(format, "color-format") as i32;
        let mut stride = get(format, "stride");
        if stride == 0 {
            stride = get(format, "width");
        }
        let mut slice_height = get(format, "slice-height");
        unsafe {
            AMediaFormat_delete(format);
        }
        let (w, h) = (self.size.0 & !1, self.size.1 & !1);
        let stride = stride.max(w);
        if slice_height < h {
            // Not reported: the buffer length tells how many rows were padded in.
            slice_height = (buf.len() * 2 / 3 / stride).max(h);
        }
        if !self.logged {
            self.logged = true;
            crate::p2p::native_log::info(
                "call_video",
                format!(
                    "hardware decoder {w}x{h} color={color} stride={stride} rows={slice_height} bytes={}",
                    buf.len()
                ),
            );
        }
        let data = match color {
            COLOR_YUV420_PLANAR => planar_to_i420(w, h, buf, stride, slice_height),
            _ => nv12_to_i420(w, h, buf, stride, slice_height),
        }
        .ok_or_else(|| {
            format!("mediacodec decoder: {} bytes too small for {w}x{h}", buf.len())
        })?;
        Ok(RawVideoFrame {
            width: w as u32,
            height: h as u32,
            data,
        })
    }
}

impl Drop for MediaCodecH264Decoder {
    fn drop(&mut self) {
        delete_codec(self.codec);
        self.codec = null_mut();
    }
}

impl VideoDecoder for MediaCodecH264Decoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
        if frame.data.is_empty() {
            return Ok(None);
        }
        if frame.keyframe {
            self.open_for(&frame.data)?;
        }
        if self.codec.is_null() {
            return Ok(None);
        }
        let mut shown = None;
        // Every coded picture has to go in, or the ones after it break.
        let mut tries = 0;
        let idx = loop {
            let idx = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, TIMEOUT_US) };
            if idx != INFO_TRY_AGAIN_LATER {
                break idx;
            }
            tries += 1;
            if tries > 25 {
                return Err("mediacodec decoder: stuck".to_string());
            }
            shown = self.drain_picture()?.or(shown);
        };
        if idx < 0 {
            return Err(format!("mediacodec decoder dequeue in: {idx}"));
        }
        unsafe {
            let mut cap = 0usize;
            let ptr = AMediaCodec_getInputBuffer(self.codec, idx as usize, &mut cap);
            if ptr.is_null() || cap < frame.data.len() {
                return Err("mediacodec decoder: input buffer too small".to_string());
            }
            std::ptr::copy_nonoverlapping(frame.data.as_ptr(), ptr, frame.data.len());
            let st =
                AMediaCodec_queueInputBuffer(self.codec, idx, 0, frame.data.len(), self.pts_us, 0);
            if st != AMEDIA_OK {
                return Err(media_err("decoder queueInputBuffer", st));
            }
        }
        self.pts_us += 1_000_000 / DEFAULT_FPS as u64;
        Ok(self.drain_picture()?.or(shown))
    }

    fn poll(&mut self) -> Result<Option<RawVideoFrame>, String> {
        if self.codec.is_null() {
            return Ok(None);
        }
        self.drain_picture()
    }
}

/// Hardware encoder; OpenH264 with a smaller picture when the hardware refuses.
pub struct AndroidEncoder {
    hardware: Option<MediaCodecH264Encoder>,
    software: H264Encoder,
}

impl AndroidEncoder {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            hardware: Some(MediaCodecH264Encoder::new()),
            software: H264Encoder::new()?,
        })
    }
}

impl VideoEncoder for AndroidEncoder {
    fn encode(
        &mut self,
        frame: &RawVideoFrame,
        force_keyframe: bool,
        captured: u32,
    ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        if let Some(hardware) = &mut self.hardware {
            match hardware.encode(frame, force_keyframe, captured) {
                Ok(pictures) => return Ok(pictures),
                Err(e) => {
                    crate::p2p::native_log::warn("call_video", format!("{e}; using OpenH264"));
                    self.hardware = None;
                }
            }
        }
        self.software
            .encode(&i420_downscale_max_edge(frame, SOFTWARE_MAX_EDGE), force_keyframe, captured)
    }

    fn set_rate(&mut self, bps: u32, fps: u32) -> Result<(), String> {
        match &mut self.hardware {
            Some(hardware) => hardware.set_rate(bps, fps),
            None => self.software.set_rate(bps, fps),
        }
    }
}

/// Hardware decoder; OpenH264 from the next keyframe on when the hardware fails.
pub struct AndroidDecoder {
    hardware: Option<MediaCodecH264Decoder>,
    software: H264Decoder,
}

impl AndroidDecoder {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            hardware: Some(MediaCodecH264Decoder::new()),
            software: H264Decoder::new()?,
        })
    }
}

impl VideoDecoder for AndroidDecoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
        if let Some(hardware) = &mut self.hardware {
            match hardware.decode(frame) {
                Ok(picture) => return Ok(picture),
                Err(e) => {
                    crate::p2p::native_log::warn("call_video", format!("{e}; using OpenH264"));
                    self.hardware = None;
                }
            }
        }
        self.software.decode(frame)
    }

    fn poll(&mut self) -> Result<Option<RawVideoFrame>, String> {
        let Some(hardware) = &mut self.hardware else {
            return Ok(None);
        };
        let picture = hardware.poll();
        if picture.is_err() {
            self.hardware = None;
        }
        picture
    }
}
