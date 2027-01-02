//! Apple's VideoToolbox H.264 encode/decode (I420 in and out, Annex-B bitstream like OpenH264).
//!
//! `create_h264_codecs()` uses these on iPhone and Mac; [`super::recover`] switches to OpenH264 on
//! any failure. VideoToolbox wants each NAL unit with its length in front instead of a start code,
//! and the parameter sets apart from the pictures, so both are changed over here.
//!
//! The samples pass through as they are: they are declared as video range, which is also what a
//! stream that says nothing means, so neither side converts them.

use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Mutex, PoisonError};

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex, kCMBlockBufferAssureMemoryNowFlag,
    kCMTimeInvalid, kCMVideoCodecType_H264,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_video_toolbox::{
    VTCompressionSession, VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTEncodeInfoFlags, VTSessionSetProperty,
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_ProfileLevel, kVTCompressionPropertyKey_RealTime,
    kVTEncodeFrameOptionKey_ForceKeyFrame, kVTInvalidSessionErr,
    kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel,
};

use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};
use super::codec_h264::{DEFAULT_BITRATE_BPS, annexb_has_keyframe};
use super::h264_nal::{find_nal, nals};

const START_CODE: [u8; 4] = [0, 0, 0, 1];
const MIN_BITRATE_BPS: u32 = 100_000;
const DEFAULT_FPS: u32 = 30;
/// The receiver asks for a keyframe when it needs one; regular ones only cost picture quality.
const KEYFRAME_INTERVAL_SEC: u32 = 10;
/// Milliseconds.
const TIMESCALE: i32 = 1_000;

/// What the callbacks of a session leave for the thread that waits for them.
struct Out<T>(Mutex<Vec<Result<T, String>>>);

impl<T> Out<T> {
    fn new() -> Box<Self> {
        Box::new(Self(Mutex::new(Vec::new())))
    }

    fn put(&self, item: Result<T, String>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(item);
    }

    fn take(&self) -> Result<Vec<T>, String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
            .into_iter()
            .collect()
    }

    fn address(&self) -> *mut c_void {
        std::ptr::from_ref(self).cast_mut().cast()
    }
}

fn check(what: &str, status: i32) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("videotoolbox {what}: status {status}")) }
}

fn pixel_format() -> CFRetained<CFDictionary<CFString, CFType>> {
    let format = CFNumber::new_i32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange as i32);
    CFDictionary::from_slices(&[unsafe { kCVPixelBufferPixelFormatTypeKey }], &[&**format])
}

struct Compression {
    session: CFRetained<VTCompressionSession>,
    /// Outlives the session, whose callback writes to it.
    out: Box<Out<(u32, EncodedVideoFrame)>>,
}

impl Drop for Compression {
    fn drop(&mut self) {
        // No callback runs after this.
        unsafe { self.session.invalidate() };
    }
}

impl Compression {
    fn open(width: u32, height: u32) -> Result<Self, String> {
        // Gives each picture back at once and keeps to the bitrate picture by picture. Written out,
        // as its name in the library is newer than the oldest system we run on.
        let low_latency = CFDictionary::<CFString, CFType>::from_slices(
            &[&CFString::from_static_str("EnableLowLatencyRateControl")],
            &[CFBoolean::new(true)],
        );
        // Not every device has it, the simulated ones for example.
        Self::open_as(width, height, Some(low_latency.as_opaque()))
            .or_else(|_| Self::open_as(width, height, None))
    }

