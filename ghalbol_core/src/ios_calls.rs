//! The iPhone's own call page (CallKit), for a call that arrives while GhalBol is not in front.
//!
//! In front, GhalBol's own page rings. Behind another app or on a locked phone only Apple's page may
//! ring as long as a call does, and with it a call can be answered there. Apple's page also makes room
//! between GhalBol's calls and those of the phone.
//!
//! A wake-up signal says only that somebody calls. iOS wants the page at once, so it rings with the
//! app's name until the call itself has arrived ([`signal`]).
//!
//! What happens to the call is decided in one place, `call_state`: a thread looks there while a call
//! is on Apple's page, and tells it what changed.

use std::sync::{Mutex, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_avf_audio::AVAudioSession;
use objc2_call_kit::{
    CXAction, CXAnswerCallAction, CXCallController, CXCallEndedReason, CXCallUpdate, CXEndCallAction,
    CXHandle, CXHandleType, CXProvider, CXProviderConfiguration, CXProviderDelegate,
    CXSetMutedCallAction, CXTransaction,
};
use objc2_foundation::{NSError, NSObjectProtocol, NSString, NSUUID};

use crate::call_state::{self, CallPhase};
use crate::desktop_notice::{Click, Kind, Notice};
use crate::flow_log::{info, warn};

const LOOK_EVERY: Duration = Duration::from_millis(500);
/// The caller asks for another signal every 5 seconds while it dials (`wake.rs`). One may get lost.
const SIGNAL_LASTS: Duration = Duration::from_secs(12);
/// A signal this soon after the end of a call belongs to that call.
const LATE_SIGNAL: Duration = Duration::from_secs(8);

/// The call that is on Apple's page.
struct Shown {
    /// Empty as long as only the signal has come.
    call_id: String,
    peer: String,
    uuid: Retained<NSUUID>,
    /// Apple's page knows that it is answered.
    answered: bool,
    muted: bool,
    last_signal: Instant,
    watcher: Thread,
}

// SAFETY: a UUID never changes.
unsafe impl Send for Shown {}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// When the last call was over, and whether the person declined it before it had arrived.
static OVER: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

fn note_over(declined: bool) {
    *OVER.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), declined));
}

fn just_over() -> Option<bool> {
    let over = OVER.lock().unwrap_or_else(|e| e.into_inner());
    over.filter(|(at, _)| at.elapsed() < LATE_SIGNAL).map(|(_, declined)| declined)
}

fn shown() -> std::sync::MutexGuard<'static, Option<Shown>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

struct Provider(Retained<CXProvider>, #[allow(dead_code)] Retained<Listener>);

// SAFETY: Apple's provider may be used from any thread, and the listener has no state.
unsafe impl Send for Provider {}
// SAFETY: as above.
unsafe impl Sync for Provider {}

fn configuration() -> Retained<CXProviderConfiguration> {
    // SAFETY: whole objects.
    unsafe {
        let how = CXProviderConfiguration::init(CXProviderConfiguration::alloc());
        how.setSupportsVideo(true);
        how.setMaximumCallsPerCallGroup(1);
        how.setMaximumCallGroups(1);
        // The phone's own list of calls goes to Apple's cloud, and GhalBol has its own.
        how.setIncludesCallsInRecents(false);
        how.setRingtoneSound(crate::ios_sounds::ringtone().as_deref());
        how
    }
}

/// The next call rings with the ringtone that is chosen now.
pub(crate) fn ringtone_changed() {
    // SAFETY: a whole object.
    unsafe { provider().setConfiguration(&configuration()) };
}

fn provider() -> &'static CXProvider {
    static PROVIDER: OnceLock<Provider> = OnceLock::new();
    let provider = PROVIDER.get_or_init(|| {
        let listener: Retained<Listener> = {
            let new = Listener::alloc().set_ivars(());
            // SAFETY: the initializer of NSObject.
            unsafe { msg_send![super(new), init] }
        };
        // SAFETY: whole objects; the listener lives as long as the provider, which keeps only a weak
        // link to it. Without a queue its methods come on the main thread.
        let provider = unsafe {
            let provider = CXProvider::initWithConfiguration(CXProvider::alloc(), &configuration());
            provider.setDelegate_queue(Some(ProtocolObject::from_ref(&*listener)), None);
            provider
        };
        Provider(provider, listener)
    });
    &provider.0
}

