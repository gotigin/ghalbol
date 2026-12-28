//! Copies of the account: the choice, the Google backup, the account file, and getting back in.

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::cfg;
use super::identity::{
    UnlockedSession, allow_unlock_attempt, install_unlocked, require_app_password, require_good_new_password,
};
use crate::account_copy::{self as copies, GoogleFiles, Opened, Opener};
use crate::attach_v1::now_ms;
use crate::contacts_v1;
use crate::preferences_v1::{copies_get, copies_update};
use crate::session_runtime::unlocked_identity_clone;

pub use crate::account_copy::MAX_FILE_BYTES as MAX_ACCOUNT_FILE_BYTES;

/// Why the phone could not put the copy in the Google backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoogleProblem {
    /// Android encrypts a backup only on a phone with a screen lock, so nothing was handed over.
    NoScreenLock,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyStatus {
    pub google: bool,
    pub messages: bool,
    /// When the phone last took the copy for the Google backup.
    pub google_at_ms: Option<i64>,
    pub google_problem: Option<GoogleProblem>,
    pub file_at_ms: Option<i64>,
    /// Contacts added after the account file was saved.
    pub contacts_since_file: usize,
}

pub fn copy_status(app_namespace: &str) -> CopyStatus {
    let cfg = cfg(app_namespace);
    let settings = copies_get(&cfg).unwrap_or_default();
    let agent = GoogleFiles::new(&cfg).ok().and_then(|f| f.status()).filter(|_| settings.google);
    let contacts_since_file = settings.file_at_ms.map_or(0, |saved| {
        let contacts = contacts_v1::list_contacts(app_namespace).unwrap_or_default();
        contacts.iter().filter(|c| c.is_known && c.created_at_ms.unwrap_or(0) > saved).count()
    });
    CopyStatus {
        google: settings.google,
        messages: settings.messages,
        google_at_ms: agent.as_ref().filter(|(_, what)| what == "ok").map(|(at, _)| *at),
        google_problem: (settings.google && !screen_lock_set()).then_some(GoogleProblem::NoScreenLock),
        file_at_ms: settings.file_at_ms,
        contacts_since_file,
    }
}

/// Android 9 and later encrypt the backup end to end, so only they are offered it.
pub fn google_copy_supported() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::sdk_int().is_ok_and(|sdk| sdk >= 28)
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Whether the phone has a PIN, pattern or password. Without one nothing goes to Google.
pub fn screen_lock_set() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::screen_lock_set()
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}

/// Keep a copy in the Google backup or not, and take messages along or not (also in later files).
/// Turning the copy off removes it from the backup.
pub fn set_copies(app_namespace: &str, google: bool, messages: bool) -> Result<(), String> {
    let cfg = cfg(app_namespace);
    let files = GoogleFiles::new(&cfg)?;
    if google {
        files.write(&cfg, &unlocked_identity_clone()?, messages, now_ms())?;
    } else {
        files.clear()?;
    }
    copies_update(&cfg, |c| (c.google, c.messages) = (google, messages)).map_err(|e| e.to_string())?;
    tell_backup_service();
    Ok(())
}

/// The account file, with messages if they were chosen.
pub fn account_file(app_namespace: &str) -> Result<Vec<u8>, String> {
    let cfg = cfg(app_namespace);
    let messages = copies_get(&cfg).map_err(|e| e.to_string())?.messages;
    copies::account_file(&cfg, &unlocked_identity_clone()?, messages, now_ms())
}

/// The name offered when the file is saved.
pub fn account_file_name() -> String {
    format!("GhalBol account {}.ghalbol", chrono::Local::now().format("%Y-%m-%d"))
}

/// The person saved [`account_file`] somewhere.
pub fn note_account_file_saved(app_namespace: &str) -> Result<(), String> {
    copies_update(&cfg(app_namespace), |c| c.file_at_ms = Some(now_ms())).map_err(|e| e.to_string())
}

/// When the copy that came back with the app from the Google backup was made. `None` once there
/// is an account on this device.
pub fn found_copy(app_namespace: &str) -> Option<i64> {
    if super::keystore_exists(app_namespace) {
        return None;
    }
    copies::saved_at_ms(GoogleFiles::new(&cfg(app_namespace)).ok()?.found()?.first()?)
}

/// An error for a chosen file that no password could open.
pub fn check_account_file(bytes: &[u8]) -> Result<(), String> {
    let old_backup = || bytes.starts_with(b"{") && bytes.windows(19).any(|w| w == b"identity_ciphertext");
    if copies::is_copy(bytes) || old_backup() { Ok(()) } else { Err(copies::NOT_A_COPY.into()) }
}