    fn open_as(width: u32, height: u32, kind: Option<&CFDictionary>) -> Result<Self, String> {
        let out = Out::new();
        let mut session = null_mut();
        let status = unsafe {
            VTCompressionSession::create(
                None,
                width as i32,
                height as i32,
                kCMVideoCodecType_H264,
                kind,
                Some(pixel_format().as_opaque()),
                None,
                Some(picture_coded),
                out.address(),
                NonNull::from(&mut session),
            )
        };
        check("open encoder", status)?;
        let session = NonNull::new(session).ok_or("videotoolbox: no encoder")?;
        let this = Self { session: unsafe { CFRetained::from_raw(session) }, out };
        unsafe {
            this.set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(true))?;
            this.set(kVTCompressionPropertyKey_AllowFrameReordering, CFBoolean::new(false))?;
            this.set(
                kVTCompressionPropertyKey_ProfileLevel,
                kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel,
            )?;
        }
        Ok(this)
    }

    fn set(&self, key: &CFString, value: &CFType) -> Result<(), String> {
        check("set encoder", unsafe { VTSessionSetProperty(&self.session, key, Some(value)) })
    }

    fn set_rate(&self, bps: u32, fps: u32) -> Result<(), String> {
        let number = |n: u32| CFNumber::new_i32(n.min(i32::MAX as u32) as i32);
        unsafe {
            self.set(kVTCompressionPropertyKey_AverageBitRate, &number(bps.max(MIN_BITRATE_BPS)))?;
            self.set(kVTCompressionPropertyKey_ExpectedFrameRate, &number(fps))?;
            self.set(
                kVTCompressionPropertyKey_MaxKeyFrameInterval,
                &number(fps * KEYFRAME_INTERVAL_SEC),
            )
        }
    }

    /// The status is VideoToolbox's own, so that the caller can tell a lost session.
    fn encode(&self, frame: &RawVideoFrame, keyframe: bool, captured: u32, time: i64) -> i32 {
        let Some(pool) = (unsafe { self.session.pixel_buffer_pool() }) else {
            return kVTInvalidSessionErr;
        };
        let mut buffer: *mut CVPixelBuffer = null_mut();
        let status =
            unsafe { CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut buffer)) };
        let Some(buffer) = NonNull::new(buffer).filter(|_| status == 0) else {
            return if status == 0 { kVTInvalidSessionErr } else { status };
        };
        let buffer: CFRetained<CVPixelBuffer> = unsafe { CFRetained::from_raw(buffer) };
        let status = fill(&buffer, frame);
        if status != 0 {
            return status;
        }
        let options = keyframe.then(|| {
            CFDictionary::<CFString, CFType>::from_slices(
                &[unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }],
                &[CFBoolean::new(true)],
            )
        });
        unsafe {
            let status = self.session.encode_frame(
                &buffer,
                CMTime::new(time, TIMESCALE),
                kCMTimeInvalid,
                options.as_ref().map(|o| o.as_opaque()),
                captured as usize as *mut c_void,
                null_mut(),
            );
            if status != 0 { status } else { self.session.complete_frames(kCMTimeInvalid) }
        }
    }
}

/// Copy an I420 picture into Apple's buffer, which has U and V in turn in one plane.
fn fill(buffer: &CVPixelBuffer, frame: &RawVideoFrame) -> i32 {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (y, uv) = frame.data.split_at(w * h);
    let (u, v) = uv.split_at(w * h / 4);
    unsafe {
        let status = CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags(0));
        if status != 0 {
            return status;
        }
        let plane = |at| {
            let start = CVPixelBufferGetBaseAddressOfPlane(buffer, at).cast::<u8>();
            (start, CVPixelBufferGetBytesPerRowOfPlane(buffer, at))
        };
        let (luma, luma_row) = plane(0);
        for (at, row) in y.chunks_exact(w).enumerate() {
            std::ptr::copy_nonoverlapping(row.as_ptr(), luma.add(at * luma_row), w);
        }
        let (chroma, chroma_row) = plane(1);
        for (at, (u, v)) in u.chunks_exact(w / 2).zip(v.chunks_exact(w / 2)).enumerate() {
            let row = std::slice::from_raw_parts_mut(chroma.add(at * chroma_row), w);
            for (pair, (u, v)) in row.chunks_exact_mut(2).zip(u.iter().zip(v)) {
                pair.copy_from_slice(&[*u, *v]);
            }
        }
        CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags(0))
    }
}

unsafe extern "C-unwind" fn picture_coded(
    out: *mut c_void,
    captured: *mut c_void,
    status: i32,
    _: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    let out = unsafe { &*out.cast::<Out<(u32, EncodedVideoFrame)>>() };
    if let Err(e) = check("encode", status) {
        return out.put(Err(e));
    }
    // None: left out to keep to the bitrate.
    if let Some(sample) = unsafe { sample.as_ref() } {
        out.put(annexb(sample).map(|frame| (captured as usize as u32, frame)));
    }
}

