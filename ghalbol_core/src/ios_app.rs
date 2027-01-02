//! What GhalBol asks of iOS: opening addresses and files, the share sheet, permissions, links.
//!
//! UIKit is for the main thread only. The functions here may be called from any thread and hand
//! their work to it.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSNotification, NSNotificationCenter, NSNumber, NSObjectProtocol, NSString, NSURL,
    NSURLIsExcludedFromBackupKey, ns_string,
};
use objc2_ui_kit::{
    UIActivityViewController, UIApplication, UIApplicationOpenSettingsURLString, UIColor, UIDevice,
    UIDocumentInteractionController, UIDocumentInteractionControllerDelegate, UIPasteboard,
    UIPasteboardOptionExpirationDate, UIPasteboardOptionLocalOnly, UISceneDidActivateNotification,
    UISceneWillDeactivateNotification, UIScreen, UIUserInterfaceStyle, UIView, UIViewController, UIWindowScene,
};
use objc2_user_notifications::{UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter};

pub(crate) fn on_main(work: impl FnOnce(MainThreadMarker) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        if let Some(main) = MainThreadMarker::new() {
            work(main);
        }
    });
}

/// The page in front, over which another one can open.
fn front(main: MainThreadMarker) -> Option<Retained<UIViewController>> {
    let scenes = UIApplication::sharedApplication(main).connectedScenes();
    let mut page = scenes
        .iter()
        .filter_map(|scene| scene.downcast::<UIWindowScene>().ok())
        .flat_map(|scene| scene.windows().to_vec())
        .filter(|window| !window.isHidden())
        .max_by_key(|window| window.isKeyWindow())?
        .rootViewController()?;
    while let Some(over) = page.presentedViewController() {
        page = over;
    }
    Some(page)
}

/// "Appearance" in the settings of iOS. `None` on any but the main thread.
pub(crate) fn dark() -> Option<bool> {
    let main = MainThreadMarker::new()?;
    // By name: UIKit gives the main screen no successor for an app with one window.
    // SAFETY: the class method takes nothing and gives the one main screen.
    let screen: Retained<UIScreen> = unsafe { msg_send![<UIScreen as objc2::ClassType>::class(), mainScreen] };
    let _ = main;
    // SAFETY: a whole object, on the main thread.
    let look: UIUserInterfaceStyle = unsafe {
        let traits: Retained<AnyObject> = msg_send![&screen, traitCollection];
        msg_send![&traits, userInterfaceStyle]
    };
    Some(look == UIUserInterfaceStyle::Dark)
}

/// A web page, a mail, or the page of settings.
pub(crate) fn open_address(address: &str) -> Result<(), String> {
    let address = address.to_string();
    on_main(move |main| {
        let Some(url) = NSURL::URLWithString(&NSString::from_str(&address)) else { return };
        let opened = RcBlock::new(|done: Bool| {
            if !done.as_bool() {
                crate::flow_log::warn("app", "iOS opened no app for an address");
            }
        });
        // SAFETY: no options, and the block takes one yes or no.
        unsafe {
            UIApplication::sharedApplication(main).openURL_options_completionHandler(
                &url,
                &NSDictionary::new(),
                Some(&opened),
            );
        }
    });
    Ok(())
}

pub(crate) fn open_settings() {
    // SAFETY: a constant of UIKit.
    let _ = open_address(&unsafe { UIApplicationOpenSettingsURLString }.to_string());
}

pub(crate) fn keep_screen_on(on: bool) {
    on_main(move |main| UIApplication::sharedApplication(main).setIdleTimerDisabled(on));
}

/// How the page is turned, as `UIInterfaceOrientation` counts: 1 upright, 3 and 4 on a side.
pub(crate) fn screen_turn(tell: impl FnOnce(isize) + Send + 'static) {
    on_main(move |main| {
        let scenes = UIApplication::sharedApplication(main).connectedScenes();
        let scene = scenes.iter().find_map(|scene| scene.downcast::<UIWindowScene>().ok());
        // The newer way (`effectiveGeometry`) needs iOS 16 and says the same.
        #[allow(deprecated)]
        tell(scene.map_or(1, |scene| scene.interfaceOrientation().0));
    });
}

/// The screen goes dark while something is close to it, such as the ear.
pub(crate) fn dark_at_the_ear(on: bool) {
    on_main(move |main| UIDevice::currentDevice(main).setProximityMonitoringEnabled(on));
}

/// The share sheet, with words, files or both.
pub(crate) fn share(words: Option<String>, files: Vec<PathBuf>) {
    on_main(move |main| {
        let mut items: Vec<Retained<AnyObject>> = files.iter().map(|file| url_of(file).into()).collect();
        if let Some(words) = &words {
            items.push(NSString::from_str(words).into());
        }
        share_items(main, &items);
    });
}

fn url_of(file: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()))
}