/// What the page says of a call. The contact's key as the handle would be one that Apple keeps.
fn words(name: &str, video: bool) -> Retained<CXCallUpdate> {
    // SAFETY: whole objects.
    unsafe {
        let update = CXCallUpdate::new();
        let name = NSString::from_str(name);
        let handle = CXHandle::initWithType_value(CXHandle::alloc(), CXHandleType::Generic, &name);
        update.setRemoteHandle(Some(&handle));
        update.setLocalizedCallerName(Some(&name));
        update.setHasVideo(video);
        update.setSupportsHolding(false);
        update.setSupportsGrouping(false);
        update.setSupportsUngrouping(false);
        update.setSupportsDTMF(false);
        update
    }
}

fn words_for(peer: &str) -> Retained<CXCallUpdate> {
    words(&crate::host::peer_display_name(peer), call_state::peer_call_video_enabled(peer))
}

/// Before GhalBol knows who calls. A closed account has to be opened first.
fn words_before() -> Retained<CXCallUpdate> {
    let open = crate::session_runtime::unlocked_identity_clone().is_ok();
    words(&if open { "GhalBol".to_string() } else { crate::i18n::tc("notify_open_app") }, false)
}

fn report(uuid: &NSUUID, update: &CXCallUpdate, failed: impl Fn(&NSError) + 'static) {
    let done = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: an error or nothing.
        if let Some(error) = unsafe { error.as_ref() } {
            failed(error);
        }
    });
    // SAFETY: whole objects, and a block that takes an error or nothing.
    unsafe { provider().reportNewIncomingCallWithUUID_update_completion(uuid, update, &done) };
}

fn report_end(uuid: &NSUUID, why: CXCallEndedReason) {
    // SAFETY: whole objects.
    unsafe { provider().reportCallWithUUID_endedAtDate_reason(uuid, None, why) };
}

/// Ring on Apple's page. A call that is there already stays as it is.
pub(crate) fn show(peer: &str, call_id: &str) {
    if call_id.trim().is_empty() {
        return;
    }
    let mut shown = shown();
    match shown.as_mut() {
        Some(call) if call.call_id.is_empty() => return adopt(call, peer, call_id),
        Some(_) => return,
        None => {}
    }
    if just_over() == Some(true) {
        info("call", "the call that was declined before it arrived");
        return off_main("decline", crate::host::end_call);
    }
    ring(&mut shown, peer, call_id, &words_for(peer));
}

/// GhalBol's own page is in front. Only iOS can play the phone's own ringtone, so for that one Apple's
/// page comes as well, as a strip at the top.
pub(crate) fn ring_in_front() {
    if crate::ios_sounds::ringtone().is_none()
        && let Some((peer, call_id)) = call_state::first_incoming_ringing()
    {
        show(&peer, &call_id);
    }
}

fn ring(shown: &mut Option<Shown>, peer: &str, call_id: &str, update: &CXCallUpdate) {
    // The simulated iPhone has no such page and declines the call at once. There GhalBol's own rings.
    if cfg!(target_abi = "sim") {
        return info("call", "a simulated iPhone has no page for calls");
    }
    // A sound that is being tried in Settings.
    let _ = crate::desktop_sounds::stop_sound();
    let watcher: std::io::Result<JoinHandle<()>> =
        std::thread::Builder::new().name("ghalbol-call-page".into()).spawn(follow);
    let watcher = match watcher {
        Ok(watcher) => watcher.thread().clone(),
        Err(e) => return warn("call", format!("call page: {e}")),
    };
    let uuid = NSUUID::new();
    report(&uuid, update, |error| {
        // Do Not Disturb, for example. The missed call is noted when the ringing is over.
        warn("call", format!("iOS does not show the call: {}", error.localizedDescription()));
        self::shown().take();
    });
    info("call", "incoming call on the page of iOS");
    let (call_id, peer) = (call_id.trim().to_string(), peer.to_string());
    let last_signal = Instant::now();
    *shown = Some(Shown { call_id, peer, uuid, answered: false, muted: false, last_signal, watcher });
}

