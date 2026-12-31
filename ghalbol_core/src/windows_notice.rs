//! Notices on Windows (toasts).
//!
//! A click or an answer comes back through a COM object of the app. Its id is in the registry, or
//! in the manifest of the Store package (`scripts/msix/pack_msix.sh`), and Windows starts the app
//! for it when it is not running.

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{
    NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotificationMode,
    ToastNotifier,
};
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, CLASS_E_NOAGGREGATION};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject,
    IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl,
    NOTIFICATION_USER_INPUT_DATA,
};
use windows::Win32::UI::Shell::{
    QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, SHQueryUserNotificationState,
};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement, w};

use crate::desktop_notice::{Kind, Notice, Shown, Slots, Sound, app_label, clicked};
use crate::desktop_sounds::{MessageSound, message_sound};

/// The release app's COM object. The same number stands in `scripts/msix/pack_msix.sh`.
const RELEASE: GUID = GUID::from_u128(0x7b0c54de_3f0e_4c1a_9c55_6a4f0e2d91b7);
/// Of a development build, which can be installed beside it.
const DEVELOPMENT: GUID = GUID::from_u128(0x7b0c54de_3f0e_4c1a_9c55_6a4f0e2d91b8);

const GROUP: &str = "ghalbol";
const REPLY_FIELD: &str = "text";
const REPLY: &str = "reply";

pub(crate) struct Desktop {
    slots: Slots,
    /// How Windows knows the app. A Store package has its name from the package.
    app_id: Option<HSTRING>,
    last_id: u32,
}

impl Desktop {
    pub fn new(slots: Slots) -> Self {
        let app_id = (!is_packaged()).then(|| HSTRING::from(crate::host::default_app_namespace()));
        if let Err(e) = hear_clicks(&slots, app_id.as_ref()) {
            crate::flow_log::warn("notice", format!("clicks will not be heard: {e}"));
        }
        Self { slots, app_id, last_id: 0 }
    }

    pub fn show(&mut self, slot: &str, notice: &Notice, count: u32, sound: Sound) -> Result<()> {
        let old = self.slots.lock().get(slot).map(|s| s.id);
        let id = old.unwrap_or_else(|| {
            self.last_id += 1;
            self.last_id
        });
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(xml(id, notice, count, sound)))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        // The same tag replaces the older notice.
        toast.SetTag(&HSTRING::from(id.to_string()))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        // It changes among the notices, and does not come up once more.
        toast.SetSuppressPopup(sound == Sound::Silent)?;
        let shown = Shown { id, count, notice: notice.clone() };
        self.slots.lock().insert(slot.to_string(), shown);
        let notifier = self.notifier()?;
        notifier.Show(&toast)?;
        let loud = sound == Sound::Heard && matches!(notice.kind, Kind::Message | Kind::MissedCall);
        if loud && message_sound() == MessageSound::Chosen && may_sound(&notifier) {
            crate::desktop_sounds::play_message();
        }
        Ok(())
    }

    /// Windows does not say when the person has cleared one away, but keeps a list.
    pub fn is_up(&self, id: u32) -> bool {
        let tag = HSTRING::from(id.to_string());
        let list = ToastNotificationManager::History().and_then(|history| match &self.app_id {
            Some(app) => history.GetHistoryWithId(app),
            None => history.GetHistory(),
        });
        list.is_ok_and(|list| list.into_iter().any(|toast| toast.Tag().is_ok_and(|t| t == tag)))
    }

    pub fn close(&self, id: u32) {
        let tag = HSTRING::from(id.to_string());
        let group = HSTRING::from(GROUP);
        let _ = ToastNotificationManager::History().and_then(|history| match &self.app_id {
            Some(app) => history.RemoveGroupedTagWithId(&tag, &group, app),
            None => history.RemoveGroupedTag(&tag, &group),
        });
    }

    fn notifier(&self) -> Result<ToastNotifier> {
        match &self.app_id {
            Some(app) => ToastNotificationManager::CreateToastNotifierWithId(app),
            None => ToastNotificationManager::CreateToastNotifier(),
        }
    }
}

/// Not with notices turned off, nor during a presentation, a film or "do not disturb".
fn may_sound(notifier: &ToastNotifier) -> bool {
    // SAFETY: it takes nothing and gives a number.
    let state = unsafe { SHQueryUserNotificationState() };
    // Windows 11 tells it, older ones don't.
    let mode = ToastNotificationManager::GetDefault().and_then(|m| m.NotificationMode());
    notifier.Setting().is_ok_and(|s| s == NotificationSetting::Enabled)
        && state.map_or(true, |s| s == QUNS_ACCEPTS_NOTIFICATIONS || s == QUNS_APP)
        && mode.map_or(true, |m| m == ToastNotificationMode::Unrestricted)
}