/// Where a copy to open comes from.
#[derive(Clone)]
pub enum CopySource {
    /// [`found_copy`].
    Google,
    /// The bytes of an account file, or of a backup from earlier versions.
    File(Vec<u8>),
}

/// Open a copy with the app password it was made with, and put everything back.
pub fn open_copy(app_namespace: &str, source: CopySource, password: &str) -> Result<UnlockedSession, String> {
    require_app_password(password)?;
    if let CopySource::File(bytes) = &source {
        if !copies::is_copy(bytes) {
            let json = std::str::from_utf8(bytes).map_err(|_| copies::NOT_A_COPY)?;
            return super::import_keystore(app_namespace, password, json);
        }
    }
    allow_unlock_attempt(app_namespace)?;
    open(app_namespace, source, &Opener::Password(password))
}

/// Open a copy without its password: the private key and its algorithm are enough.
pub fn open_copy_with_private_key(
    app_namespace: &str,
    source: CopySource,
    secret_hex: &str,
    algorithm: &str,
    new_password: &str,
) -> Result<UnlockedSession, String> {
    require_good_new_password(new_password)?;
    if matches!(&source, CopySource::File(bytes) if !copies::is_copy(bytes)) {
        // A backup of earlier versions holds nothing but the key.
        return super::unlock_with_options(app_namespace, new_password, Some(algorithm), Some(secret_hex));
    }
    let algorithm = crate::IdentityAlgorithm::from_wire_id(algorithm)?;
    open(app_namespace, source, &Opener::PrivateKey { secret_hex, algorithm, new_password })
}

fn open(app_namespace: &str, source: CopySource, opener: &Opener<'_>) -> Result<UnlockedSession, String> {
    let cfg = cfg(app_namespace);
    let google = GoogleFiles::new(&cfg)?;
    let (files, from_google) = match source {
        CopySource::Google => (google.found().ok_or(copies::NOT_A_COPY)?, true),
        CopySource::File(bytes) => (vec![bytes], false),
    };
    let Opened { identity, account, messages } = copies::open_and_keep_identity(&cfg, &files, opener)?;
    let session = install_unlocked(app_namespace, identity)?;
    let with_messages = messages.is_some() || account.as_ref().is_some_and(copies::wants_messages);
    // The account is open now. Trouble with the rest must not look like a failure to get in, and
    // what Google gave back is kept until everything of it is here.
    match copies::put_back(&cfg, account, messages) {
        Ok(()) if from_google => {
            google.forget_found()?;
            // Else this copy stays at Google as it is, with today's password after the next one was
            // chosen, or goes with the next backup.
            if let Err(e) = set_copies(app_namespace, true, with_messages) {
                crate::flow_log::warn("Copy", format!("copy not kept current: {e}"));
            }
        }
        Ok(()) => {}
        Err(e) => crate::flow_log::warn("Copy", format!("not everything was put back: {e}")),
    }
    Ok(session)
}

/// The password changed: the copy in the Google backup opens with the new one from now on.
pub(super) fn relock_google_copy(app_namespace: &str) {
    let settings = copies_get(&cfg(app_namespace)).unwrap_or_default();
    if settings.google
        && google_copy_supported()
        && let Err(e) = set_copies(app_namespace, true, settings.messages)
    {
        crate::flow_log::warn("Copy", format!("copy keeps the old password for now: {e}"));
    }
}

/// The account is deleted from this device: its copy in the Google backup goes too.
pub(super) fn drop_google_copy(app_namespace: &str) {
    let files = GoogleFiles::new(&cfg(app_namespace));
    if let Err(e) = files.and_then(|f| f.clear().and_then(|()| f.forget_found())) {
        crate::flow_log::warn("Copy", format!("copy not removed: {e}"));
    }
    tell_backup_service();
}

/// How often messages are taken along again. Android sends a copy every few hours at most.
const MESSAGES_EVERY: Duration = Duration::from_secs(60 * 60);
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// A person in the contact list as its owner made them: added, named, blocked, address hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Person {
    key: String,
    name: Option<String>,
    known: bool,
    blocked: bool,
    hide_address: bool,
}

