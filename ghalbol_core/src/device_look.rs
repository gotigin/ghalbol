//! Whether the device shows its apps in dark or in light colours, and on Android its languages.
//!
//! Asked when the app starts and kept up to date afterwards: the desktops tell us of a change, on
//! Android the app asks again while it is in front. A device that does not say is light.

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::time::Duration;

static DARK: AtomicBool = AtomicBool::new(false);

/// How long the start waits for the desktop's answer. A later one still counts, as a change.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const WAIT_AT_START: Duration = Duration::from_millis(300);

/// `GHALBOL_LOOK=dark` or `light` decides instead of the device, to try a look on any desktop.
fn chosen() -> Option<bool> {
    match std::env::var("GHALBOL_LOOK").ok()?.trim() {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

/// Cheap: may be asked several times a second.
pub fn dark_look() -> bool {
    static START: Once = Once::new();
    START.call_once(|| {
        if let Some(dark) = chosen() {
            DARK.store(dark, Ordering::Release);
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let (answered, answer) = std::sync::mpsc::channel();
            let watcher = std::thread::Builder::new().name("device look".into()).spawn(move || {
                desktop::watch(|dark| {
                    DARK.store(dark, Ordering::Release);
                    let _ = answered.send(());
                });
            });
            if watcher.is_ok() {
                let _ = answer.recv_timeout(WAIT_AT_START);
            }
        }
    });
    #[cfg(target_os = "ios")]
    if chosen().is_none() {
        if let Some(dark) = crate::ios_app::dark() {
            DARK.store(dark, Ordering::Release);
        }
    }
    #[cfg(target_os = "android")]
    if chosen().is_none() {
        if let Some(dark) = android::dark() {
            DARK.store(dark, Ordering::Release);
        }
    }
    DARK.load(Ordering::Acquire)
}

/// The languages of the device, the preferred one first: `hi-IN,en-IN`, or `hi_IN.UTF-8` on a desktop.
pub(crate) fn languages() -> String {
    // Android sets no `LANG`.
    #[cfg(target_os = "android")]
    if let Some(tags) = android::languages() {
        return tags;
    }
    #[cfg(target_vendor = "apple")]
    {
        // An app started from the Finder has no `LANG` either.
        let tags = objc2_foundation::NSLocale::preferredLanguages();
        return tags.iter().map(|tag| tag.to_string()).collect::<Vec<_>>().join(",");
    }
    #[cfg(not(target_vendor = "apple"))]
    std::env::var("LANG").unwrap_or_default()
}

/// The desktop portal's settings, which GNOME, KDE and others fill in.
#[cfg(target_os = "linux")]
mod desktop {
    use zbus::blocking::{Connection, MessageIterator};
    use zbus::zvariant::{OwnedValue, Value};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const SPACE: &str = "org.freedesktop.appearance";
    const KEY: &str = "color-scheme";

    /// 1 asks for dark, 2 for light, 0 has no wish. Older portals wrap the value once more.
    pub(super) fn is_dark(value: &Value<'_>) -> bool {
        match value {
            Value::Value(inner) => is_dark(inner),
            Value::U32(wish) => *wish == 1,
            _ => false,
        }
    }

    pub(super) fn watch(tell: impl Fn(bool)) {
        let _ = follow(&tell);
        // Without a portal nobody will answer: the start need not wait for it.
        tell(super::DARK.load(std::sync::atomic::Ordering::Acquire));
    }

    fn follow(tell: &impl Fn(bool)) -> zbus::Result<()> {
        let connection = Connection::session()?;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(SETTINGS)?
            .member("SettingChanged")?
            .path(PATH)?
            .add_arg(SPACE)?
            .build();
        // Listening first: a change between the question and the listening would be missed.
        let changes = MessageIterator::for_match_rule(rule, &connection, None)?;
        let now = connection.call_method(Some(PORTAL), PATH, Some(SETTINGS), "Read", &(SPACE, KEY))?;
        let now: OwnedValue = now.body().deserialize()?;
        tell(is_dark(&now));
        for change in changes {
            let change = change?;
            let body = change.body();
            if let Ok((_, key, value)) = body.deserialize::<(String, String, OwnedValue)>() {
                if key == KEY {
                    tell(is_dark(&value));
                }
            }
        }
        Ok(())
    }
}

/// "Appearance" in the settings of macOS.
#[cfg(target_os = "macos")]
mod desktop {
    use std::ptr::NonNull;
    use std::sync::atomic::Ordering;

    use block2::RcBlock;
    use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSUserDefaults, ns_string};

    /// The setting has a value in dark mode only.
    fn is_dark() -> bool {
        NSUserDefaults::standardUserDefaults()
            .stringForKey(ns_string!("AppleInterfaceStyle"))
            .is_some_and(|style| style.to_string() == "Dark")
    }

    pub(super) fn watch(tell: impl Fn(bool)) {
        tell(is_dark());
        let changed = RcBlock::new(|_: NonNull<NSNotification>| super::DARK.store(is_dark(), Ordering::Release));
        // SAFETY: the block captures nothing and may run on any thread. It is never taken off again.
        let watcher = unsafe {
            NSDistributedNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                None,
                None,
                &changed,
            )
        };
        std::mem::forget(watcher);
    }
}