fn annexb(sample: &CMSampleBuffer) -> Result<EncodedVideoFrame, String> {
    let block = unsafe { sample.data_buffer() }.ok_or("videotoolbox encode: no data")?;
    let mut coded = vec![0u8; unsafe { block.data_length() }];
    if let Some(start) = NonNull::new(coded.as_mut_ptr()) {
        check("read", unsafe { block.copy_data_bytes(0, coded.len(), start.cast()) })?;
    }
    let format = unsafe { sample.format_description() }.ok_or("videotoolbox encode: no format")?;
    let mut data = with_start_codes(&coded).ok_or("videotoolbox encode: cut off")?;
    let keyframe = annexb_has_keyframe(&data);
    if keyframe {
        let mut sets = Vec::new();
        for at in 0..2 {
            let (mut start, mut len) = (null(), 0);
            let status = unsafe {
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    &format,
                    at,
                    &mut start,
                    &mut len,
                    null_mut(),
                    null_mut(),
                )
            };
            check("parameter sets", status)?;
            sets.extend(START_CODE);
            sets.extend_from_slice(unsafe { std::slice::from_raw_parts(start, len) });
        }
        data.splice(0..0, sets);
    }
    Ok(EncodedVideoFrame { keyframe, data })
}

/// From four-byte lengths, which VideoToolbox always writes, to start codes of the same size.
fn with_start_codes(coded: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(coded.len() + 64);
    let mut rest = coded;
    while !rest.is_empty() {
        let (len, after) = rest.split_first_chunk::<4>()?;
        let len = u32::from_be_bytes(*len) as usize;
        out.extend(START_CODE);
        out.extend_from_slice(after.get(..len)?);
        rest = &after[len..];
    }
    Some(out)
}

pub struct VideoToolboxH264Encoder {
    open: Option<(Compression, u32, u32)>,
    rate: (u32, u32),
    time: i64,
}

// The session is used only on the call's encode thread; its callback only touches `Out`.
unsafe impl Send for VideoToolboxH264Encoder {}

impl VideoToolboxH264Encoder {
    /// Opened by the first picture, which tells the size.
    pub fn new() -> Self {
        Self { open: None, rate: (DEFAULT_BITRATE_BPS, DEFAULT_FPS), time: 0 }
    }

    fn session(&mut self, w: u32, h: u32) -> Result<&Compression, String> {
        if self.open.as_ref().is_none_or(|(_, ow, oh)| (*ow, *oh) != (w, h)) {
            self.open = None;
            let session = Compression::open(w, h)?;
            session.set_rate(self.rate.0, self.rate.1)?;
            self.open = Some((session, w, h));
        }
        self.open.as_ref().map(|(session, ..)| session).ok_or("videotoolbox: no encoder".into())
    }
}

impl VideoEncoder for VideoToolboxH264Encoder {
    fn encode(
        &mut self,
        frame: &RawVideoFrame,
        force_keyframe: bool,
        captured: u32,
    ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
            return Err("videotoolbox encoder: width/height must be non-zero and even".into());
        }
        let expected = w as usize * h as usize * 3 / 2;
        if frame.data.len() != expected {
            return Err(format!(
                "videotoolbox encoder: expected {expected} I420 bytes for {w}x{h}, got {}",
                frame.data.len()
            ));
        }
        // Encoders want times that rise.
        self.time = i64::from(captured).max(self.time + 1);
        let time = self.time;
        let mut status = self.session(w, h)?.encode(frame, force_keyframe, captured, time);
        if status == kVTInvalidSessionErr {
            // The system takes the hardware away while the app is behind another one. A new
            // session starts with a keyframe.
            self.open = None;
            status = self.session(w, h)?.encode(frame, true, captured, time);
        }
        check("encode", status)?;
        self.session(w, h)?.out.take()
    }

    fn set_rate(&mut self, bps: u32, fps: u32) -> Result<(), String> {
        self.rate = (bps, fps.max(1));
        match &self.open {
            Some((session, ..)) => session.set_rate(self.rate.0, self.rate.1),
            None => Ok(()),
        }
    }
}