/// Whoever only wrote to us is left out: strangers must not be able to cause a copy every minute.
fn chosen_people(app_namespace: &str) -> Result<Vec<Person>, String> {
    let contacts = contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?;
    let mut people: Vec<Person> = contacts
        .into_iter()
        .filter(|c| c.is_known || c.is_blocked)
        .map(|c| Person {
            key: c.public_key_hex,
            name: c.display_alias,
            known: c.is_known,
            blocked: c.is_blocked,
            hide_address: c.hide_address,
        })
        .collect();
    // The list itself is in the order of the last messages.
    people.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(people)
}

#[derive(Default)]
struct LastCopy {
    contacts: u64,
    people: Vec<Person>,
    /// The person's own ones: address hidden, name, language…
    settings: serde_json::Value,
    chats: Option<(std::time::SystemTime, u64)>,
    screen_lock: bool,
    at: Option<Instant>,
}

/// Whose copy is kept current, and how it was last written.
#[derive(Default)]
struct Watched {
    app_namespace: String,
    last: LastCopy,
}

fn watched() -> MutexGuard<'static, Watched> {
    static WATCHED: OnceLock<Mutex<Watched>> = OnceLock::new();
    WATCHED.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps the copy for the Google backup current while the app is signed in. Every way of signing in
