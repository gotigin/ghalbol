//! The wake-up signal on an iPhone: Apple's push service wakes an app that iOS has paused or ended.
//!
//! Two kinds, because iOS wants to show something at once. A signal for a call (PushKit) must bring
//! up Apple's call page, or iOS ends the app and stops the signals. For a message iOS itself shows a
//! notice with fixed words, and lets the app run for a moment; the app then puts its own notice in
//! that place. Neither says who writes or calls. `docs/IPHONE_PLAN.md`.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use block2::{Block, DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSData, NSError, NSNotification, NSNotificationCenter, NSObjectProtocol, NSSet, NSString,
    NSUserDefaults,
};
use objc2_push_kit::{
    PKPushCredentials, PKPushPayload, PKPushRegistry, PKPushRegistryDelegate, PKPushType, PKPushTypeVoIP,
};
use objc2_ui_kit::{UIApplication, UIApplicationDidFinishLaunchingNotification};
use objc2_user_notifications::UNUserNotificationCenter;

use crate::flow_log::{info, warn};
use crate::ios_app::on_main;

/// iOS gives the app about half a minute after a signal for a message.
const FETCHES: Duration = Duration::from_secs(20);
/// The name of the notice that the signal brought (`apns-collapse-id` in `ghalbol_delivery`).
const NOTICE: &str = "m";
/// Kept by iOS: this phone has asked for addresses, and nobody has logged out since.
const WANTED: &str = "ghalbol.wake";
/// Makepad tells of these by these names (`patches/makepad/ios_scene_and_links.rs.patch`).
const ADDRESS_KNOWN: &str = "MakepadPushToken";
const WOKEN: &str = "MakepadPush";
const REFUSED: &str = "MakepadPushRefused";

/// Opens the account without a question, if this phone does so. False: it stays closed.
static OPEN_ACCOUNT: OnceLock<fn() -> bool> = OnceLock::new();
/// When iOS last showed a notice of its own, with a sound.
static RANG: Mutex<Option<Instant>> = Mutex::new(None);

thread_local! {
    /// On the main thread. iOS keeps only a weak link to the listener.
    static CALLS: RefCell<Option<(Retained<PKPushRegistry>, Retained<Listener>)>> = const { RefCell::new(None) };
}

fn hear(name: &NSString, work: impl Fn(&NSNotification) + 'static) {
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        // SAFETY: iOS gives a whole object for the length of this call.
        work(unsafe { note.as_ref() });
    });
    // SAFETY: what the blocks here use may be used from any thread. They are never taken off.
    let watcher = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
    };
    std::mem::forget(watcher);
}

/// Before the app starts. iOS may have started it for a signal, and then there is no window.
pub(crate) fn at_start(open_account: fn() -> bool) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = OPEN_ACCOUNT.set(open_account);
        // SAFETY: a constant of UIKit.
        hear(unsafe { UIApplicationDidFinishLaunchingNotification }, |_| {
            if let Some(main) = MainThreadMarker::new()
                && NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(WANTED))
            {
                listen(main);
            }
        });
        hear(&NSString::from_str(ADDRESS_KNOWN), |note| {
            if let Some(token) = note.object().and_then(|token| token.downcast::<NSData>().ok()) {
                known("notice", &token);
            }
        });
        hear(&NSString::from_str(REFUSED), |note| {
            let why = note.object().and_then(|error| error.downcast::<NSError>().ok());
            let why = why.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
            warn("app", format!("wake-up signal: iOS gives no address: {why}"));
        });
        hear(&NSString::from_str(WOKEN), |note| {
            if let Some(done) = note.object() {
                // SAFETY: the patch hands over iOS's block, which takes a UIBackgroundFetchResult.
                let done = unsafe { RcBlock::copy(Retained::as_ptr(&done).cast::<Block<dyn Fn(usize)>>().cast_mut()) };
                if let Some(done) = done {
                    message_waits(Done(done));
                }
            }
        });
    });
}

/// Get this phone's addresses. Asked at every connection: iOS may give new ones.
pub(crate) fn ask() {
    on_main(|main| {
        NSUserDefaults::standardUserDefaults().setBool_forKey(true, &NSString::from_str(WANTED));
        listen(main);
    });
}