/// The sound that Windows has for a message, to try it.
pub(crate) fn play_usual() {
    // SAFETY: the name is a literal, and SND_ASYNC keeps its own copy.
    unsafe {
        let _ = PlaySoundW(w!("Notification.IM"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
    }
}

pub(crate) fn is_packaged() -> bool {
    let mut length = 0;
    // SAFETY: with no buffer it only says how long the name is, or that there is no package.
    unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
}

fn xml(id: u32, notice: &Notice, count: u32, sound: Sound) -> String {
    let title = escape(&notice.title(count));
    let body = escape(&notice.body());
    let open = escape(&crate::i18n::tc("notify_open_app"));
    // A call stays until it is over; Windows wants a button on such a notice. The app itself rings.
    let (scenario, audio) = match notice.kind {
        Kind::Call => (" scenario=\"incomingCall\"", "<audio silent=\"true\"/>"),
        _ if sound == Sound::Silent => ("", "<audio silent=\"true\"/>"),
        Kind::Unlock => ("", "<audio silent=\"true\"/>"),
        // Windows plays only its own sounds. The app plays any other.
        Kind::Message | Kind::MissedCall if message_sound() != MessageSound::Desktop => {
            ("", "<audio silent=\"true\"/>")
        }
        Kind::Message | Kind::MissedCall => ("", "<audio src=\"ms-winsoundevent:Notification.IM\"/>"),
    };
    let actions = if notice.kind == Kind::Call {
        format!("<actions><action content=\"{open}\" arguments=\"{id}\"/></actions>")
    } else if let Some(reply) = &notice.reply {
        let reply = escape(reply);
        format!(
            "<actions><input id=\"{REPLY_FIELD}\" type=\"text\" placeHolderContent=\"{reply}\"/>\
             <action content=\"{reply}\" arguments=\"{id} {REPLY}\" activationType=\"background\" \
             hint-inputId=\"{REPLY_FIELD}\"/></actions>"
        )
    } else {
        String::new()
    };
    format!(
        "<toast launch=\"{id}\"{scenario}><visual><binding template=\"ToastGeneric\">\
         <text>{title}</text><text>{body}</text></binding></visual>{audio}{actions}</toast>"
    )
}

/// Text as XML. A character that XML does not know would lose the whole notice.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn hear_clicks(slots: &Slots, app_id: Option<&HSTRING>) -> Result<()> {
    let class = if crate::endpoint_guard::is_production() { RELEASE } else { DEVELOPMENT };
    if let Some(app) = app_id {
        register(&app.to_string(), &class)?;
    }
    // SAFETY: this thread lives as long as the app, and so do COM and the object on it.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let factory: IClassFactory = Factory { slots: slots.clone() }.into();
        CoRegisterClassObject(&class, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?;
    }
    Ok(())
}

/// Tells Windows the app's name, picture and COM object. For this person only, and written at
/// every start: the app can have moved. `scripts/windows/uninstall.ps1` and the MSI take it away.
fn register(app: &str, class: &GUID) -> Result<()> {
    let exe = std::env::current_exe()?;
    let class = format!("{{{class:?}}}");
    let app_key = format!("Software\\Classes\\AppUserModelId\\{app}");
    let server = format!("Software\\Classes\\CLSID\\{class}\\LocalServer32");
    set(&app_key, "DisplayName", &app_label())?;
    set(&app_key, "CustomActivator", &class)?;
    if let Some(icon) = icon_file(app) {
        set(&app_key, "IconUri", &icon)?;
    }
    set(&server, "", &format!("\"{}\"", exe.display()))
}

fn icon_file(app: &str) -> Option<String> {
    const ICON: &[u8] = include_bytes!("../../apps/ghalbol/resources/icon_128.png");
    let folder = crate::storage::namespace_data_dir(&crate::host::cfg(app)).ok()?;
    // Before there is an account there is no notice either.
    let file = folder.is_dir().then(|| folder.join("notice-icon.png"))?;
    if !std::fs::metadata(&file).is_ok_and(|m| m.len() == ICON.len() as u64) {
        std::fs::write(&file, ICON).ok()?;
    }
    Some(file.display().to_string())
}

fn set(key: &str, name: &str, value: &str) -> Result<()> {
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = size_of_val(value.as_slice()) as u32;
    // SAFETY: the value and its length belong together and outlive the call.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            bytes,
        )
        .ok()
    }
}