fn share_items(main: MainThreadMarker, items: &[Retained<AnyObject>]) {
    let Some(page) = front(main) else {
        crate::flow_log::warn("app", "no page to share from");
        return;
    };
    // SAFETY: strings and file addresses are what the sheet takes.
    let sheet = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(
            UIActivityViewController::alloc(main),
            &NSArray::from_retained_slice(items),
            None,
        )
    };
    // An iPad shows it as a bubble and has to know where: the lower middle, without an arrow's target.
    if let (Some(bubble), Some(view)) = (sheet.popoverPresentationController(), page.view()) {
        let size = view.bounds().size;
        bubble.setSourceView(Some(&view));
        bubble.setSourceRect(CGRect::new(
            CGPoint::new(size.width / 2.0, size.height * 0.75),
            CGSize::new(1.0, 1.0),
        ));
    }
    page.presentViewController_animated_completion(&sheet, true, None);
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GhalbolPreview"]
    struct Preview;

    unsafe impl NSObjectProtocol for Preview {}

    unsafe impl UIDocumentInteractionControllerDelegate for Preview {
        #[unsafe(method_id(documentInteractionControllerViewControllerForPreview:))]
        fn page_below(&self, _: &UIDocumentInteractionController) -> Retained<UIViewController> {
            front(self.mtm()).unwrap_or_else(|| UIViewController::new(self.mtm()))
        }
    }
);

/// Show a file: iOS itself shows photos, PDF and office files. For the others the share sheet offers
/// the apps that can.
pub(crate) fn open_file(file: PathBuf) {
    on_main(move |main| {
        let viewer = UIDocumentInteractionController::interactionControllerWithURL(&url_of(&file), main);
        // SAFETY: `init` of NSObject takes nothing and returns the object.
        let preview: Retained<Preview> = unsafe { msg_send![Preview::alloc(main), init] };
        viewer.setDelegate(Some(ProtocolObject::from_ref(&*preview)));
        if viewer.presentPreviewAnimated(true) {
            // It is kept by nobody while it is open. The next one takes its place.
            thread_local! {
                static OPEN: std::cell::RefCell<Option<(Retained<UIDocumentInteractionController>, Retained<Preview>)>> =
                    const { std::cell::RefCell::new(None) };
            }
            OPEN.set(Some((viewer, preview)));
        } else {
            share_items(main, &[url_of(&file).into()]);
        }
    });
}

// --- What stays on this iPhone -------------------------------------------------------------------

/// How long a copied private key can be pasted.
const COPY_LASTS_SECS: f64 = 120.0;

/// Copy a text for this iPhone alone, not for the person's other devices, and only for a while.
pub(crate) fn copy_secret(text: &str) -> Result<(), String> {
    let item: Retained<NSDictionary<NSString, AnyObject>> =
        NSDictionary::from_retained_objects(&[ns_string!("public.utf8-plain-text")], &[NSString::from_str(text).into()]);
    let until = NSDate::dateWithTimeIntervalSinceNow(COPY_LASTS_SECS);
    // SAFETY: constants of UIKit, with a value of the kind that each of them takes.
    unsafe {
        let options: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_retained_objects(
            &[UIPasteboardOptionLocalOnly, UIPasteboardOptionExpirationDate],
            &[NSNumber::new_bool(true).into(), until.into()],
        );
        UIPasteboard::generalPasteboard().setItems_options(&NSArray::from_retained_slice(&[item]), &options);
    }
    Ok(())
}

/// The private key is on the screen.
static SECRET: AtomicBool = AtomicBool::new(false);

/// iOS keeps a picture of the app for its list of open apps. While a secret is shown, an empty
/// page lies over it from the moment the app is left.
pub(crate) fn secret_shown(shown: bool) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    SECRET.store(shown, Ordering::Release);
    ONCE.call_once(|| {
        // SAFETY: constants of UIKit.
        let (left, back) = unsafe { (UISceneWillDeactivateNotification, UISceneDidActivateNotification) };
        for (name, leaving) in [(left, true), (back, false)] {
            // iOS runs it at once and on the main thread.
            let work = RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
                if let Some(main) = MainThreadMarker::new() {
                    cover(main, leaving && SECRET.load(Ordering::Acquire));
                }
            });
            // SAFETY: the block captures one yes or no. It is never taken off again.
            let watcher = unsafe {
                NSNotificationCenter::defaultCenter()
                    .addObserverForName_object_queue_usingBlock(Some(name), None, None, &work)
            };
            std::mem::forget(watcher);
        }
    });
}