/// After log out no signal may come any more.
pub(crate) fn forget() {
    on_main(|main| {
        NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(WANTED));
        UIApplication::sharedApplication(main).unregisterForRemoteNotifications();
        CALLS.with_borrow_mut(|calls| {
            if let Some((registry, _)) = calls.take() {
                // SAFETY: an empty set of names.
                unsafe { registry.setDesiredPushTypes(Some(&NSSet::new())) };
            }
        });
    });
}

fn listen(main: MainThreadMarker) {
    info("app", "wake-up signal: asking iOS for the addresses");
    UIApplication::sharedApplication(main).registerForRemoteNotifications();
    CALLS.with_borrow_mut(|calls| {
        // SAFETY: whole objects on the main thread, whose queue the registry uses; the listener stays
        // as long as the registry.
        unsafe {
            if let Some((registry, _)) = calls {
                if let Some(token) = registry.pushTokenForType(PKPushTypeVoIP) {
                    known("call", &token);
                }
                return;
            }
            let listener: Retained<Listener> = msg_send![super(Listener::alloc().set_ivars(())), init];
            let registry = PKPushRegistry::initWithQueue(PKPushRegistry::alloc(), None);
            registry.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
            registry.setDesiredPushTypes(Some(&NSSet::from_slice(&[PKPushTypeVoIP])));
            *calls = Some((registry, listener));
        }
    });
}

fn known(kind: &str, token: &NSData) {
    info("app", format!("wake-up signal: address for a {kind} known"));
    crate::wake::address_known(kind, &hex::encode(token.to_vec()));
}

/// Whether the account is open, or opens now.
pub(crate) fn account_opens() -> bool {
    crate::session_runtime::unlocked_identity_clone().is_ok() || OPEN_ACCOUNT.get().is_some_and(|open| open())
}

/// iOS has shown "New message" with a sound a moment ago: ours for the same message needs none.
pub(crate) fn rang_lately() -> bool {
    RANG.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() < FETCHES)
}

struct Done(RcBlock<dyn Fn(usize)>);

// SAFETY: iOS's block, which is called once and on the main thread.
unsafe impl Send for Done {}

/// Get what waits in the time that iOS gives, and say when we are ready.
fn message_waits(done: Done) {
    *RANG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    let fetched = std::thread::Builder::new().name("ghalbol-woken".into()).spawn(move || {
        let open = account_opens();
        info("app", format!("wake-up signal for a message, account open={open}"));
        if open {
            crate::background::look_at_connections();
            std::thread::sleep(FETCHES);
        }
        on_main(move |_| {
            let done = done;
            // UIBackgroundFetchResult: new data, or none.
            done.0.call((if open { 0 } else { 1 },));
        });
    });
    if let Err(e) = fetched {
        warn("app", format!("wake-up signal: {e}"));
    }
}

/// A notice of our own is there, or the person looks at the app: the one with the fixed words goes.
pub(crate) fn take_plain_notice_away() {
    let name = NSArray::from_retained_slice(&[NSString::from_str(NOTICE)]);
    UNUserNotificationCenter::currentNotificationCenter().removeDeliveredNotificationsWithIdentifiers(&name);
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GhalbolWakeListener"]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    // SAFETY: the signatures are those of the protocol.
    unsafe impl PKPushRegistryDelegate for Listener {
        #[unsafe(method(pushRegistry:didUpdatePushCredentials:forType:))]
        fn address(&self, _: &PKPushRegistry, credentials: &PKPushCredentials, _: &PKPushType) {
            // SAFETY: a whole object.
            let token = unsafe { credentials.token() };
            known("call", &token);
        }

        /// The call has to be on Apple's page before this returns.
        #[unsafe(method(pushRegistry:didReceiveIncomingPushWithPayload:forType:withCompletionHandler:))]
        fn call(&self, _: &PKPushRegistry, _: &PKPushPayload, _: &PKPushType, done: &DynBlock<dyn Fn()>) {
            crate::ios_calls::signal();
            done.call(());
        }
    }
);
