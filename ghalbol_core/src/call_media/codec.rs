//! Audio codec abstraction for call media.
//!
//! Production is Opus through `ropus`, a pure-Rust port. [`NullCodec`] (lossless i16-LE
//! passthrough) lets the pipeline, crypto and receive buffer be tested without a codec.

/// Call media is mono 48 kHz, 20 ms frames (matches Opus defaults).
pub const SAMPLE_RATE_HZ: u32 = 48_000;
pub const FRAME_MS: u32 = 20;
/// Samples per 20 ms mono frame (48000 / 1000 * 20 = 960).
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE_HZ as usize / 1000) * FRAME_MS as usize;

/// Encode/decode one 20 ms mono frame. Encoder and decoder are separate trait
/// objects because stateful codecs (Opus) keep independent encoder/decoder state.
pub trait AudioCodec: Send {
    /// Encode exactly [`FRAME_SAMPLES`] i16 samples into a codec payload.
    fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, String>;

    /// With as few bytes as speech needs, or with the usual quality.
    fn set_small(&mut self, _small: bool) {}

    /// Decode one frame into `out` (cleared first). Lost frames never get here: the receive
    /// buffer conceals them (`jitter.rs`).
    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), String>;
}

/// Max Opus packet size we emit per 20 ms frame (generous upper bound).
const OPUS_MAX_PACKET: usize = 1500;

/// Enough to understand speech well.
const SMALL_BPS: u32 = 16_000;

/// Opus encoder (Voip mode, in-band FEC) — production TX codec.
pub struct OpusEncoderCodec {
    enc: ropus::Encoder,
    buf: Vec<u8>,
}

impl OpusEncoderCodec {
    pub fn new() -> Result<Self, String> {
        use ropus::{Application, Channels, InbandFec};
        let enc = ropus::Encoder::builder(SAMPLE_RATE_HZ, Channels::Mono, Application::Voip)
            // Loss resilience: in-band FEC + an assumed packet-loss percentage.
            .inband_fec(InbandFec::Enabled)
            .packet_loss_perc(10)
            .build()
            .map_err(|e| format!("opus encoder: {e}"))?;
        Ok(Self {
            enc,
            buf: vec![0u8; OPUS_MAX_PACKET],
        })
    }
}

impl AudioCodec for OpusEncoderCodec {
    fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, String> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(format!(
                "frame must be {FRAME_SAMPLES} samples, got {}",
                pcm.len()
            ));
        }
        let n = self
            .enc
            .encode(pcm, &mut self.buf)
            .map_err(|e| format!("opus encode: {e}"))?;
        Ok(self.buf[..n].to_vec())
    }

    fn set_small(&mut self, small: bool) {
        use ropus::Bitrate;
        let _ = self.enc.set_bitrate(if small { Bitrate::Bits(SMALL_BPS) } else { Bitrate::Auto });
    }

    fn decode(&mut self, _payload: &[u8], _out: &mut Vec<i16>) -> Result<(), String> {
        Err("opus encoder cannot decode".to_string())
    }
}

/// Opus decoder — production RX codec.
pub struct OpusDecoderCodec {
    dec: ropus::Decoder,
}

impl OpusDecoderCodec {
    pub fn new() -> Result<Self, String> {
        let dec = ropus::Decoder::new(SAMPLE_RATE_HZ, ropus::Channels::Mono)
            .map_err(|e| format!("opus decoder: {e}"))?;
        Ok(Self { dec })
    }
}