/// A signal for a call came. iOS ends an app that does not report a call for each of them.
pub(crate) fn signal() {
    let mut shown = shown();
    if let Some(call) = shown.as_mut() {
        info("call", "wake-up signal for the call that is on the page");
        call.last_signal = Instant::now();
        // iOS knows it already and changes nothing.
        let update = if call.call_id.is_empty() { words_before() } else { words_for(&call.peer) };
        return report(&call.uuid, &update, |_| {});
    }
    if let Some(declined) = just_over() {
        info("call", "late wake-up signal for a call");
        let uuid = NSUUID::new();
        report(&uuid, &words_before(), |_| {});
        report_end(&uuid, CXCallEndedReason::RemoteEnded);
        if declined {
            note_over(true);
        }
        return;
    }
    info("call", "wake-up signal for a call");
    ring(&mut shown, "", "", &words_before());
    drop(shown);
    let woken = std::thread::Builder::new().name("ghalbol-woken".into()).spawn(|| {
        if crate::ios_wake::account_opens() {
            crate::background::look_at_connections();
        }
    });
    if let Err(e) = woken {
        warn("call", format!("wake-up signal: {e}"));
    }
}

/// The call that rings on the page has arrived.
fn adopt(call: &mut Shown, peer: &str, call_id: &str) {
    call.call_id = call_id.trim().to_string();
    call.peer = peer.to_string();
    // SAFETY: whole objects.
    unsafe { provider().reportCallWithUUID_updated(&call.uuid, &words_for(peer)) };
    if call.answered {
        off_main("answer", crate::host::accept_incoming_call);
    }
}

/// The call that is on now, ringing or answered.
fn call_now() -> Option<(String, String)> {
    call_state::first_incoming_ringing()
        .or_else(|| crate::p2p::call_active::snapshot().map(|s| (s.peer_public_key_hex, s.call_id)))
}

/// Nobody calls any more, and GhalBol never learned who it was.
fn tell_missed() {
    if crate::session_runtime::unlocked_identity_clone().is_ok() {
        return;
    }
    crate::desktop_notice::show(
        "closed-call".into(),
        Notice {
            kind: Kind::MissedCall,
            title: crate::i18n::tc("notify_missed_call"),
            body: crate::i18n::tc("notify_open_app"),
            click: Click::Unlock,
            reply: None,
        },
    );
}

/// Apple's page rings, or shows a call that goes on.
pub(crate) fn is_up() -> bool {
    shown().is_some()
}

/// Something happened to the call: look at once.
pub(crate) fn look() {
    if let Some(shown) = &*shown() {
        shown.watcher.unpark();
    }
}

