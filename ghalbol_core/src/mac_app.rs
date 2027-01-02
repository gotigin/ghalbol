//! The window and the links of the app on a Mac, and how long it stays awake.

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSPasteboard, NSPasteboardContentsOptions, NSPasteboardTypeString, NSWorkspace,
};
use objc2_foundation::{
    NSActivityOptions, NSAppleEventDescriptor, NSAppleEventManager, NSObjectProtocol, NSProcessInfo, NSString, NSURL,
};

/// `kInternetEventClass` and `kAEGetURL`.
const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
/// `keyDirectObject`
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

/// Bring the window to the front, also out of the Dock. From any thread.
pub(crate) fn raise() {
    // Tests have no window and no main loop.
    if cfg!(test) {
        return;
    }
    DispatchQueue::main().exec_async(|| {
        let Some(main) = MainThreadMarker::new() else { return };
        let app = NSApplication::sharedApplication(main);
        // By name: its successor is there from macOS 14 on only.
        // SAFETY: the method takes one yes or no and gives nothing.
        let () = unsafe { msg_send![&app, activateIgnoringOtherApps: true] };
        for window in app.windows() {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            if window.canBecomeKeyWindow() {
                window.makeKeyAndOrderFront(None);
            }
        }
    });
}

/// Copy a text for this Mac alone: not for the person's other devices, and marked so that programs
/// which keep a history of copies leave it out (nspasteboard.org).
pub(crate) fn copy_secret(text: &str) -> Result<(), String> {
    let board = NSPasteboard::generalPasteboard();
    board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    // SAFETY: a constant of the system.
    let kind = unsafe { NSPasteboardTypeString };
    if !board.setString_forType(&NSString::from_str(text), kind) {
        return Err("not copied".into());
    }
    let mark = NSString::from_str("org.nspasteboard.ConcealedType");
    board.setString_forType(&NSString::new(), &mark);
    Ok(())
}

/// Open a web page, a mail or a file with the program that this Mac uses for it. From any thread.
pub(crate) fn open(address: &str) -> Result<(), String> {
    let text = NSString::from_str(address);
    let url = if address.starts_with('/') {
        NSURL::fileURLWithPath(&text)
    } else {
        NSURL::URLWithString(&text).ok_or("url not understood")?
    };
    if NSWorkspace::sharedWorkspace().openURL(&url) {
        Ok(())
    } else {
        Err("no program opens this url or file".into())
    }
}

type Activity = Retained<ProtocolObject<dyn NSObjectProtocol>>;

fn begin(options: NSActivityOptions, reason: &str) -> Activity {
    NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &NSString::from_str(reason))
}

/// macOS slows down an app whose window nobody sees ("App Nap"), and messages and calls would come
/// late. The Mac itself may sleep as before.
pub(crate) fn run_while_hidden() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // Until the app ends.
        std::mem::forget(begin(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, "Messages and calls"));
    });
}

/// From the thread of the window only.
pub(crate) fn keep_screen_on(on: bool) {
    thread_local! {
        static KEPT_ON: std::cell::RefCell<Option<Activity>> = const { std::cell::RefCell::new(None) };
    }
    let new = on.then(|| {
        begin(NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled, "Video call")
    });
    if let Some(old) = KEPT_ON.replace(new) {
        // SAFETY: it came from the method that begins one.
        unsafe { NSProcessInfo::processInfo().endActivity(&old) };
    }
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GhalbolLinkListener"]
    struct LinkListener;

    impl LinkListener {
        #[unsafe(method(openLink:withReply:))]
        fn open_link(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // SAFETY: the event is a whole one, and the method gives an object or none.
            let link: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            if let Some(link) = link.and_then(|link| link.stringValue()) {
                crate::one_copy::link_opened(link.to_string());
            }
        }
    }

    unsafe impl NSObjectProtocol for LinkListener {}
);

/// `ghalbol://` links, which `Info.plist` names as ours. Before the main loop begins: the link that
/// started the app comes right after.
pub(crate) fn hear_links() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: `init` of NSObject takes nothing and returns the object.
        let listener: Retained<LinkListener> = unsafe { msg_send![LinkListener::alloc(), init] };
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: the method has the two arguments that the manager passes.
        unsafe {
            let () = msg_send![
                &manager,
                setEventHandler: &*listener,
                andSelector: sel!(openLink:withReply:),
                forEventClass: GET_URL,
                andEventID: GET_URL,
            ];
        }
        // The manager does not keep it.
        std::mem::forget(listener);
    });
}
