//! H.264 Annex-B helpers: find NAL units, read the picture size, drop padding, stop OpenH264 from waiting.

use std::borrow::Cow;

/// Remove the zero bytes that some hardware encoders put between NAL units to keep a constant
/// bitrate. They say nothing, can be most of the data, and some hardware decoders stop at them.
#[cfg(any(target_os = "android", test))]
pub fn drop_padding(annexb: &mut Vec<u8>) {
    let (mut len, mut zeros) = (0, 0);
    for at in 0..annexb.len() {
        let b = annexb[at];
        // Three zeros at most belong to a start code. Inside a NAL unit there are never more than two.
        if b == 1 && zeros > 3 {
            len -= zeros - 3;
        }
        annexb[len] = b;
        len += 1;
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    // The last byte of a NAL unit is never zero.
    annexb.truncate(len - zeros);
}

fn find_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let at = data.get(from..)?.windows(3).position(|w| w == [0, 0, 1])? + from;
    // The four-byte form has one more zero in front.
    if at > from && data[at - 1] == 0 {
        Some((at - 1, 4))
    } else {
        Some((at, 3))
    }
}

/// The NAL units in order (header byte + payload, no start code). Empty ones are left out.
#[cfg(any(target_os = "android", target_vendor = "apple", test))]
pub fn nals(annexb: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut next = find_start_code(annexb, 0);
    std::iter::from_fn(move || {
        let (at, len) = next?;
        let start = at + len;
        next = find_start_code(annexb, start);
        Some(&annexb[start..next.map_or(annexb.len(), |(p, _)| p)])
    })
    .filter(|nal| !nal.is_empty())
}

/// First NAL unit of type `wanted`.
#[cfg(any(target_os = "android", target_vendor = "apple", test))]
pub fn find_nal(annexb: &[u8], wanted: u8) -> Option<&[u8]> {
    nals(annexb).find(|nal| nal[0] & 0x1F == wanted)
}

/// The same video, marked so that OpenH264 gives every picture out at once.
///
/// In the Main and High profiles it holds pictures back to put B-frames in order. Call encoders send
/// none, and a picture asked for early is never freed: with the picture numbers many phones write, it
/// has no memory left after a few pictures. It does not wait in the scalable Baseline profile (83),
/// which has the same fields as High and allows the same tools there.
pub fn without_reordering(annexb: &[u8]) -> Cow<'_, [u8]> {
    let mut out = Vec::new();
    let mut copied = 0;
    let mut next = find_start_code(annexb, 0);
    while let Some((at, len)) = next {
        let start = at + len;
        match annexb.get(start).map(|b| b & 0x1F) {
            // The parameter sets are in front of the picture.
            Some(1 | 5) => break,
            Some(7) => {
                next = find_start_code(annexb, start);
                let end = next.map_or(annexb.len(), |(p, _)| p);
                if let Some(sps) = sps_without_reordering(&annexb[start..end]) {
                    out.extend_from_slice(&annexb[copied..start]);
                    out.extend_from_slice(&sps);
                    copied = end;
                }
            }
            _ => next = find_start_code(annexb, start),
        }
    }
    if copied == 0 {
        return Cow::Borrowed(annexb);
    }
    out.extend_from_slice(&annexb[copied..]);
    Cow::Owned(out)
}

fn sps_without_reordering(sps: &[u8]) -> Option<Vec<u8>> {
    match sps.get(1)? {
        100 => {
            let mut sps = sps.to_vec();
            sps[1] = 83;
            Some(sps)
        }
        77 => {
            let data = unescaped(&sps[1..]);
            let end = data.len() * 8 - data.last()?.trailing_zeros() as usize;
            let mut r = Bits { data, at: 24 };
            r.ue()?;
            let id_end = r.at;
            r.at = 0;
            let mut bits = Vec::with_capacity(end + 14);
            for at in 0..end {
                if at == id_end {
                    // What High has here: 4:2:0, 8 bits, no lossless mode, no scaling lists.
                    bits.extend([0, 1, 0, 1, 1, 0, 0]);
                }
                bits.push(r.bit()?);
            }
            bits.resize(bits.len().next_multiple_of(8), 0);
            let mut out = vec![sps[0]];
            let mut zeros = 0;
            for (i, byte) in bits.chunks(8).enumerate() {
                let byte = if i == 0 { 83 } else { byte.iter().fold(0, |v, b| v << 1 | *b as u8) };
                if zeros == 2 && byte <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if byte == 0 { zeros + 1 } else { 0 };
                out.push(byte);
            }
            Some(out)
        }
        _ => None,
    }
}

/// `00 00 03` escapes a start code inside the payload.
fn unescaped(payload: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(payload.len());
    let mut zeros = 0;
    for &b in payload {
        if b == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        data.push(b);
    }
    data
}

struct Bits {
    data: Vec<u8>,
    at: usize,
}

impl Bits {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = (byte >> (7 - self.at % 8)) & 1;
        self.at += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?))
    }

    /// Exp-Golomb, unsigned. The signed form has the same length.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
}

