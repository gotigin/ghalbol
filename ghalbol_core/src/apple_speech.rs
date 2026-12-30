//! A sentence as a WAV file, from the voices of a Mac or an iPhone.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioPCMBuffer, AVSpeechSynthesisVoice, AVSpeechSynthesizer,
    AVSpeechUtterance,
};
use objc2_foundation::NSString;

/// A voice that says nothing for this long won't.
const LIMIT: Duration = Duration::from_secs(10);

pub(crate) fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    // "zh-Hant" is written in Taiwan and Hong Kong, "zh" in China.
    let wanted = match lang {
        "zh-Hant" => "zh-TW",
        "zh" => "zh-CN",
        other => other,
    };
    // SAFETY: plain calls with whole objects. The synthesizer and the block live until the last
    // buffer has come or nobody waits for it.
    unsafe {
        let voice = voice_for(wanted).ok_or("no voice for it")?;
        let utterance = AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text));
        utterance.setVoice(Some(&voice));
        let synthesizer = AVSpeechSynthesizer::new();
        let (part, parts) = channel();
        let write = RcBlock::new(move |buffer: std::ptr::NonNull<AVAudioBuffer>| {
            let _ = part.send(samples(buffer.as_ref()));
        });
        synthesizer.writeUtterance_toBufferCallback(&utterance, RcBlock::as_ptr(&write));
        let end = Instant::now() + LIMIT;
        let (mut rate, mut sound) = (0, Vec::new());
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let (of, some) = parts.recv_timeout(left).map_err(|_| "the voice did not answer")??;
            // An empty one is the end.
            if some.is_empty() {
                break;
            }
            rate = of;
            sound.extend(some);
        }
        if sound.is_empty() { Err("the voice said nothing".into()) } else { Ok(wav(rate, &sound)) }
    }
}

/// The voice of exactly this language, or of the same one in another country.
unsafe fn voice_for(wanted: &str) -> Option<objc2::rc::Retained<AVSpeechSynthesisVoice>> {
    let first = |tag: &str| tag.split('-').next().unwrap_or_default().to_lowercase();
    let voices = unsafe { AVSpeechSynthesisVoice::speechVoices() };
    let tag = |voice: &AVSpeechSynthesisVoice| unsafe { voice.language() }.to_string();
    voices
        .iter()
        .find(|voice| tag(voice).eq_ignore_ascii_case(wanted))
        .or_else(|| voices.iter().find(|voice| first(&tag(voice)) == first(wanted)))
}

/// Rate and samples of the first channel. Voices give whole or broken numbers.
fn samples(buffer: &AVAudioBuffer) -> Result<(u32, Vec<i16>), String> {
    let pcm = buffer.downcast_ref::<AVAudioPCMBuffer>().ok_or("not PCM")?;
    // SAFETY: the channel pointers are valid for `frameLength` samples, `stride` apart.
    unsafe {
        let format = pcm.format();
        let (frames, stride) = (pcm.frameLength() as usize, pcm.stride());
        let rate = format.sampleRate() as u32;
        if frames == 0 {
            return Ok((rate, Vec::new()));
        }
        let sound = match format.commonFormat() {
            AVAudioCommonFormat::PCMFormatFloat32 => {
                let first = pcm.floatChannelData().as_ref().ok_or("no samples")?.as_ptr();
                (0..frames).map(|i| (*first.add(i * stride) * f32::from(i16::MAX)) as i16).collect()
            }
            AVAudioCommonFormat::PCMFormatInt16 => {
                let first = pcm.int16ChannelData().as_ref().ok_or("no samples")?.as_ptr();
                (0..frames).map(|i| *first.add(i * stride)).collect()
            }
            other => return Err(format!("sound of an unsupported format {}", other.0)),
        };
        Ok((rate, sound))
    }
}

/// 16 bits, one channel.
fn wav(rate: u32, sound: &[i16]) -> Vec<u8> {
    let size = sound.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
    wav
}