/// calls this; the copy is renewed a minute later at most, and then when something changed.
pub(super) fn keep_google_copy_current(app_namespace: &str) {
    static THREAD: OnceLock<()> = OnceLock::new();
    *watched() = Watched { app_namespace: app_namespace.to_string(), last: LastCopy::default() };
    if !google_copy_supported() {
        return;
    }
    THREAD.get_or_init(|| {
        let run = || {
            loop {
                std::thread::sleep(LOOK_EVERY);
                let mut watched = watched();
                let Watched { app_namespace, last } = &mut *watched;
                if let Err(e) = refresh_google_copy(app_namespace, last) {
                    crate::flow_log::warn("Copy", format!("copy for the Google backup: {e}"));
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("account-copy".into()).spawn(run) {
            crate::flow_log::warn("Copy", format!("no copies while running: {e}"));
        }
    });
}

fn refresh_google_copy(app_namespace: &str, last: &mut LastCopy) -> Result<(), String> {
    let Ok(ident) = unlocked_identity_clone() else {
        return Ok(());
    };
    let cfg = cfg(app_namespace);
    let settings = copies_get(&cfg).map_err(|e| e.to_string())?;
    if !settings.google {
        return Ok(());
    }
    let contacts = contacts_v1::contacts_change_version();
    let chats = crate::dm_transcript_store::chats_stamp(app_namespace);
    let own_settings = crate::preferences_v1::export_for_copy(&cfg).map_err(|e| e.to_string())?;
    let same_settings = own_settings == last.settings;
    let unchanged =
        same_settings && contacts == last.contacts && (chats == last.chats || !settings.messages);
    // Android asked for the copy while there was no screen lock, got nothing, and must be told again.
    let screen_lock = screen_lock_set();
    let lock_is_new = screen_lock && !last.screen_lock;
    if unchanged && !lock_is_new && last.at.is_some() {
        return Ok(());
    }
    // Every message changes the contact list too, so messages wait. A change of people or
    // settings does not.
    let people = chosen_people(app_namespace)?;
    let only_messages = people == last.people && same_settings && !lock_is_new;
    if only_messages && last.at.is_some_and(|at| at.elapsed() < MESSAGES_EVERY) {
        return Ok(());
    }
    GoogleFiles::new(&cfg)?.write(&cfg, &ident, settings.messages, now_ms())?;
    let at = Some(Instant::now());
    *last = LastCopy { contacts, people, settings: own_settings, chats, screen_lock, at };
    tell_backup_service();
    Ok(())
}

fn tell_backup_service() {
    #[cfg(target_os = "android")]
    if let Err(e) = crate::incoming_call_android::backup_data_changed() {
        crate::flow_log::warn("Copy", format!("backup service not told: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host;

    const NS: &str = "test.copy.people";
    const FRIEND: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
    const STRANGER: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";

    #[test]
    fn people_go_into_the_copy_at_once_and_messages_wait() {
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let me = crate::create_or_unlock_identity_v1(&cfg(NS), "pw").unwrap();
        crate::session_runtime::install_unlocked_identity(me).unwrap();
        host::set_copies(NS, true, true).unwrap();
        let account = GoogleFiles::new(&cfg(NS)).unwrap().account();
        let mut last = LastCopy::default();
        let mut renews = || {
            std::fs::remove_file(&account).ok();
            refresh_google_copy(NS, &mut last).unwrap();
            account.exists()
        };
        assert!(renews(), "the first look");
        assert!(!renews(), "nothing changed");
        host::add_contact(NS, FRIEND, None).unwrap();
        assert!(renews(), "added");
        host::rename_contact(NS, FRIEND, "Amina").unwrap();
        assert!(renews(), "named");
        for block in [true, false] {
            host::set_blocked(NS, FRIEND, block).unwrap();
            assert!(renews(), "blocked: {block}");
        }
        contacts_v1::replace_preview(NS, FRIEND, "hello").unwrap();
        contacts_v1::upsert_contact(NS, contacts_v1::SavedContact::unknown(STRANGER.into())).unwrap();
        assert!(!renews(), "a message, and a stranger");
        host::remove_contact(NS, FRIEND).unwrap();
        assert!(renews(), "removed");
        for hide in [true, false] {
            host::set_hide_address(NS, hide).unwrap();
            assert!(renews(), "address hidden: {hide}");
        }
        host::set_ui_locale(NS, "ur").unwrap();
        assert!(renews(), "language");
        assert!(!renews(), "nothing changed since");
    }

    /// The fingerprint only fetches the password for `unlock`.
    #[test]
    fn every_way_of_signing_in_keeps_the_copy_current() {
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let me = crate::create_or_unlock_identity_v1(&cfg(NS), "pw").unwrap();
        let (secret, algorithm) = (crate::keystore_v1::secret_key_hex_from_identity(&me), me.algorithm().wire_id());
        let ways: [(&str, &dyn Fn() -> Result<UnlockedSession, String>); 3] = [
            ("password", &|| host::unlock(NS, "pw")),
            ("password page", &|| host::unlock_with_options(NS, "pw", None, None)),
            ("private key", &|| host::unlock_with_private_key(NS, &secret, algorithm, "river lamp sofa")),
        ];
        for (name, sign_in) in ways {
            *watched() = Watched::default();
            sign_in().unwrap();
            assert_eq!(watched().app_namespace, NS, "{name}");
            host::lock();
        }
    }

    #[test]
    fn a_copy_that_was_switched_off_is_not_shown_as_saved_later() {
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let me = crate::create_or_unlock_identity_v1(&cfg(NS), "pw").unwrap();
        crate::session_runtime::install_unlocked_identity(me).unwrap();
        host::set_copies(NS, true, true).unwrap();
        assert_eq!(copy_status(NS).google_at_ms, None, "Android has not taken it yet");
        let status = GoogleFiles::new(&cfg(NS)).unwrap().account().with_file_name("status");
        std::fs::write(&status, "5000 ok").unwrap();
        assert_eq!(copy_status(NS).google_at_ms, Some(5000));
        std::fs::write(&status, "6000 no_lock").unwrap();
        assert_eq!(copy_status(NS).google_at_ms, None);
        std::fs::write(&status, "7000 ok").unwrap();
        for on in [false, true] {
            host::set_copies(NS, on, true).unwrap();
            assert_eq!(copy_status(NS).google_at_ms, None, "on: {on}");
            // The agent deletes what Google holds only with this sign.
            assert_eq!(status.with_file_name("unwanted").is_file(), !on, "on: {on}");
        }
    }

    #[test]
    fn an_account_that_google_gave_back_goes_on_being_copied() {
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let me = crate::create_or_unlock_identity_v1(&cfg(NS), "pw").unwrap();
        crate::session_runtime::install_unlocked_identity(me).unwrap();
        let account = GoogleFiles::new(&cfg(NS)).unwrap().account();
        // As after the app was removed and installed again.
        let reinstall = || {
            host::lock();
            std::fs::rename(&account, account.with_file_name("found-account")).unwrap();
            crate::delete_stored_identity_v1(&cfg(NS)).unwrap();
        };
        for messages in [true, false] {
            host::set_copies(NS, true, messages).unwrap();
            reinstall();
            host::open_copy(NS, CopySource::Google, "pw").unwrap();
            let kept = copies_get(&cfg(NS)).unwrap();
            assert_eq!((kept.google, kept.messages), (true, messages));
            assert!(account.is_file() && found_copy(NS).is_none());
        }
        crate::change_password_v1(&cfg(NS), "pw", "river lamp sofa").unwrap();
        host::set_copies(NS, true, false).unwrap();
        reinstall();
        assert!(host::open_copy(NS, CopySource::Google, "pw").is_err());
        host::open_copy(NS, CopySource::Google, "river lamp sofa").unwrap();
    }
}
