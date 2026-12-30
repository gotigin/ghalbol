//! The ring of an incoming call on a computer: it repeats until the call is answered or over. What
//! a caller hears is in `call_dial.rs`.

use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

const RING_HZ: f32 = 880.0;
const PAUSE: Duration = Duration::from_secs(1);
/// Of a call that nobody ends, for whatever reason. Longer than any call rings.
const MOST_TIMES: usize = 60;

/// Dropping the sender stops the ring.
static RINGS: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Asking again for what is so already changes nothing.
pub(crate) fn ring(on: bool) {
    let mut rings = RINGS.lock().unwrap_or_else(|e| e.into_inner());
    if rings.is_some() == on {
        return;
    }
    *rings = None;
    if !on {
        return;
    }
    let (stop, stopped) = channel();
    *rings = Some(stop);
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        let wav = ring_tone();
        for _ in 0..MOST_TIMES {
            sound(&wav);
            if stopped.recv_timeout(PAUSE) != Err(RecvTimeoutError::Timeout) {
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

/// Returns when it has been played.
#[cfg(target_os = "macos")]
fn sound(wav: &[u8]) {
    use objc2::AnyThread;
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSData;
    objc2::rc::autoreleasepool(|_| {
        let Some(sound) = NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(wav)) else {
            return;
        };
        if sound.play() {
            std::thread::sleep(Duration::from_secs_f64(sound.duration().clamp(0.0, 10.0)));
        }
    });
}

/// Returns when it has been played.
#[cfg(target_os = "ios")]
fn sound(wav: &[u8]) {
    use objc2::AnyThread;
    use objc2_avf_audio::AVAudioPlayer;
    use objc2_foundation::NSData;
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: whole objects; the player lives until the sound has ended.
        unsafe {
            let Ok(player) = AVAudioPlayer::initWithData_error(AVAudioPlayer::alloc(), &NSData::with_bytes(wav)) else {
                return;
            };
            if player.play() {
                std::thread::sleep(Duration::from_secs_f64(player.duration().clamp(0.0, 10.0)));
            }
        }
    });
}

fn ring_tone() -> Vec<u8> {
    let rate = 16000u32;
    let samples = rate / 2;
    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for i in 0..samples {
        let t = i as f32 / rate as f32;
        let env = if i < 400 { i as f32 / 400.0 } else { 1.0 };
        let s = (t * RING_HZ * std::f32::consts::TAU).sin() * env * 0.25;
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
        let wav = ring_tone();
        assert!(wav.starts_with(b"RIFF"));
        assert!(wav.windows(4).any(|w| w == b"WAVE"));
        assert!(wav.len() > 44);
    }

    #[test]
    fn it_rings_until_the_call_is_answered() {
        let rings = || RINGS.lock().unwrap().is_some();
        ring(true);
        ring(true);
        assert!(rings());
        ring(false);
        assert!(!rings());
    }
}
