//! A voice note on the device that was named, on Android: the loudspeaker while another app left the
//! phone in call mode, or the ear. Through Java's `AudioTrack`, because Android closes an AAudio
//! stream again and again when that app also plays sound at the ear.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use jni::objects::{JObject, JValue};
use jni::{Env, jni_sig, jni_str};

use super::SAMPLE_RATE_HZ;
use super::android_audio::{NoteAtTheEar, note_way, output_device, with_audio_manager};
use super::loudspeaker::NoteWay;

/// Handed over at once: 20 ms.
const PIECE: usize = SAMPLE_RATE_HZ as usize / 50;
/// How often to look whether headphones came or a call began.
const LOOK: Duration = Duration::from_millis(700);
const ENCODING_PCM_16BIT: i32 = 2;
const CHANNEL_OUT_MONO: i32 = 4;

/// Plays until it is dropped.
pub(crate) struct NoteTrack {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    _dark: Option<NoteAtTheEar>,
}

impl NoteTrack {
    /// To `device`, which `way` names. `gone` is set when the sound has to go another way.
    pub(crate) fn start(
        device: i32,
        way: NoteWay,
        chose_ear: Option<bool>,
        mut next: impl FnMut() -> i16 + Send + 'static,
        gone: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let (ready, is_ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ghalbol-note".into())
            .spawn(move || {
                let played = with_audio_manager(|env, am| {
                    let track = open(env, am, device, way.at_ear)?;
                    let _ = ready.send(());
                    let goes_on = || !stopped.load(Ordering::Relaxed);
                    let changed = || {
                        let now = note_way(chose_ear);
                        (now.outside, now.at_ear) != (way.outside, way.at_ear)
                    };
                    let played = feed(env, &track, &mut next, goes_on, changed);
                    // What waits in the track is not played: the note was stopped, or goes on from there.
                    for name in [jni_str!("pause"), jni_str!("flush"), jni_str!("release")] {
                        env.call_method(&track, name, jni_sig!(() -> void), &[])?;
                    }
                    played
                });
                if let Err(e) = played {
                    super::log_audio_warn(format!("voice note track: {e}"));
                }
                gone.store(true, Ordering::Relaxed);
            })
            .map_err(|e| format!("voice note thread: {e}"))?;
        let dark = way.at_ear.then(NoteAtTheEar::start);
        let started = Self { stop, thread: Some(thread), _dark: dark };
        is_ready.recv().map_err(|_| "the speaker did not open".to_string())?;
        Ok(started)
    }
}

impl Drop for NoteTrack {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Until the note is stopped, the track fails, or the way of the sound `changed`.
fn feed(
    env: &mut Env,
    track: &JObject,
    next: &mut impl FnMut() -> i16,
    goes_on: impl Fn() -> bool,
    changed: impl Fn() -> bool,
) -> jni::errors::Result<()> {
    let samples = env.new_short_array(PIECE)?;
    let mut piece = [0i16; PIECE];
    let mut looked = Instant::now();
    while goes_on() {
        piece.fill_with(&mut *next);
        samples.set_region(env, 0, &piece)?;
        // Waits until there is room.
        let taken = env
            .call_method(
                track,
                jni_str!("write"),
                jni_sig!((short[], int, int) -> int),
                &[JValue::Object(&samples), JValue::Int(0), JValue::Int(PIECE as i32)],
            )?
            .i()?;
        if taken < 0 {
            super::log_audio_warn(format!("voice note track: error {taken}"));
            return Ok(());
        }
        if looked.elapsed() >= LOOK {
            looked = Instant::now();
            if changed() {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn open<'a>(
    env: &mut Env<'a>,
    am: &JObject,
    device: i32,
    at_ear: bool,
) -> jni::errors::Result<JObject<'a>> {
    const USAGE_MEDIA: i32 = 1;
    const USAGE_VOICE_COMMUNICATION: i32 = 2;
    const CONTENT_TYPE_SPEECH: i32 = 1;
    const MODE_STREAM: i32 = 1;
    const PERFORMANCE_MODE_NONE: i32 = 0;
    /// Gives the sound a way of its own through the phone. Otherwise it is mixed with what another
    /// app plays at the ear, and goes there with it.
    const PERFORMANCE_MODE_POWER_SAVING: i32 = 2;
    let rate = SAMPLE_RATE_HZ as i32;
    // Android itself plays the second at the ear, with the volume of calls.
    let usage = if at_ear { USAGE_VOICE_COMMUNICATION } else { USAGE_MEDIA };

    let class = env.find_class(jni_str!("android/media/AudioAttributes$Builder"))?;
    let builder = env.new_object(class, jni_sig!(() -> void), &[])?;
    for (name, value) in [
        (jni_str!("setUsage"), usage),
        (jni_str!("setContentType"), CONTENT_TYPE_SPEECH),
    ] {
        let sig = jni_sig!("(I)Landroid/media/AudioAttributes$Builder;");
        env.call_method(&builder, name, sig, &[JValue::Int(value)])?;
    }
    let build = jni_str!("build");
    let attributes = env
        .call_method(&builder, build, jni_sig!(() -> android.media.AudioAttributes), &[])?
        .l()?;

    let class = env.find_class(jni_str!("android/media/AudioFormat$Builder"))?;
    let builder = env.new_object(class, jni_sig!(() -> void), &[])?;
    for (name, value) in [
        (jni_str!("setEncoding"), ENCODING_PCM_16BIT),
        (jni_str!("setSampleRate"), rate),
        (jni_str!("setChannelMask"), CHANNEL_OUT_MONO),
    ] {
        let sig = jni_sig!("(I)Landroid/media/AudioFormat$Builder;");
        env.call_method(&builder, name, sig, &[JValue::Int(value)])?;
    }
    let format = env
        .call_method(&builder, build, jni_sig!(() -> android.media.AudioFormat), &[])?
        .l()?;

    let class = env.find_class(jni_str!("android/media/AudioTrack"))?;
    let least = env
        .call_static_method(
            &class,
            jni_str!("getMinBufferSize"),
            jni_sig!((int, int, int) -> int),
            &[JValue::Int(rate), JValue::Int(CHANNEL_OUT_MONO), JValue::Int(ENCODING_PCM_16BIT)],
        )?
        .i()?;
    // At least 80 ms, two bytes each.
    let bytes = least.max((PIECE * 4 * 2) as i32);
    let class = env.find_class(jni_str!("android/media/AudioTrack$Builder"))?;
    let builder = env.new_object(class, jni_sig!(() -> void), &[])?;
    env.call_method(
        &builder,
        jni_str!("setAudioAttributes"),
        jni_sig!("(Landroid/media/AudioAttributes;)Landroid/media/AudioTrack$Builder;"),
        &[JValue::Object(&attributes)],
    )?;
    env.call_method(
        &builder,
        jni_str!("setAudioFormat"),
        jni_sig!("(Landroid/media/AudioFormat;)Landroid/media/AudioTrack$Builder;"),
        &[JValue::Object(&format)],
    )?;
    let performance = if at_ear { PERFORMANCE_MODE_NONE } else { PERFORMANCE_MODE_POWER_SAVING };
    for (name, value) in [
        (jni_str!("setBufferSizeInBytes"), bytes),
        (jni_str!("setTransferMode"), MODE_STREAM),
        (jni_str!("setPerformanceMode"), performance),
    ] {
        let sig = jni_sig!("(I)Landroid/media/AudioTrack$Builder;");
        env.call_method(&builder, name, sig, &[JValue::Int(value)])?;
    }
    let track = env
        .call_method(&builder, build, jni_sig!(() -> android.media.AudioTrack), &[])?
        .l()?;
    if let Some(device) = output_device(env, am, device)? {
        env.call_method(
            &track,
            jni_str!("setPreferredDevice"),
            jni_sig!((android.media.AudioDeviceInfo) -> boolean),
            &[JValue::Object(&device)],
        )?;
    }
    env.call_method(&track, jni_str!("play"), jni_sig!(() -> void), &[])?;
    Ok(track)
}
