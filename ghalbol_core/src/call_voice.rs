//! The spoken steps of a dial: "Trying our server. Please wait."
//!
//! For convenience only. The device's own speech makes the sound, on this device, in the
//! background; the call never waits for it. A device without a voice for the app's language says
//! nothing, and the tones go on as they do without it. A step is spoken only while it is true and
//! only when it takes long enough to be worth a sentence.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::call_dial::DialStage;
use crate::call_media::{LinearResampler, SAMPLE_RATE_HZ};

/// A connection that is there sooner needs no words.
const WAIT_BEFORE: Duration = Duration::from_millis(1200);
/// The tone goes on under the voice, this much softer.
const TONE_UNDER_VOICE: f32 = 0.35;
/// The loudest sample of a sentence. Voices differ a lot in loudness.
const VOICE_PEAK: f32 = 0.35;
/// How fast a sentence that is no longer true fades away.
const FADE: Duration = Duration::from_millis(80);
/// No sentence is this long; what is longer is not a sentence.
const LONGEST: Duration = Duration::from_secs(15);

static ON: AtomicBool = AtomicBool::new(false);

/// The switch in Settings.
pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// What there is to say, in the order in which it can happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Step {
    /// The way to the other device is looked for through our server.
    Server,
    /// Our server is blocked where the person is, and the app goes there through Tor.
    HiddenRoute,
}

impl Step {
    fn now() -> Self {
        match crate::coord_runtime::way_to_coord().socks() {
            None => Step::Server,
            Some(_) => Step::HiddenRoute,
        }
    }

    fn text(self, lang: &str) -> String {
        let key = match self {
            Step::Server => "call_say_server",
            Step::HiddenRoute => "call_say_hidden_route",
        };
        // Marks for the screen, not for a voice.
        crate::i18n::t(lang, key).replace(['\u{200e}', '\u{200f}'], "")
    }
}

type Clip = Arc<Vec<i16>>;

/// Sentences by language: `None` while one is made, or when this device cannot say it.
static CLIPS: Mutex<Option<HashMap<(String, Step), Option<Clip>>>> = Mutex::new(None);

/// The sentence, if it is ready. The first question for it has it made.
fn clip(step: Step) -> Option<Clip> {
    let lang = crate::i18n::current();
    let mut clips = CLIPS.lock().unwrap_or_else(|e| e.into_inner());
    let clips = clips.get_or_insert_default();
    if let Some(known) = clips.get(&(lang.clone(), step)) {
        return known.clone();
    }
    clips.insert((lang.clone(), step), None);
    let make = move || {
        let made = speak(&step.text(&lang), &lang).and_then(|wav| clip_from_wav(&wav));
        match made {
            Ok(clip) => {
                if let Some(clips) = CLIPS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    clips.insert((lang, step), Some(Arc::new(clip)));
                }
            }
            Err(e) => crate::flow_log::info("call", format!("no spoken steps in {lang}: {e}")),
        }
    };
    let _ = std::thread::Builder::new().name("ghalbol-speech".into()).spawn(make);
    None
}

/// A new dial tries again what could not be said before: a voice may have been installed.
pub(crate) fn begin() {
    if let Some(clips) = CLIPS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        clips.retain(|_, clip| clip.is_some());
    }
}

/// The voice of one dial, frame by frame.
#[derive(Default)]
pub(crate) struct StepVoice {
    waited: usize,
    said: Option<Step>,
    clip: Option<Clip>,
    at: usize,
    /// Samples left until the sentence has faded away.
    fading: Option<usize>,
}

fn samples(time: Duration) -> usize {
    (time.as_millis() as usize) * SAMPLE_RATE_HZ as usize / 1000
}

impl StepVoice {
    /// Speaks into the next frame of the tones.
    pub(crate) fn mix(&mut self, stage: DialStage, out: &mut [i16]) {
        if ON.load(Ordering::Relaxed) || self.clip.is_some() {
            self.mix_with(stage, out, Step::now(), clip);
        }
    }

    fn mix_with(
        &mut self,
        stage: DialStage,
        out: &mut [i16],
        step: Step,
        clip: impl Fn(Step) -> Option<Clip>,
    ) {
        let connecting = stage == DialStage::Connecting;
        if connecting && self.clip.is_none() && self.said.is_none_or(|said| said < step) {
            self.waited += out.len();
            // Asked for from the start, so that it is ready in time.
            if let Some(clip) = clip(step)
                && self.waited >= samples(WAIT_BEFORE)
            {
                (self.clip, self.at, self.said, self.fading) = (Some(clip), 0, Some(step), None);
            }
        }
        let Some(clip) = self.clip.as_ref() else {
            return;
        };
        let fade = samples(FADE);
        if !connecting && self.fading.is_none() {
            self.fading = Some(fade);
        }
        for sample in out {
            let left = self.fading.unwrap_or(fade);
            let Some(spoken) = clip.get(self.at).filter(|_| left > 0) else {
                self.clip = None;
                return;
            };
            let loud = left as f32 / fade as f32;
            let tone = f32::from(*sample) * (1.0 - (1.0 - TONE_UNDER_VOICE) * loud);
            *sample = (tone + f32::from(*spoken) * loud) as i16;
            self.at += 1;
            if let Some(left) = self.fading.as_mut() {
                *left -= 1;
            }
        }
    }
}