fn cover(main: MainThreadMarker, on: bool) {
    thread_local! {
        static COVER: std::cell::RefCell<Vec<Retained<UIView>>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    for old in COVER.take() {
        old.removeFromSuperview();
    }
    if !on {
        return;
    }
    let scenes = UIApplication::sharedApplication(main).connectedScenes();
    let windows = scenes.iter().filter_map(|scene| scene.downcast::<UIWindowScene>().ok());
    let covers = windows.flat_map(|scene| scene.windows().to_vec()).map(|window| {
        let page = UIView::initWithFrame(UIView::alloc(main), window.bounds());
        page.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
        window.addSubview(&page);
        page
    });
    COVER.set(covers.collect());
}

/// The privacy policy promises that copies of the account exist only where the person makes them:
/// neither iCloud nor a computer gets the app's folder. Files that come into it later count too.
pub(crate) fn keep_out_of_backups(app_namespace: &str) {
    let config = crate::app_paths::storage_config_for_namespace(app_namespace);
    let kept_out = crate::storage::base_data_dir(&config).map_err(|e| e.to_string()).and_then(|dir| {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // SAFETY: a constant of the system, which takes a yes or no.
        unsafe { url_of(&dir).setResourceValue_forKey_error(Some(&NSNumber::new_bool(true)), NSURLIsExcludedFromBackupKey) }
            .map_err(|e| e.localizedDescription().to_string())
    });
    if let Err(e) = kept_out {
        crate::flow_log::warn("Storage", format!("folder not kept out of backups: {e}"));
    }
}

// --- Permissions ---------------------------------------------------------------------------------

/// The person has answered a question about the microphone or the camera.
static ANSWERED: AtomicBool = AtomicBool::new(false);
/// 0: not known yet, 1: allowed or not asked yet, 2: refused.
static NOTICES: AtomicU8 = AtomicU8::new(0);

fn media(microphone: bool) -> Option<&'static AVMediaType> {
    // SAFETY: constants of AVFoundation.
    unsafe { if microphone { AVMediaTypeAudio } else { AVMediaTypeVideo } }
}

fn media_status(microphone: bool) -> AVAuthorizationStatus {
    match media(microphone) {
        // SAFETY: the constant is one of the two that this takes.
        Some(kind) => unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) },
        None => AVAuthorizationStatus::Denied,
    }
}

/// Refused, or forbidden by whoever looks after this phone.
pub(crate) fn media_refused(microphone: bool) -> bool {
    matches!(media_status(microphone), AVAuthorizationStatus::Denied | AVAuthorizationStatus::Restricted)
}

/// Ask for what has not been asked yet, one after the other. False when there is nothing to ask.
pub(crate) fn ask_media(microphone: bool, camera: bool) -> bool {
    let open = |wanted: bool, mic: bool| wanted && media_status(mic) == AVAuthorizationStatus::NotDetermined;
    let next = if open(microphone, true) {
        true
    } else if open(camera, false) {
        false
    } else {
        return false;
    };
    let Some(kind) = media(next) else { return false };
    let answered = RcBlock::new(move |_: Bool| {
        if !(next && ask_media(false, camera)) {
            ANSWERED.store(true, Ordering::Release);
        }
    });
    // SAFETY: as in `media_status`; the block takes one yes or no, on any thread.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &answered) };
    true
}

/// True once after each answer to [`ask_media`].
pub(crate) fn take_media_answer() -> bool {
    ANSWERED.swap(false, Ordering::AcqRel)
}

/// As iOS said last; it is asked again for the next time.
pub(crate) fn notices_refused() -> bool {
    let answer = RcBlock::new(|settings: std::ptr::NonNull<UNNotificationSettings>| {
        // SAFETY: iOS gives a whole object for the length of this call.
        let refused = unsafe { settings.as_ref() }.authorizationStatus() == UNAuthorizationStatus::Denied;
        NOTICES.store(1 + u8::from(refused), Ordering::Release);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&answer);
    NOTICES.load(Ordering::Acquire) == 2
}

// --- Links ---------------------------------------------------------------------------------------

static LINK: Mutex<Option<String>> = Mutex::new(None);

/// Makepad tells of opened links by this name (`patches/makepad/ios_scene_and_links.rs.patch`).
const LINK_OPENED: &str = "MakepadOpenURL";

/// `ghalbol://` links and those of the website. Before the window opens: the link that started the
/// app comes with it.
pub(crate) fn hear_links() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let opened = RcBlock::new(|note: std::ptr::NonNull<NSNotification>| {
            // SAFETY: iOS gives a whole object for the length of this call.
            let link = unsafe { note.as_ref() }.object().and_then(|link| link.downcast::<NSString>().ok());
            if let Some(link) = link {
                #[cfg(debug_assertions)]
                eprintln!("a link was opened");
                *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(link.to_string());
            }
        });
        // SAFETY: the block captures nothing and may run on any thread. It is never taken off again.
        let watcher = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(&NSString::from_str(LINK_OPENED)),
                None,
                None,
                &opened,
            )
        };
        std::mem::forget(watcher);
    });
}

/// The link that was opened last, once.
pub(crate) fn take_link() -> Option<String> {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).take()
}
