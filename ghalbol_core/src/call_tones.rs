//! The tones of a call on a computer: they repeat until the call is answered or over.

use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tone {
    /// Somebody calls.
    Ring,
    /// We call, and the other side has not answered yet.
    Ringback,
}

impl Tone {
    fn hz(self) -> f32 {
        match self {
            Tone::Ring => 880.0,
            Tone::Ringback => 440.0,
        }
    }

    fn pause(self) -> Duration {
        match self {
            Tone::Ring => Duration::from_millis(1000),
            Tone::Ringback => Duration::from_millis(3000),
        }
    }
}

/// Of a call that nobody ends, for whatever reason. Longer than any call rings.
const MOST_TIMES: usize = 60;

/// The tone that plays. Dropping the sender stops it.
static PLAYING: Mutex<Option<(Tone, Sender<()>)>> = Mutex::new(None);

/// From now on this tone, or none. Asking again for the one that plays changes nothing.
pub(crate) fn play(tone: Option<Tone>) {
    let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    if playing.as_ref().map(|(tone, _)| *tone) == tone {
        return;
    }
    *playing = None;
    let Some(tone) = tone else { return };
    let (stop, stopped) = channel();
    *playing = Some((tone, stop));
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        let wav = ring_tone(tone.hz());
        for _ in 0..MOST_TIMES {
            sound(&wav);
            if stopped.recv_timeout(tone.pause()) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
}

/// Returns when it has been played.
#[cfg(target_os = "linux")]
fn sound(wav: &[u8]) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    for player in ["paplay", "aplay"] {
        let started = Command::new(player)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = started else { continue };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(wav);
        }
        if child.wait().is_ok_and(|status| status.success()) {
            return;
        }
    }
}

/// Returns when it has been played.
#[cfg(target_os = "windows")]
fn sound(wav: &[u8]) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    use windows::core::PCWSTR;
    // SAFETY: with SND_MEMORY the pointer is a whole sound file, and SND_SYNC keeps it only
    // during the call.
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
    }
}

fn ring_tone(hz: f32) -> Vec<u8> {
    let rate = 16000u32;
    let samples = rate / 2;
    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for i in 0..samples {
        let t = i as f32 / rate as f32;
        let env = if i < 400 { i as f32 / 400.0 } else { 1.0 };
        let s = (t * hz * std::f32::consts::TAU).sin() * env * 0.25;
        pcm.extend_from_slice(&((s * i16::MAX as f32) as i16).to_le_bytes());
    }
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wav_is_a_pcm_file() {
        let wav = ring_tone(880.0);
        assert!(wav.starts_with(b"RIFF"));
        assert!(wav.windows(4).any(|w| w == b"WAVE"));
        assert!(wav.len() > 44);
    }

    #[test]
    fn a_tone_plays_until_the_call_is_answered() {
        let now = || PLAYING.lock().unwrap().as_ref().map(|(tone, _)| *tone);
        play(Some(Tone::Ring));
        play(Some(Tone::Ring));
        assert_eq!(now(), Some(Tone::Ring));
        play(Some(Tone::Ringback));
        assert_eq!(now(), Some(Tone::Ringback));
        play(None);
        assert_eq!(now(), None);
    }
}