impl AudioCodec for OpusDecoderCodec {
    fn encode(&mut self, _pcm: &[i16]) -> Result<Vec<u8>, String> {
        Err("opus decoder cannot encode".to_string())
    }

    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), String> {
        if payload.len() > OPUS_MAX_PACKET {
            return Err(format!(
                "opus packet {} bytes exceeds cap {OPUS_MAX_PACKET}",
                payload.len()
            ));
        }
        out.clear();
        out.resize(FRAME_SAMPLES, 0);
        let n = self
            .dec
            .decode(payload, &mut out[..], ropus::DecodeMode::Normal)
            .map_err(|e| format!("opus decode: {e}"))?;
        out.truncate(n);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn opus_encode_output_stays_under_cap() {
        let mut enc = OpusEncoderCodec::new().expect("encoder");
        let pcm = vec![0i16; FRAME_SAMPLES];
        let payload = enc.encode(&pcm).expect("encode");
        assert!(payload.len() <= OPUS_MAX_PACKET);
    }

    #[test]
    fn small_voice_takes_few_bytes_and_goes_back() {
        let mut enc = OpusEncoderCodec::new().expect("encoder");
        let mut n = 0u32;
        // Bytes of one second of a changing tone.
        let mut second = |enc: &mut OpusEncoderCodec| -> usize {
            (0..50)
                .map(|_| {
                    let pcm: Vec<i16> = (0..FRAME_SAMPLES)
                        .map(|_| {
                            n += 1;
                            let t = n as f32 / SAMPLE_RATE_HZ as f32;
                            ((t * 1400.0).sin() * (t * 9000.0).sin() * (t * 20.0).sin() * 9000.0) as i16
                        })
                        .collect();
                    enc.encode(&pcm).expect("encode").len()
                })
                .sum()
        };
        let usual = second(&mut enc);
        enc.set_small(true);
        second(&mut enc);
        let small = second(&mut enc);
        assert!(small <= 3_000 && small * 2 < usual, "{small} of {usual}");
        enc.set_small(false);
        second(&mut enc);
        let again = second(&mut enc);
        assert!(again * 2 > small * 3, "{again} after {small}");
    }

    #[test]
    fn opus_decode_rejects_oversized_packet() {
        let mut dec = OpusDecoderCodec::new().expect("decoder");
        let mut out = Vec::new();
        let huge = vec![0u8; OPUS_MAX_PACKET + 1];
        let err = dec.decode(&huge, &mut out).unwrap_err();
        assert!(err.contains("exceeds cap"), "{err}");
    }

    /// Packets come from the network: broken ones must give an error or noise, never a panic.
    #[test]
    fn opus_decode_survives_broken_packets() {
        let mut enc = OpusEncoderCodec::new().expect("encoder");
        let mut dec = OpusDecoderCodec::new().expect("decoder");
        let mut out = Vec::new();
        let mut seed = 7u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize
        };
        assert!(dec.decode(&[], &mut out).is_err() || out.len() <= FRAME_SAMPLES);
        for round in 0..3_000 {
            let mut packet: Vec<u8> = if round % 2 == 0 {
                let pcm: Vec<i16> = (0..FRAME_SAMPLES).map(|_| random() as i16 / 4).collect();
                enc.encode(&pcm).expect("encode")
            } else {
                (0..random() % 300).map(|_| random() as u8).collect()
            };
            packet.truncate(random() % (packet.len() + 1));
            for _ in 0..random() % 4 {
                if !packet.is_empty() {
                    let at = random() % packet.len();
                    packet[at] = random() as u8;
                }
            }
            let _ = dec.decode(&packet, &mut out);
            assert!(out.len() <= FRAME_SAMPLES);
        }
    }

    /// Guardrail: reference decode must stay cheap (no accidental per-sample alloc).
    #[test]
    fn null_codec_decode_batch_stays_fast() {
        let payload: Vec<u8> = (0..FRAME_SAMPLES)
            .flat_map(|s| (s as i16).to_le_bytes())
            .collect();
        let mut codec = NullCodec;
        let mut out = Vec::new();
        let start = Instant::now();
        for _ in 0..2000 {
            codec.decode(&payload, &mut out).unwrap();
        }
        assert!(
            start.elapsed().as_millis() < 500,
            "2000 null decodes took {:?}",
            start.elapsed()
        );
    }
}

/// Lossless i16-LE passthrough. Test-only reference codec.
#[cfg(test)]
#[derive(Default)]
pub struct NullCodec;

#[cfg(test)]
impl AudioCodec for NullCodec {
    fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, String> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(format!(
                "frame must be {FRAME_SAMPLES} samples, got {}",
                pcm.len()
            ));
        }
        let mut out = Vec::with_capacity(pcm.len() * 2);
        for s in pcm {
            out.extend_from_slice(&s.to_le_bytes());
        }
        Ok(out)
    }

    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), String> {
        out.clear();
        if payload.len() != FRAME_SAMPLES * 2 {
            return Err(format!(
                "null payload {} bytes, want {}",
                payload.len(),
                FRAME_SAMPLES * 2
            ));
        }
        for ch in payload.chunks_exact(2) {
            out.push(i16::from_le_bytes([ch[0], ch[1]]));
        }
        Ok(())
    }
}
