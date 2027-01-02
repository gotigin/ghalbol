//! The iPhone's sound during a call: Apple's audio session in voice call mode, and where the sound
//! goes (ear, loudspeaker or headset). The voice unit itself is in `apple_audio.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    AVAudioSessionInterruptionNotification, AVAudioSessionInterruptionType,
    AVAudioSessionInterruptionTypeKey, AVAudioSessionMediaServicesWereResetNotification,
    AVAudioSessionModeVoiceChat, AVAudioSessionPortBuiltInMic, AVAudioSessionPortBuiltInReceiver,
    AVAudioSessionPortBuiltInSpeaker, AVAudioSessionPortDescription, AVAudioSessionPortOverride,
    AVAudioSessionSetActiveOptions,
};
use objc2_foundation::{NSArray, NSError, NSNotification, NSNotificationCenter, NSNumber};

use super::loudspeaker::{found_devices, known_headset};
use super::{log_audio_info, log_audio_warn};

const HEADSET_POLL: Duration = Duration::from_secs(1);
/// Calls that are on. The session goes back to what it was after the last one.
static ACTIVE: Mutex<usize> = Mutex::new(0);

fn session() -> Retained<AVAudioSession> {
    // SAFETY: the app's one session, which may be used from any thread.
    unsafe { AVAudioSession::sharedInstance() }
}

fn failed(what: &str) -> impl FnOnce(Retained<NSError>) + '_ {
    move |e| log_audio_warn(format!("{what}: {}", e.localizedDescription()))
}

/// A number for the first of these that is not part of the phone itself.
fn outside(ports: &NSArray<AVAudioSessionPortDescription>) -> Option<i32> {
    // SAFETY: constants of AVFAudio, and whole objects.
    let own = unsafe {
        [AVAudioSessionPortBuiltInMic, AVAudioSessionPortBuiltInReceiver, AVAudioSessionPortBuiltInSpeaker]
    };
    ports.iter().find_map(|port| {
        let (kind, id) = unsafe { (port.portType(), port.UID()) };
        let its_own = own.iter().flatten().any(|own| kind.isEqualToString(own));
        (!its_own).then(|| id.to_string().bytes().fold(7i32, |n, b| n.wrapping_mul(31).wrapping_add(b.into())))
    })
}

/// A connected headset. While the loudspeaker is forced the route does not name it, but its
/// microphone is still there to choose; headphones without one are known only from the route.
fn headset(session: &AVAudioSession) -> Option<i32> {
    // SAFETY: whole objects.
    unsafe {
        session
            .availableInputs()
            .and_then(|inputs| outside(&inputs))
            .or_else(|| outside(&session.currentRoute().outputs()))
    }
}

/// Send the sound where it belongs now. Only during a call.
pub fn reroute_call() {
    let Ok(active) = ACTIVE.lock() else { return };
    if *active == 0 {
        return;
    }
    let session = session();
    let headset = headset(&session);
    let speaker = found_devices(true, headset);
    let port = if speaker { AVAudioSessionPortOverride::Speaker } else { AVAudioSessionPortOverride::None };
    // SAFETY: a plain number.
    unsafe { session.overrideOutputAudioPort_error(port) }.unwrap_or_else(failed("loudspeaker"));
    log_audio_info(format!("call sound route: headset {}, speaker {speaker}", headset.is_some()));
    crate::ios_app::dark_at_the_ear(headset.is_none() && !speaker);
}

/// Follow headsets that come and go.
fn follow_headset(stop: &AtomicBool) {
    loop {
        std::thread::park_timeout(HEADSET_POLL);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if headset(&session()) != known_headset() {
            reroute_call();
        }
    }
}

/// iOS had stopped the sound of the call, or gives it only now. Only during a call.
pub fn reopen_call_sound(why: &str) {
    if !ACTIVE.lock().is_ok_and(|active| *active > 0) {
        return;
    }
    log_audio_info(format!("call sound again: {why}"));
    // SAFETY: a plain value.
    unsafe { session().setActive_error(true) }.unwrap_or_else(failed("sound for the call"));
    super::audio_device::open_again();
    reroute_call();
}

/// A phone call or an alarm stops the sound of every app. Afterwards it has to be asked for again.
fn hear_interruptions() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: constants of AVFAudio, which every iOS has.
        let names = unsafe {
            [
                (AVAudioSessionInterruptionNotification, "after another call or an alarm"),
                (AVAudioSessionMediaServicesWereResetNotification, "the sound of iOS began anew"),
            ]
        };
        for (name, why) in names {
            let heard = RcBlock::new(move |note: NonNull<NSNotification>| {
                // SAFETY: iOS gives a whole object for the length of this call.
                if !has_begun(unsafe { note.as_ref() }) {
                    reopen_call_sound(why);
                }
            });
            // SAFETY: the block holds plain words and may run on any thread. It is never taken off.
            let watcher = unsafe {
                NSNotificationCenter::defaultCenter()
                    .addObserverForName_object_queue_usingBlock(name, None, None, &heard)
            };
            std::mem::forget(watcher);
        }
    });
}

/// The interruption begins; the same notice comes at its end.
fn has_begun(note: &NSNotification) -> bool {
    // SAFETY: a constant of AVFAudio, and a dictionary that iOS filled.
    let kind = note.userInfo().zip(unsafe { AVAudioSessionInterruptionTypeKey }).and_then(|(info, key)| {
        info.objectForKey(key)?.downcast::<NSNumber>().ok()
    });
    kind.is_some_and(|kind| kind.unsignedIntegerValue() == AVAudioSessionInterruptionType::Began.0)
}

pub struct CallAudioRoute {
    stop: Arc<AtomicBool>,
    follower: Option<std::thread::JoinHandle<()>>,
}

impl CallAudioRoute {
    /// Before the voice unit opens, which takes what the session allows.
    pub fn start() -> Self {
        hear_interruptions();
        if let Ok(mut active) = ACTIVE.lock() {
            *active += 1;
            // SAFETY: constants of AVFAudio, which every iOS has.
            unsafe {
                if let (Some(category), Some(mode)) = (AVAudioSessionCategoryPlayAndRecord, AVAudioSessionModeVoiceChat) {
                    session()
                        .setCategory_mode_options_error(category, mode, AVAudioSessionCategoryOptions::AllowBluetoothHFP)
                        .unwrap_or_else(failed("call mode"));
                }
                session().setActive_error(true).unwrap_or_else(failed("sound for the call"));
            }
        }
        reroute_call();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_follower = Arc::clone(&stop);
        let follower = std::thread::Builder::new()
            .name("ghalbol-route".into())
            .spawn(move || follow_headset(&stop_follower))
            .map_err(|e| log_audio_warn(format!("headset check: {e}")))
            .ok();
        Self { stop, follower }
    }
}

impl Drop for CallAudioRoute {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.follower.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        let Ok(mut active) = ACTIVE.lock() else { return };
        *active = active.saturating_sub(1);
        if *active == 0 {
            crate::ios_app::dark_at_the_ear(false);
            // The music that played before may go on.
            let tell = AVAudioSessionSetActiveOptions::NotifyOthersOnDeactivation;
            // SAFETY: plain values.
            unsafe { session().setActive_withOptions_error(false, tell) }
                .unwrap_or_else(failed("sound after the call"));
        }
    }
}