#[implement(IClassFactory)]
struct Factory {
    slots: Slots,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        wanted: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let clicks: INotificationActivationCallback = Clicks { slots: self.slots.clone() }.into();
        // SAFETY: COM passes both pointers for this call.
        unsafe { clicks.query(wanted, object).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[implement(INotificationActivationCallback)]
struct Clicks {
    slots: Slots,
}

impl INotificationActivationCallback_Impl for Clicks_Impl {
    fn Activate(
        &self,
        _app: &PCWSTR,
        arguments: &PCWSTR,
        data: *const NOTIFICATION_USER_INPUT_DATA,
        count: u32,
    ) -> Result<()> {
        // SAFETY: Windows passes a string, and `count` pairs of strings, for this call.
        let (arguments, typed) = unsafe {
            let data = if data.is_null() { &[] } else { std::slice::from_raw_parts(data, count as usize) };
            let typed = data.iter().find(|d| d.Key.to_string().is_ok_and(|key| key == REPLY_FIELD));
            (arguments.to_string().unwrap_or_default(), typed.and_then(|d| d.Value.to_string().ok()))
        };
        let (id, reply) = read_arguments(&arguments);
        if reply {
            if let Some(id) = id {
                self.slots.replied(id, &typed.unwrap_or_default());
            }
            return Ok(());
        }
        match id.and_then(|id| self.slots.click(id)) {
            Some(click) => clicked(click, String::new()),
            // From before the last start.
            None => crate::desktop_wake::raise_window(String::new()),
        }
        Ok(())
    }
}

/// The number of the notice, and whether it was answered instead of clicked.
fn read_arguments(arguments: &str) -> (Option<u32>, bool) {
    let mut words = arguments.split(' ');
    let id = words.next().and_then(|id| id.parse().ok());
    (id, words.next() == Some(REPLY))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_notice::Click;

    fn notice(kind: Kind, reply: Option<&str>) -> Notice {
        Notice {
            kind,
            title: "<Asha> & \"Co\"\u{1}".into(),
            body: "New message".into(),
            click: Click::Chat("02ab".into()),
            reply: reply.map(str::to_string),
        }
    }

    #[test]
    fn a_name_cannot_change_the_notice() {
        let xml = xml(7, &notice(Kind::Message, Some("Reply")), 3, Sound::Heard);
        assert!(xml.contains("<text>&lt;Asha&gt; &amp; &quot;Co&quot;  (3)</text>"));
        assert!(xml.contains("arguments=\"7 reply\""));
        // Windows keeps the notice: it must not say whose chat it is.
        assert!(!xml.contains("02ab"));
    }

    #[test]
    fn a_call_stays_up_and_leaves_the_ringing_to_the_app() {
        let xml = xml(1, &notice(Kind::Call, None), 1, Sound::Heard);
        assert!(xml.contains("scenario=\"incomingCall\"") && xml.contains("silent=\"true\""));
        assert!(xml.contains("<action "));
    }

    #[test]
    fn a_click_and_an_answer_are_told_apart() {
        assert_eq!(read_arguments("7"), (Some(7), false));
        assert_eq!(read_arguments("7 reply"), (Some(7), true));
        assert_eq!(read_arguments(""), (None, false));
    }

    #[test]
    fn the_store_package_names_the_same_object() {
        let script = include_str!("../../scripts/msix/pack_msix.sh");
        assert!(script.to_lowercase().contains(&format!("{RELEASE:?}").to_lowercase()));
    }

    /// Shows real notices and writes to the registry, so only on a test machine:
    /// `.github/workflows/packages.yml` runs it on Windows.
    #[test]
    #[ignore]
    fn windows_shows_replaces_and_closes_a_notice_and_brings_the_click_back() {
        use windows::Win32::System::Com::CoCreateInstance;

        let up = || {
            let app = HSTRING::from(crate::host::default_app_namespace());
            let all = ToastNotificationManager::History().unwrap().GetHistoryWithId(&app).unwrap();
            let first = all.GetAt(0).ok().map(|t| t.Content().unwrap().GetXml().unwrap().to_string());
            (all.Size().unwrap(), first.unwrap_or_default())
        };
        let pause = || std::thread::sleep(std::time::Duration::from_secs(2));

        let slots = Slots::default();
        let mut desktop = Desktop::new(slots.clone());
        assert!(desktop.app_id.is_some(), "a test program is in no package");
        desktop.show("02ab", &notice(Kind::Message, Some("Reply")), 1, Sound::Heard).unwrap();
        pause();
        assert_eq!(up().0, 1);
        desktop.show("02ab", &notice(Kind::Message, Some("Reply")), 2, Sound::Heard).unwrap();
        pause();
        let (count, xml) = up();
        assert_eq!(count, 1, "the newer notice takes the place of the older");
        assert!(xml.contains("(2)") && xml.contains("<input"), "{xml}");

        // The app was locked: the same notice, without the field.
        assert!(desktop.is_up(1) && !desktop.is_up(9));
        desktop.show("02ab", &notice(Kind::Message, None), 2, Sound::Silent).unwrap();
        pause();
        let (count, xml) = up();
        assert_eq!(count, 1);
        assert!(xml.contains("(2)") && !xml.contains("<input"), "{xml}");

        // What Windows does when the person clicks.
        // SAFETY: COM runs on this thread since `Desktop::new`.
        let clicks: INotificationActivationCallback =
            unsafe { CoCreateInstance(&DEVELOPMENT, None, CLSCTX_LOCAL_SERVER) }.unwrap();
        // SAFETY: constant strings and no data.
        unsafe { clicks.Activate(w!("app"), w!("1"), &[]) }.unwrap();
        assert_eq!(crate::message_notify::take_tapped_chat().as_deref(), Some("02ab"));
        assert!(crate::desktop_wake::take_window_raise().is_some());

        desktop.close(1);
        desktop.show("call", &notice(Kind::Call, None), 1, Sound::Heard).unwrap();
        pause();
        let (count, xml) = up();
        assert_eq!(count, 1);
        assert!(xml.contains("incomingCall"), "{xml}");
        desktop.close(2);
        pause();
        assert_eq!(up().0, 0);
    }
}