/// "Choose your app mode" in the settings of Windows, kept in the registry.
#[cfg(target_os = "windows")]
mod desktop {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type Key = *mut c_void;

    const CURRENT_USER: Key = 0x8000_0001_u32 as i32 as isize as Key;
    const MAY_READ_AND_NOTIFY: u32 = 0x0001 | 0x0010;
    const ONLY_NUMBERS: u32 = 0x0000_0010;
    const VALUE_CHANGED: u32 = 0x0000_0004;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(key: Key, path: *const u16, options: u32, access: u32, opened: *mut Key) -> i32;
        fn RegGetValueW(
            key: Key,
            path: *const u16,
            name: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn RegNotifyChangeKeyValue(key: Key, subtree: i32, filter: u32, event: *mut c_void, later: i32) -> i32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(super) fn watch(tell: impl Fn(bool)) {
        let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut key: Key = null_mut();
        // The key stays open for as long as the app runs.
        if unsafe { RegOpenKeyExW(CURRENT_USER, path.as_ptr(), 0, MAY_READ_AND_NOTIFY, &mut key) } != 0 {
            return;
        }
        loop {
            let mut light = 1_u32;
            let mut size = 4_u32;
            let read = unsafe {
                RegGetValueW(
                    key,
                    null_mut(),
                    name.as_ptr(),
                    ONLY_NUMBERS,
                    null_mut(),
                    (&raw mut light).cast(),
                    &mut size,
                )
            };
            tell(read == 0 && light == 0);
            // Returns when a value of the key changed.
            if unsafe { RegNotifyChangeKeyValue(key, 0, VALUE_CHANGED, null_mut(), 0) } != 0 {
                return;
            }
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JString};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    /// `Configuration.UI_MODE_NIGHT_MASK` and `UI_MODE_NIGHT_YES`.
    const NIGHT_MASK: i32 = 0x30;
    const NIGHT_YES: i32 = 0x20;

    pub(super) fn dark() -> Option<bool> {
        read(|env, configuration| env.get_field(configuration, jni_str!("uiMode"), jni_sig!("I"))?.i())
            .map(|mode| mode & NIGHT_MASK == NIGHT_YES)
    }

    pub(super) fn languages() -> Option<String> {
        read(|env, configuration| {
            let list = env
                .call_method(configuration, jni_str!("getLocales"), jni_sig!("()Landroid/os/LocaleList;"), &[])?
                .l()?;
            let tags =
                env.call_method(&list, jni_str!("toLanguageTags"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            JString::cast_local(env, tags)?.try_to_string(env)
        })
    }

    /// What the activity on the screen has as its `Configuration` now.
    fn read<T>(
        get: impl for<'local> FnOnce(&mut Env<'local>, &JObject<'local>) -> jni::errors::Result<T>,
    ) -> Option<T> {
        if !crate::call_media::android_p2p_context_ready() {
            return None;
        }
        let app = crate::android_app::current();
        let vm = unsafe { JavaVM::from_raw(app.vm().cast()) };
        let answer = vm.attach_current_thread(|env| {
            let activity = unsafe { JObject::from_raw(env, app.context() as jni::sys::jobject) };
            let local = env.new_local_ref(&activity)?;
            // Makepad's global reference: dropping it would delete it.
            std::mem::forget(activity);
            let read = (|| {
                let resources = env
                    .call_method(
                        &local,
                        jni_str!("getResources"),
                        jni_sig!("()Landroid/content/res/Resources;"),
                        &[],
                    )?
                    .l()?;
                let configuration = env
                    .call_method(
                        &resources,
                        jni_str!("getConfiguration"),
                        jni_sig!("()Landroid/content/res/Configuration;"),
                        &[],
                    )?
                    .l()?;
                get(env, &configuration)
            })();
            if read.is_err() && env.exception_check() {
                env.exception_clear();
            }
            read
        });
        answer.ok()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::desktop::is_dark;
    use zbus::zvariant::Value;

    #[test]
    fn only_a_wish_for_dark_is_dark() {
        assert!(is_dark(&Value::U32(1)));
        assert!(is_dark(&Value::Value(Box::new(Value::U32(1)))));
        for other in [Value::U32(0), Value::U32(2), Value::from("dark")] {
            assert!(!is_dark(&other));
        }
    }
}