/// 16-bit PCM from a WAV file, as this app plays it. Programs that write to a pipe don't know the
/// length beforehand, so the sizes in the file may be wrong.
fn clip_from_wav(wav: &[u8]) -> Result<Vec<i16>, String> {
    if wav.get(..4) != Some(b"RIFF") || wav.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".into());
    }
    let u16_at = |b: &[u8], at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let (mut rest, mut format) = (&wav[12..], None);
    loop {
        let size = u32_at(rest, 4).ok_or("no sound in it")? as usize;
        let body = &rest[8..];
        let part = &body[..size.min(body.len())];
        if rest.starts_with(b"fmt ") {
            let channels = u16_at(part, 2).filter(|c| (1..=2).contains(c)).ok_or("channels")?;
            let rate = u32_at(part, 4).filter(|r| (4_000..=192_000).contains(r)).ok_or("sample rate")?;
            if u16_at(part, 14) != Some(16) {
                return Err("not 16 bits".into());
            }
            format = Some((usize::from(channels), rate));
        } else if rest.starts_with(b"data") {
            let (channels, rate) = format.ok_or("no format")?;
            let longest = LONGEST.as_secs() as usize * rate as usize * channels * 2;
            let sound: Vec<f32> = part[..part.len().min(longest)]
                .chunks_exact(2 * channels)
                .map(|all| {
                    let sum: i32 =
                        all.chunks_exact(2).map(|s| i32::from(i16::from_le_bytes([s[0], s[1]]))).sum();
                    sum as f32 / channels as f32
                })
                .collect();
            let loudest = sound.iter().fold(0.0f32, |max, s| max.max(s.abs()));
            if loudest < 100.0 {
                return Err("no sound in it".into());
            }
            let mut even = Vec::new();
            LinearResampler::new(rate, SAMPLE_RATE_HZ).process(&sound, &mut even);
            let gain = VOICE_PEAK * f32::from(i16::MAX) / loudest;
            return Ok(even.into_iter().map(|s| (s * gain) as i16).collect());
        }
        // Parts have an even length.
        rest = body.get(size + size % 2..).ok_or("no sound in it")?;
    }
}

/// The sentence as a WAV file, from the device's own speech.
#[cfg(target_os = "android")]
fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    crate::incoming_call_android::speak(text, lang)
}

#[cfg(target_os = "linux")]
fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    let voice = match lang {
        "zh" | "zh-Hant" => "cmn".to_string(),
        other => other.to_lowercase(),
    };
    let mut last = String::new();
    for program in ["espeak-ng", "espeak"] {
        let spoken = std::process::Command::new(program)
            .args(["-v", &voice, "-s", "150", "--stdout", text])
            .stdin(std::process::Stdio::null())
            .output();
        match spoken {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => return Ok(out.stdout),
            Ok(_) => last = format!("{program} has no voice for it"),
            Err(e) if last.is_empty() => last = format!("{program}: {e}"),
            Err(_) => {}
        }
    }
    Err(last)
}

#[cfg(target_os = "windows")]
fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;
    use windows::core::HSTRING;

    // "zh-Hant" is written in Taiwan and Hong Kong, "zh" in China.
    let wanted = match lang {
        "zh-Hant" => "zh-tw".to_string(),
        "zh" => "zh-cn".to_string(),
        other => other.to_lowercase(),
    };
    let language = |tag: &str| tag.split('-').next().unwrap_or_default().to_string();
    let spoken = || -> windows::core::Result<Option<Vec<u8>>> {
        let mut found = None;
        for voice in SpeechSynthesizer::AllVoices()? {
            let tag = voice.Language()?.to_string().to_lowercase();
            if tag == wanted {
                found = Some(voice);
                break;
            }
            if found.is_none() && language(&tag) == language(&wanted) {
                found = Some(voice);
            }
        }
        let Some(voice) = found else {
            return Ok(None);
        };
        let speech = SpeechSynthesizer::new()?;
        speech.SetVoice(&voice)?;
        let stream = speech.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        let size = reader.LoadAsync(size)?.join()?;
        let mut wav = vec![0; size as usize];
        reader.ReadBytes(&mut wav)?;
        Ok(Some(wav))
    };
    spoken().map_err(|e| e.to_string())?.ok_or_else(|| "no voice for it".to_string())
}