struct Decompression {
    session: CFRetained<VTDecompressionSession>,
    format: CFRetained<CMFormatDescription>,
    /// Outlives the session, whose callback writes to it.
    out: Box<Out<RawVideoFrame>>,
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Drop for Decompression {
    fn drop(&mut self) {
        // No callback runs after this.
        unsafe { self.session.invalidate() };
    }
}

impl Decompression {
    fn open(sps: &[u8], pps: &[u8]) -> Result<Self, String> {
        let sets = [NonNull::from(&sps[0]), NonNull::from(&pps[0])];
        let sizes = [sps.len(), pps.len()];
        let mut format: *const CMFormatDescription = null();
        let status = unsafe {
            CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                2,
                NonNull::from(&sets).cast(),
                NonNull::from(&sizes).cast(),
                4,
                NonNull::from(&mut format),
            )
        };
        check("read parameter sets", status)?;
        let format = NonNull::new(format.cast_mut()).ok_or("videotoolbox: no format")?;
        let format = unsafe { CFRetained::from_raw(format) };
        let out = Out::new();
        let callback = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(picture_decoded),
            decompressionOutputRefCon: out.address(),
        };
        let mut session = null_mut();
        let status = unsafe {
            VTDecompressionSession::create(
                None,
                &format,
                None,
                Some(pixel_format().as_opaque()),
                &callback,
                NonNull::from(&mut session),
            )
        };
        check("open decoder", status)?;
        let session = NonNull::new(session).ok_or("videotoolbox: no decoder")?;
        let session = unsafe { CFRetained::from_raw(session) };
        Ok(Self { session, format, out, sps: sps.to_vec(), pps: pps.to_vec() })
    }

    /// `coded`: NAL units with their lengths in front. The picture is there when this returns.
    fn decode(&self, coded: &[u8]) -> Result<Option<RawVideoFrame>, String> {
        let Some(start) = NonNull::new(coded.as_ptr().cast_mut()).filter(|_| !coded.is_empty())
        else {
            return Ok(None);
        };
        let mut block = null_mut();
        let status = unsafe {
            CMBlockBuffer::create_with_memory_block(
                None,
                null_mut(),
                coded.len(),
                None,
                null(),
                0,
                coded.len(),
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            )
        };
        check("data", status)?;
        let block = NonNull::new(block).ok_or("videotoolbox: no data")?;
        let block: CFRetained<CMBlockBuffer> = unsafe { CFRetained::from_raw(block) };
        let status =
            unsafe { CMBlockBuffer::replace_data_bytes(start.cast(), &block, 0, coded.len()) };
        check("data", status)?;
        let mut sample = null_mut();
        let status = unsafe {
            CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(&self.format),
                1,
                0,
                null(),
                1,
                &coded.len(),
                NonNull::from(&mut sample),
            )
        };
        check("sample", status)?;
        let sample = NonNull::new(sample).ok_or("videotoolbox: no sample")?;
        let sample: CFRetained<CMSampleBuffer> = unsafe { CFRetained::from_raw(sample) };
        // Without flags the callback has run before this returns.
        let status = unsafe {
            self.session.decode_frame(&sample, VTDecodeFrameFlags(0), null_mut(), null_mut())
        };
        check("decode", status)?;
        Ok(self.out.take()?.pop())
    }
}

unsafe extern "C-unwind" fn picture_decoded(
    out: *mut c_void,
    _: *mut c_void,
    status: i32,
    _: VTDecodeInfoFlags,
    picture: *mut CVImageBuffer,
    _: CMTime,
    _: CMTime,
) {
    let out = unsafe { &*out.cast::<Out<RawVideoFrame>>() };
    if let Err(e) = check("decode", status) {
        return out.put(Err(e));
    }
    if let Some(picture) = unsafe { picture.as_ref() } {
        out.put(read(picture));
    }
}

fn read(buffer: &CVPixelBuffer) -> Result<RawVideoFrame, String> {
    let format = CVPixelBufferGetPixelFormatType(buffer);
    if format != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange {
        return Err(format!("videotoolbox decoder: pixel format {format}"));
    }
    let (w, h) = (CVPixelBufferGetWidth(buffer) & !1, CVPixelBufferGetHeight(buffer) & !1);
    let mut data = Vec::with_capacity(w * h * 3 / 2);
    unsafe {
        let status = CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly);
        check("lock picture", status)?;
        let row = |plane, at| {
            let start = CVPixelBufferGetBaseAddressOfPlane(buffer, plane).cast::<u8>();
            let start = start.add(at * CVPixelBufferGetBytesPerRowOfPlane(buffer, plane));
            std::slice::from_raw_parts(start.cast_const(), w)
        };
        for at in 0..h {
            data.extend_from_slice(row(0, at));
        }
        for uv in 0..2 {
            for at in 0..h / 2 {
                data.extend(row(1, at).iter().skip(uv).step_by(2));
            }
        }
        CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly);
    }
    Ok(RawVideoFrame { width: w as u32, height: h as u32, data })
}

pub struct VideoToolboxH264Decoder {
    open: Option<Decompression>,
}

