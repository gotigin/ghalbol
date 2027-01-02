//! Notices on a Mac (`UNUserNotificationCenter`).
//!
//! Only for an app in a bundle: the system refuses a bare program by ending it.

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObjectProtocol, NSSet, NSString, ns_string};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationCategory,
    UNNotificationCategoryOptions, UNNotificationDismissActionIdentifier,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNTextInputNotificationAction, UNTextInputNotificationResponse,
    UNNotificationActionOptions, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

#[cfg(target_os = "macos")]
use objc2_user_notifications::UNNotificationSound;

#[cfg(target_os = "macos")]
use crate::desktop_sounds::{self, MessageSound};
use crate::desktop_notice::{Kind, Notice, Shown, Slots, Sound, clicked};

const NAME: &str = "ghalbol-";
const PLAIN: &str = "plain";
const WITH_REPLY: &str = "reply";

fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

/// macOS asks the person once and remembers the answer.
pub(crate) fn ask() {
    let Some(center) = center() else { return };
    let answered = RcBlock::new(|allowed: Bool, error: *mut NSError| {
        // SAFETY: Apple gives a whole error or none, for the length of this call.
        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
        crate::flow_log::info(
            "notice",
            format!("allowed: {} {}", allowed.as_bool(), why.unwrap_or_default()),
        );
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &answered,
    );
}

pub(crate) struct Desktop {
    slots: Slots,
    last_id: u32,
}

impl Desktop {
    pub fn new(slots: Slots) -> Self {
        #[cfg(target_os = "ios")]
        crate::ios_sounds::at_start();
        if let Some(center) = center() {
            let listener = Listener::alloc().set_ivars(slots.clone());
            // SAFETY: `init` of NSObject takes nothing and returns the object.
            let listener: Retained<Listener> = unsafe { msg_send![super(listener), init] };
            center.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
            // The center does not keep it.
            std::mem::forget(listener);
            // Of the last run: their clicks would open nothing.
            center.removeAllDeliveredNotifications();
        }
        Self { slots, last_id: 0 }
    }

    pub fn show(&mut self, slot: &str, notice: &Notice, count: u32, sound: Sound) -> Result<(), String> {
        let center = center().ok_or("not in an app bundle")?;
        let old = self.slots.lock().get(slot).map(|s| s.id);
        let id = old.unwrap_or_else(|| {
            self.last_id += 1;
            self.last_id
        });
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title(count)));
        content.setBody(&NSString::from_str(&notice.body()));
        #[cfg(target_os = "ios")]
        let sound = if crate::ios_wake::rang_lately() { Sound::Silent } else { sound };
        // The app itself rings for a call.
        if sound == Sound::Heard && matches!(notice.kind, Kind::Message | Kind::MissedCall) {
            #[cfg(target_os = "ios")]
            content.setSound(crate::ios_sounds::of_notice().as_deref());
            #[cfg(target_os = "macos")]
            content.setSound(message_sound().as_deref());
        }
        set_categories(&center, notice.reply.as_deref());
        let category = if notice.reply.is_some() { WITH_REPLY } else { PLAIN };
        content.setCategoryIdentifier(&NSString::from_str(category));
        // The same name replaces the older notice.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&format!("{NAME}{id}")),
            &content,
            None,
        );
        self.slots.lock().insert(slot.to_string(), Shown { id, count, notice: notice.clone() });
        let done = RcBlock::new(|error: *mut NSError| {
            // SAFETY: the system gives no error or a whole one, for the length of this call.
            if let Some(error) = unsafe { error.as_ref() } {
                crate::flow_log::warn("notice", format!("not shown: {}", error.localizedDescription()));
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
        #[cfg(target_os = "ios")]
        crate::ios_wake::take_plain_notice_away();
        Ok(())
    }

    /// The listener hears of one that is closed.
    pub fn is_up(&self, _id: u32) -> bool {
        true
    }

    pub fn close(&self, id: u32) {
        if let Some(center) = center() {
            let name = NSArray::from_retained_slice(&[NSString::from_str(&format!("{NAME}{id}"))]);
            center.removeDeliveredNotificationsWithIdentifiers(&name);
            center.removePendingNotificationRequestsWithIdentifiers(&name);
        }
    }
}

/// As chosen, `None` for silence.
#[cfg(target_os = "macos")]
fn message_sound() -> Option<Retained<UNNotificationSound>> {
    let named = match desktop_sounds::message_sound() {
        MessageSound::Silent => return None,
        MessageSound::Desktop => None,
        MessageSound::Chosen => desktop_sounds::mac_message_sound(),
    };
    Some(match named {
        Some(name) => UNNotificationSound::soundNamed(&NSString::from_str(&name)),
        None => UNNotificationSound::defaultSound(),
    })
}

/// The two kinds of notices. `reply` names the field, in the language of the app.
fn set_categories(center: &UNUserNotificationCenter, reply: Option<&str>) {
    let Some(reply) = reply else {
        // The one with a field stays as it was set.
        return;
    };
    let reply = NSString::from_str(reply);
    let field = UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder(
        ns_string!("reply"),
        &reply,
        UNNotificationActionOptions::empty(),
        &reply,
        &reply,
    );
    let none = NSArray::new();
    let category = |name: &str, actions: &NSArray<_>| {
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(name),
            actions,
            &none,
            UNNotificationCategoryOptions::CustomDismissAction,
        )
    };
    let with_reply = category(WITH_REPLY, &NSArray::from_retained_slice(&[field.into_super()]));
    let plain = category(PLAIN, &NSArray::new());
    center.setNotificationCategories(&NSSet::from_retained_slice(&[with_reply, plain]));
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GhalbolNoticeListener"]
    #[ivars = Slots]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl UNUserNotificationCenterDelegate for Listener {
        /// The app itself decides whether there is a notice, also while it is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            notice: &UNNotification,
            answer: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            // One of the push service: the app runs, and shows its own.
            if !notice.request().identifier().to_string().starts_with(NAME) {
                return answer.call((UNNotificationPresentationOptions::empty(),));
            }
            answer.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            self.answered(response);
            done.call(());
        }
    }
);

impl Listener {
    fn answered(&self, response: &UNNotificationResponse) {
        let slots = self.ivars();
        let name = response.notification().request().identifier().to_string();
        let Some(id) = name.strip_prefix(NAME).and_then(|id| id.parse::<u32>().ok()) else { return };
        let action = response.actionIdentifier();
        // SAFETY: a constant of the system.
        let dismissed = unsafe { UNNotificationDismissActionIdentifier };
        if let Some(typed) = response.downcast_ref::<UNTextInputNotificationResponse>() {
            slots.replied(id, &typed.userText().to_string());
        } else if &*action != dismissed
            && let Some(click) = slots.click(id)
        {
            clicked(click, String::new());
        }
        // Any answer takes it off the screen.
        slots.lock().retain(|_, shown| shown.id != id);
    }
}
