//! Audio codec abstraction for call media.
//!
//! The media engine is codec-agnostic. P0 ships [`NullCodec`] (lossless i16-LE
//! passthrough) so the pipeline + crypto + jitter logic can be unit-tested with
//! no native dependency. P1 adds a real Opus codec behind the same trait.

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

    /// Decode one frame into `out` (cleared first). Lost frames never get here: the receive
    /// buffer conceals them (`jitter.rs`).
    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), String>;
}

/// Max Opus packet size we emit per 20 ms frame (generous upper bound).
const OPUS_MAX_PACKET: usize = 1500;

/// Opus encoder (Voip mode, in-band FEC) — production TX codec.
pub struct OpusEncoderCodec {
    enc: audiopus::coder::Encoder,
    buf: Vec<u8>,
}

impl OpusEncoderCodec {
    pub fn new() -> Result<Self, String> {
        use audiopus::{Application, Channels, SampleRate};
        let mut enc =
            audiopus::coder::Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)
                .map_err(|e| format!("opus encoder: {e}"))?;
        // Loss resilience: in-band FEC + an assumed packet-loss percentage.
        let _ = enc.set_inband_fec(true);
        let _ = enc.set_packet_loss_perc(10);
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
        if n > OPUS_MAX_PACKET {
            return Err(format!(
                "opus encode output {n} bytes exceeds cap {OPUS_MAX_PACKET}"
            ));
        }
        Ok(self.buf[..n].to_vec())
    }

    fn decode(&mut self, _payload: &[u8], _out: &mut Vec<i16>) -> Result<(), String> {
        Err("opus encoder cannot decode".to_string())
    }
}

/// Opus decoder — production RX codec.
pub struct OpusDecoderCodec {
    dec: audiopus::coder::Decoder,
}

impl OpusDecoderCodec {
    pub fn new() -> Result<Self, String> {
        use audiopus::{Channels, SampleRate};
        let dec = audiopus::coder::Decoder::new(SampleRate::Hz48000, Channels::Mono)
            .map_err(|e| format!("opus decoder: {e}"))?;
        Ok(Self { dec })
    }
}

impl AudioCodec for OpusDecoderCodec {
    fn encode(&mut self, _pcm: &[i16]) -> Result<Vec<u8>, String> {
        Err("opus decoder cannot encode".to_string())
    }

    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), String> {
        out.clear();
        out.resize(FRAME_SAMPLES, 0);
        if payload.len() > OPUS_MAX_PACKET {
            return Err(format!(
                "opus packet {} bytes exceeds cap {OPUS_MAX_PACKET}",
                payload.len()
            ));
        }
        let n = self
            .dec
            .decode(Some(payload), &mut out[..], false)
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
    fn opus_decode_rejects_oversized_packet() {
        let mut dec = OpusDecoderCodec::new().expect("decoder");
        let mut out = Vec::new();
        let huge = vec![0u8; OPUS_MAX_PACKET + 1];
        let err = dec.decode(&huge, &mut out).unwrap_err();
        assert!(err.contains("exceeds cap"), "{err}");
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