// The session is used only on the call's decode thread; its callback only touches `Out`.
unsafe impl Send for VideoToolboxH264Decoder {}

impl VideoToolboxH264Decoder {
    /// Opened by the first keyframe, which carries the parameter sets.
    pub fn new() -> Self {
        Self { open: None }
    }

    /// Open the decoder for this keyframe, again when the peer changed the picture size.
    fn open_for(&mut self, keyframe: &[u8]) -> Result<(), String> {
        let sets = (find_nal(keyframe, 7), find_nal(keyframe, 8));
        let (Some(sps), Some(pps)) = sets else {
            return match self.open {
                Some(_) => Ok(()),
                None => Err("videotoolbox decoder: keyframe missing SPS/PPS".into()),
            };
        };
        if self.open.as_ref().is_none_or(|open| open.sps != sps || open.pps != pps) {
            self.open = None;
            self.open = Some(Decompression::open(sps, pps)?);
        }
        Ok(())
    }
}

impl VideoDecoder for VideoToolboxH264Decoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
        if frame.keyframe {
            self.open_for(&frame.data)?;
        }
        let Some(open) = &self.open else {
            return Ok(None);
        };
        let mut coded = Vec::with_capacity(frame.data.len() + 16);
        // The parameter sets are in the format already.
        for nal in nals(&frame.data).filter(|nal| !matches!(nal[0] & 0x1F, 7 | 8)) {
            coded.extend((nal.len() as u32).to_be_bytes());
            coded.extend_from_slice(nal);
        }
        open.decode(&coded)
    }
}

#[cfg(test)]
mod tests {
    use super::super::codec_h264::{H264Decoder, H264Encoder};
    use super::*;

    /// A slope that moves with `t`, in a colour of its own.
    fn picture(w: usize, h: usize, t: usize) -> RawVideoFrame {
        let mut data: Vec<u8> = (0..w * h).map(|i| (40 + (i % w + i / w + t) % 150) as u8).collect();
        data.resize(w * h * 5 / 4, 90);
        data.resize(w * h * 3 / 2, 170);
        RawVideoFrame { width: w as u32, height: h as u32, data }
    }

    fn difference(a: &RawVideoFrame, b: &RawVideoFrame) -> u64 {
        assert_eq!((a.width, a.height), (b.width, b.height));
        let sum: u64 = a.data.iter().zip(&b.data).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        sum / a.data.len() as u64
    }

    /// Every picture arrives, looks like the one sent, and a new size works.
    fn passes(mut encoder: Box<dyn VideoEncoder>, mut decoder: Box<dyn VideoDecoder>) {
        encoder.set_rate(1_500_000, 30).unwrap();
        let mut seen = 0;
        for (w, h) in [(640, 360), (360, 640), (1280, 720)] {
            for t in 0..12 {
                let sent = picture(w, h, t);
                let captured = (seen * 33) as u32;
                for (at, coded) in encoder.encode(&sent, t == 0, captured).unwrap() {
                    assert_eq!(at, captured);
                    assert!(t != 0 || coded.keyframe);
                    let shown = decoder.decode(&coded).unwrap().expect("a picture for each");
                    let off = difference(&sent, &shown);
                    assert!(off < 12, "{w}x{h} picture {t} is off by {off}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 24, "only {seen} of 36 pictures");
    }

    #[test]
    fn openh264_reads_what_videotoolbox_writes() {
        passes(Box::new(VideoToolboxH264Encoder::new()), Box::new(H264Decoder::new().unwrap()));
    }

    #[test]
    fn videotoolbox_reads_what_openh264_writes() {
        passes(Box::new(H264Encoder::new().unwrap()), Box::new(VideoToolboxH264Decoder::new()));
    }

    #[test]
    fn videotoolbox_reads_its_own() {
        passes(Box::new(VideoToolboxH264Encoder::new()), Box::new(VideoToolboxH264Decoder::new()));
    }

    #[test]
    fn a_cut_off_picture_is_no_picture() {
        assert_eq!(with_start_codes(&[0, 0, 0, 2, 9, 9]), Some(vec![0, 0, 0, 1, 9, 9]));
        assert_eq!(with_start_codes(&[0, 0, 0, 3, 9, 9]), None);
        assert!(VideoToolboxH264Decoder::new()
            .decode(&EncodedVideoFrame { keyframe: true, data: vec![0, 0, 1, 0x65] })
            .is_err());
    }
}