#[cfg(target_vendor = "apple")]
fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
    crate::apple_speech::speak(text, lang)
}

#[cfg(not(any(target_os = "android", target_os = "linux", target_os = "windows", target_vendor = "apple")))]
fn speak(_text: &str, _lang: &str) -> Result<Vec<u8>, String> {
    Err("not on this system".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::FRAME_SAMPLES;

    fn wav(rate: u32, channels: u16, sound: &[i16], size: Option<u32>) -> Vec<u8> {
        let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0".to_vec();
        wav.extend(channels.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * u32::from(channels) * 2).to_le_bytes());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        // A part that nobody asked for, of odd length.
        wav.extend(b"LIST\x03\0\0\0abc\0data");
        wav.extend(size.unwrap_or(bytes.len() as u32).to_le_bytes());
        wav.extend(bytes);
        wav
    }

    #[test]
    fn sound_files_of_every_engine_are_read() {
        let second = |rate: usize| -> Vec<i16> { (0..rate).map(|i| if i % 40 < 20 { 900 } else { -900 }).collect() };
        for (rate, size) in [(22_050, None), (24_000, Some(u32::MAX)), (48_000, None)] {
            let clip = clip_from_wav(&wav(rate, 1, &second(rate as usize), size)).unwrap();
            assert!(clip.len().abs_diff(48_000) < 10, "{rate}: {}", clip.len());
            let loudest = clip.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!((11_000..11_600).contains(&loudest), "every voice is equally loud: {loudest}");
        }
        assert!(clip_from_wav(&wav(48_000, 2, &second(9_600), None)).unwrap().len() < 4_801);
        assert!(clip_from_wav(&wav(48_000, 1, &[0; 500], None)).is_err(), "nothing to hear");
        for broken in [&b""[..], b"RIFF", b"RIFF\0\0\0\0WAVE", b"RIFF\0\0\0\0WAVEdata\xff\xff\xff\xff\0\0"] {
            assert!(clip_from_wav(broken).is_err());
        }
        let whole = wav(48_000, 1, &[500; 40], None);
        (0..whole.len()).for_each(|end| drop(clip_from_wav(&whole[..end])));
    }

    /// Per 20 ms frame of silence: is something spoken into it?
    fn said(voice: &mut StepVoice, stage: DialStage, step: Step, frames: usize) -> Vec<bool> {
        (0..frames)
            .map(|_| {
                let mut out = vec![0i16; FRAME_SAMPLES];
                // Half a second each.
                voice.mix_with(stage, &mut out, step, |_| Some(Arc::new(vec![5_000; 24_000])));
                out.iter().any(|s| *s != 0)
            })
            .collect()
    }

    #[test]
    fn a_step_is_said_once_and_only_when_it_takes_time() {
        let mut quick = StepVoice::default();
        assert!(!said(&mut quick, DialStage::Connecting, Step::Server, 40).contains(&true));
        assert!(!said(&mut quick, DialStage::Ringing, Step::Server, 200).contains(&true));

        let mut slow = StepVoice::default();
        let heard = said(&mut slow, DialStage::Connecting, Step::Server, 300);
        assert_eq!(heard.iter().position(|on| *on), Some(59));
        assert_eq!(heard.iter().filter(|on| **on).count(), 25);
        // The server turns out to be blocked: that is new.
        assert_eq!(said(&mut slow, DialStage::Connecting, Step::HiddenRoute, 300).iter().filter(|on| **on).count(), 25);
        assert!(!said(&mut slow, DialStage::Connecting, Step::Server, 300).contains(&true));
    }

    #[test]
    fn what_is_no_longer_true_fades_away() {
        let mut voice = StepVoice::default();
        assert!(said(&mut voice, DialStage::Connecting, Step::Server, 65)[64]);
        let heard = said(&mut voice, DialStage::Ringing, Step::Server, 30);
        assert_eq!(heard.iter().filter(|on| **on).count(), 4, "80 ms");
        assert!(voice.clip.is_none());
    }

    #[test]
    fn a_dial_without_a_voice_keeps_its_tone() {
        let mut voice = StepVoice::default();
        for _ in 0..200 {
            let mut out = vec![700i16; FRAME_SAMPLES];
            voice.mix_with(DialStage::Connecting, &mut out, Step::Server, |_| None);
            assert_eq!(out, vec![700; FRAME_SAMPLES]);
        }
    }

    #[test]
    fn the_steps_have_words_in_every_language() {
        for lang in crate::i18n::LANGUAGES {
            for step in [Step::Server, Step::HiddenRoute] {
                let text = step.text(lang.code);
                assert!(text.chars().count() > 5 && !text.contains('{') && !text.starts_with('-'), "{}: {text}", lang.code);
            }
        }
    }
}