/// Runs while a call is on Apple's page.
fn follow() {
    loop {
        std::thread::park_timeout(LOOK_EVERY);
        let mut shown = shown();
        let Some(call) = shown.as_mut() else { return };
        if call.call_id.is_empty() {
            if let Some((peer, call_id)) = call_now() {
                adopt(call, &peer, &call_id);
            } else if call.last_signal.elapsed() > SIGNAL_LASTS {
                report_end(&call.uuid, CXCallEndedReason::Unanswered);
                *shown = None;
                note_over(false);
                return tell_missed();
            }
            continue;
        }
        let now = call_state::snapshot_for_peer(&call.peer);
        let phase = if now.call_id.as_deref() == Some(&*call.call_id) { now.phase } else { CallPhase::Idle };
        match phase {
            CallPhase::IncomingRinging => {}
            CallPhase::Connected | CallPhase::OutgoingRinging => {
                if !std::mem::replace(&mut call.answered, true) {
                    // Answered on GhalBol's page.
                    let action = CXAnswerCallAction::alloc();
                    // SAFETY: whole objects.
                    ask(&*unsafe { CXAnswerCallAction::initWithCallUUID(action, &call.uuid) });
                }
                let muted = crate::host::mic_muted();
                if std::mem::replace(&mut call.muted, muted) != muted {
                    let action = CXSetMutedCallAction::alloc();
                    // SAFETY: whole objects.
                    ask(&*unsafe { CXSetMutedCallAction::initWithCallUUID_muted(action, &call.uuid, muted) });
                }
            }
            CallPhase::Idle => {
                let why = if call.answered { CXCallEndedReason::RemoteEnded } else { CXCallEndedReason::Unanswered };
                report_end(&call.uuid, why);
                *shown = None;
                note_over(false);
                return;
            }
        }
    }
}

/// Have Apple's page do what was done on GhalBol's. It comes back to the listener.
fn ask(action: &CXAction) {
    let done = RcBlock::new(|error: *mut NSError| {
        // SAFETY: an error or nothing.
        if let Some(error) = unsafe { error.as_ref() } {
            warn("call", format!("call page: {}", error.localizedDescription()));
        }
    });
    // SAFETY: whole objects, and a block that takes an error or nothing.
    unsafe {
        let transaction = CXTransaction::initWithAction(CXTransaction::alloc(), action);
        CXCallController::new().requestTransaction_completion(&transaction, &done);
    }
}

/// Not on the main thread: an answer waits for the call's connection and sound.
fn off_main(what: &'static str, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = work() {
            warn("call", format!("{what} on the page of iOS: {e}"));
        }
        look();
    });
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GhalbolCallListener"]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    // SAFETY: the signatures are those of the protocol.
    unsafe impl CXProviderDelegate for Listener {
        #[unsafe(method(providerDidReset:))]
        fn reset(&self, _: &CXProvider) {
            if shown().take().is_some() {
                off_main("end", crate::host::end_call);
            }
        }

        #[unsafe(method(provider:performAnswerCallAction:))]
        fn answer(&self, _: &CXProvider, action: &CXAnswerCallAction) {
            let first = shown().as_mut().is_some_and(|call| !std::mem::replace(&mut call.answered, true));
            // Otherwise it is answered as soon as it has arrived.
            let arrived = shown().as_ref().is_some_and(|call| !call.call_id.is_empty());
            if first && arrived {
                off_main("answer", crate::host::accept_incoming_call);
            }
            // SAFETY: a whole object, once.
            unsafe { action.fulfill() };
        }

        #[unsafe(method(provider:performEndCallAction:))]
        fn end(&self, _: &CXProvider, action: &CXEndCallAction) {
            let ended = shown().take();
            if let Some(call) = ended {
                let arrived = !call.call_id.is_empty();
                note_over(!arrived);
                if arrived {
                    off_main("end", crate::host::end_call);
                }
            }
            // SAFETY: a whole object, once.
            unsafe { action.fulfill() };
        }

        #[unsafe(method(provider:performSetMutedCallAction:))]
        fn mute(&self, _: &CXProvider, action: &CXSetMutedCallAction) {
            // SAFETY: a whole object.
            let muted = unsafe { action.isMuted() };
            let news = shown().as_mut().is_some_and(|call| std::mem::replace(&mut call.muted, muted) != muted);
            if news {
                off_main("mute", move || crate::host::set_mic_muted(muted));
            }
            // SAFETY: a whole object, once.
            unsafe { action.fulfill() };
        }

        /// Only from here on may a call that was answered on Apple's page be heard.
        #[unsafe(method(provider:didActivateAudioSession:))]
        fn sound(&self, _: &CXProvider, _: &AVAudioSession) {
            crate::call_media::reopen_call_sound("the page of iOS");
        }
    }
);