/// Picture size (after cropping) in a sequence parameter set, for 4:2:0 video.
#[cfg(any(target_os = "android", test))]
pub fn sps_picture_size(sps: &[u8]) -> Option<(usize, usize)> {
    let mut r = Bits { data: unescaped(sps.get(1..)?), at: 0 };
    let profile = r.bits(8)?;
    r.bits(16)?;
    r.ue()?;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma = r.ue()?;
        r.ue()?;
        r.ue()?;
        r.bit()?;
        // Calls use 4:2:0 without custom scaling lists.
        if chroma != 1 || r.bit()? == 1 {
            return None;
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.bit()?;
            r.ue()?;
            r.ue()?;
            for _ in 0..r.ue()?.min(255) {
                r.ue()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.bit()?;
    let width_mbs = r.ue()?.checked_add(1)?;
    let height_units = r.ue()?.checked_add(1)?;
    let fields = 2 - r.bit()?;
    if fields == 2 {
        r.bit()?;
    }
    r.bit()?;
    let mut crop = [0u32; 4];
    if r.bit()? == 1 {
        for c in &mut crop {
            *c = r.ue()?;
        }
    }
    let [left, right, top, bottom] = crop;
    let width = width_mbs
        .checked_mul(16)?
        .checked_sub(left.checked_add(right)?.checked_mul(2)?)?;
    let height = height_units
        .checked_mul(16 * fields)?
        .checked_sub(top.checked_add(bottom)?.checked_mul(2 * fields)?)?;
    (width > 0 && height > 0 && width.max(height) <= 4096)
        .then_some((width as usize, height as usize))
}

#[cfg(test)]
mod tests {
    use super::super::codec::{RawVideoFrame, VideoEncoder};
    use super::super::codec_h264::H264Encoder;
    use super::*;

    #[test]
    fn reads_the_size_the_encoder_wrote() {
        for (w, h) in [(640usize, 480usize), (1280, 720), (720, 1280), (640, 360)] {
            let frame = RawVideoFrame {
                width: w as u32,
                height: h as u32,
                data: vec![128; w * h * 3 / 2],
            };
            let coded = H264Encoder::new().unwrap().encode(&frame, true, 0).unwrap();
            let sps = find_nal(&coded[0].1.data, 7).unwrap();
            assert_eq!(sps_picture_size(sps), Some((w, h)));
            assert!(find_nal(&coded[0].1.data, 8).is_some());
        }
    }

    #[test]
    fn padding_goes_and_the_pictures_stay() {
        let dropped = |bytes: &[u8]| {
            let mut data = bytes.to_vec();
            drop_padding(&mut data);
            data
        };
        let (sps, slice) = ([0, 0, 0, 1, 0x67, 0, 0, 3, 1, 9], [0, 0, 1, 0x65, 0, 0, 3, 0, 1, 7]);
        let clean = [&sps[..], &slice[..]].concat();
        assert_eq!(dropped(&clean), clean);
        let padded = [&[0; 5_000], &sps[..], &[0; 40], &slice[..], &[0; 3]].concat();
        let long_code = [&sps[..], &[0], &slice[..]].concat();
        assert_eq!(dropped(&padded), long_code);
        assert!(dropped(&[0; 9]).is_empty());
        assert!(dropped(&[]).is_empty());
    }

    #[test]
    fn openh264_need_not_wait() {
        let main = [0u8, 0, 0, 1, 0x67, 77, 0, 31, 0x8d, 0x8d, 0x41, 0x62, 0x74, 0xd4, 8, 8, 8, 0x1e, 0x11, 8, 0xd4];
        let slice = [0, 0, 1, 0x65, 1, 2];
        let video = [&main[..], &slice[..]].concat();
        let changed = without_reordering(&video);
        assert_eq!(changed[5], 83);
        assert!(changed.ends_with(&slice));
        let size = |video: &[u8]| sps_picture_size(find_nal(video, 7).unwrap());
        assert_eq!(size(&changed), Some((176, 144)));
        assert_eq!(size(&changed), size(&video));

        for same in [&[][..], &slice, &[0, 0, 1, 0x67], &[0, 0, 1, 0x67, 77], &[0, 0, 1, 0x67, 66, 0, 30, 9]] {
            assert_eq!(&*without_reordering(same), same);
        }
        assert_eq!(&*without_reordering(&[0, 0, 1, 0x67, 77, 0, 0, 0, 0]), [0, 0, 1, 0x67, 77, 0, 0, 0, 0]);
    }

    #[test]
    fn broken_input_is_no_size() {
        assert_eq!(find_nal(&[], 7), None);
        assert_eq!(find_nal(&[0, 0, 1], 7), None);
        assert_eq!(sps_picture_size(&[0x67]), None);
        assert_eq!(sps_picture_size(&[0x67, 66, 0, 30, 0, 0, 0, 0, 0]), None);
    }
}
