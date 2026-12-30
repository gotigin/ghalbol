//! The iPhone's own call page (CallKit), for a call that arrives while GhalBol is not in front.
//!
//! In front, GhalBol's own page rings. Behind another app or on a locked phone only Apple's page may
//! ring as long as a call does, and with it a call can be answered there. Apple's page also makes room
//! between GhalBol's calls and those of the phone.
//!
//! What happens to the call is decided in one place, `call_state`: a thread looks there while a call
//! is on Apple's page, and tells it what changed.

use std::sync::{Mutex, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::Duration;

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
use crate::flow_log::{info, warn};

const LOOK_EVERY: Duration = Duration::from_millis(500);

/// The call that is on Apple's page.
struct Shown {
    call_id: String,
    peer: String,
    uuid: Retained<NSUUID>,
    /// Apple's page knows that it is answered.
    answered: bool,
    muted: bool,
    watcher: Thread,
}

// SAFETY: a UUID never changes.
unsafe impl Send for Shown {}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

fn shown() -> std::sync::MutexGuard<'static, Option<Shown>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

struct Provider(Retained<CXProvider>, #[allow(dead_code)] Retained<Listener>);

// SAFETY: Apple's provider may be used from any thread, and the listener has no state.
unsafe impl Send for Provider {}
// SAFETY: as above.
unsafe impl Sync for Provider {}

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
            let how = CXProviderConfiguration::init(CXProviderConfiguration::alloc());
            how.setSupportsVideo(true);
            how.setMaximumCallsPerCallGroup(1);
            how.setMaximumCallGroups(1);
            // The phone's own list of calls goes to Apple's cloud, and GhalBol has its own.
            how.setIncludesCallsInRecents(false);
            let provider = CXProvider::initWithConfiguration(CXProvider::alloc(), &how);
            provider.setDelegate_queue(Some(ProtocolObject::from_ref(&*listener)), None);
            provider
        };
        Provider(provider, listener)
    });
    &provider.0
}

/// Ring on Apple's page. A call that is there already stays as it is.
pub(crate) fn show(peer: &str, call_id: &str) {
    let mut shown = shown();
    if call_id.trim().is_empty() || shown.is_some() {
        return;
    }
    let watcher: std::io::Result<JoinHandle<()>> =
        std::thread::Builder::new().name("ghalbol-call-page".into()).spawn(follow);
    let watcher = match watcher {
        Ok(watcher) => watcher.thread().clone(),
        Err(e) => return warn("call", format!("call page: {e}")),
    };
    let uuid = NSUUID::new();
    // SAFETY: whole objects, and a block that takes an error or nothing.
    unsafe {
        let update = CXCallUpdate::new();
        let name = NSString::from_str(&crate::host::peer_display_name(peer));
        // What the page and Siri take for a number. The contact's key would be one that Apple keeps.
        let handle = CXHandle::initWithType_value(CXHandle::alloc(), CXHandleType::Generic, &name);
        update.setRemoteHandle(Some(&handle));
        update.setLocalizedCallerName(Some(&name));
        update.setHasVideo(call_state::peer_call_video_enabled(peer));
        update.setSupportsHolding(false);
        update.setSupportsGrouping(false);
        update.setSupportsUngrouping(false);
        update.setSupportsDTMF(false);
        let done = RcBlock::new(|error: *mut NSError| {
            // Do Not Disturb, for example. The missed call is noted when the ringing is over.
            if let Some(error) = error.as_ref() {
                warn("call", format!("iOS does not show the call: {}", error.localizedDescription()));
                self::shown().take();
            }
        });
        provider().reportNewIncomingCallWithUUID_update_completion(&uuid, &update, &done);
    }
    info("call", "incoming call on the page of iOS");
    let (call_id, peer) = (call_id.trim().to_string(), peer.to_string());
    *shown = Some(Shown { call_id, peer, uuid, answered: false, muted: false, watcher });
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
                // SAFETY: whole objects.
                unsafe { provider().reportCallWithUUID_endedAtDate_reason(&call.uuid, None, why) };
                *shown = None;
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
            if first {
                off_main("answer", crate::host::accept_incoming_call);
            }
            // SAFETY: a whole object, once.
            unsafe { action.fulfill() };
        }

        #[unsafe(method(provider:performEndCallAction:))]
        fn end(&self, _: &CXProvider, action: &CXEndCallAction) {
            if shown().take().is_some() {
                off_main("end", crate::host::end_call);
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
