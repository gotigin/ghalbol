//! Heavy host work off the UI thread (unlock, network start, invites, delivery, attachments).
//!
//! Results land in slots; [`start_ui_poll`] wakes the UI via `SignalToUI` so
//! `drain_events` can apply them without freezing the event loop.

use ghalbol_core::host::{self, UnlockedSession};
use makepad_widgets::makepad_platform::SignalToUI;
use ghalbol_core::update_check::{Newer, newer_version};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

fn wake_ui() {
    crate::env_load::request_poll();
    SignalToUI::set_ui_signal();
}

fn lock_slot<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

// --- Unlock / create / import ---------------------------------------------

#[derive(Debug)]
pub enum UnlockOutcome {
    Session {
        session: UnlockedSession,
        creating: bool,
        net_status: String,
    },
    RelockOk {
        public_key_hex: String,
    },
    /// The app started, and this device doesn't ask for the password. Without an account it does now.
    Kept(String),
    Err(String),
    /// The password opens each of these accounts. Nothing is opened yet.
    Choose(Vec<host::AccountHere>),
    /// The phone's question for the fingerprint did not open the app.
    NoFingerprint(host::NoFingerprint),
}

struct UnlockSlot {
    busy: bool,
    result: Option<UnlockOutcome>,
}

fn unlock_slot() -> &'static Mutex<UnlockSlot> {
    static S: OnceLock<Mutex<UnlockSlot>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(UnlockSlot {
            busy: false,
            result: None,
        })
    })
}

pub fn unlock_busy() -> bool {
    lock_slot(unlock_slot()).busy
}

/// Biometric unlock (Android) off the UI thread: the system prompt blocks until the person
/// answers. Shares the unlock slot with password unlock; returns false if a job is running.
/// `relock_only`: the account is open already, only this window is locked.
pub fn start_biometric_unlock(namespace: String, relock_only: bool) -> bool {
    {
        let mut s = lock_slot(unlock_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-biometric-unlock".into())
        .spawn(move || {
            let outcome = if relock_only {
                match host::relock_with_biometric(&namespace) {
                    Ok(()) => UnlockOutcome::RelockOk { public_key_hex: String::new() },
                    Err(no) => UnlockOutcome::NoFingerprint(no),
                }
            } else {
                match host::unlock_with_biometric(&namespace) {
                    Ok(session) => {
                        let net_status = network_status(&session.app_namespace);
                        UnlockOutcome::Session {
                            session,
                            creating: false,
                            net_status,
                        }
                    }
                    Err(no) => UnlockOutcome::NoFingerprint(no),
                }
            };
            {
                let mut s = lock_slot(unlock_slot());
                s.result = Some(outcome);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

/// Open the account with the key kept on this device, and its network. On Android a start without a
/// window and the window can come together: the second one waits and finds it open.
pub(crate) fn open_kept_account(namespace: &str) -> Option<String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = lock_slot(&ONE_AT_A_TIME);
    host::open_without_password(namespace)?;
    Some(network_status(namespace))
}

/// Open the account with the key kept on this device, in the unlock slot: the system's key store can
/// take a moment.
pub fn start_kept_account(namespace: String) {
    lock_slot(unlock_slot()).busy = true;
    let started = std::thread::Builder::new().name("ghalbol-kept-account".into()).spawn(move || {
        let net_status = open_kept_account(&namespace).unwrap_or_default();
        *lock_slot(unlock_slot()) = UnlockSlot { busy: false, result: Some(UnlockOutcome::Kept(net_status)) };
        wake_ui();
    });
    if started.is_err() {
        lock_slot(unlock_slot()).busy = false;
    }
}

static ASK_CHANGED: Mutex<Option<Result<(), String>>> = Mutex::new(None);

/// Change how often this device asks. The desktop may ask for the password of its key store.
pub fn start_ask_change(namespace: String, ask: host::AskPassword) {
    let _ = std::thread::Builder::new().name("ghalbol-ask-password".into()).spawn(move || {
        let done = host::set_ask_password(&namespace, ask);
        *lock_slot(&ASK_CHANGED) = Some(done);
        wake_ui();
    });
}

static BLOCKED_BY_KEY: Mutex<(bool, Option<Result<(), String>>)> = Mutex::new((false, None));

/// Block an account of which only the private key is here; waits for the servers. False while one runs.
pub fn start_block_by_key(namespace: String, secret: String, algorithm: String) -> bool {
    if std::mem::replace(&mut lock_slot(&BLOCKED_BY_KEY).0, true) {
        return false;
    }
    let _ = std::thread::Builder::new().name("ghalbol-block".into()).spawn(move || {
        let done = host::block_account_with_key(&namespace, secret.trim(), &algorithm);
        *lock_slot(&BLOCKED_BY_KEY) = (false, Some(done));
        wake_ui();
    });
    true
}

pub fn take_block_by_key() -> Option<Result<(), String>> {
    lock_slot(&BLOCKED_BY_KEY).1.take()
}

pub fn take_ask_change() -> Option<Result<(), String>> {
    lock_slot(&ASK_CHANGED).take()
}

type FingerprintResult = Result<(), host::NoFingerprint>;

struct FingerprintSlot {
    busy: bool,
    result: Option<FingerprintResult>,
}

static FINGERPRINT: Mutex<FingerprintSlot> = Mutex::new(FingerprintSlot { busy: false, result: None });

/// Let the fingerprint open the app from now on. The phone asks for it, and calls go on meanwhile.
/// False while it is asking already.
pub fn start_fingerprint_on(namespace: String, password: String) -> bool {
    {
        let mut s = lock_slot(&FINGERPRINT);
        if s.busy {
            return false;
        }
        *s = FingerprintSlot { busy: true, result: None };
    }
    let started = std::thread::Builder::new().name("ghalbol-fingerprint-on".into()).spawn(move || {
        let result = host::enable_biometric_unlock(&namespace, &password);
        *lock_slot(&FINGERPRINT) = FingerprintSlot { busy: false, result: Some(result) };
        wake_ui();
    });
    if started.is_err() {
        lock_slot(&FINGERPRINT).busy = false;
    }
    started.is_ok()
}

pub fn take_fingerprint_on() -> Option<FingerprintResult> {
    lock_slot(&FINGERPRINT).result.take()
}

type PasswordResult = Result<String, host::NoFingerprint>;

static FOUND_PASSWORD: Mutex<Option<PasswordResult>> = Mutex::new(None);

/// The phone asks for the fingerprint, and the password comes back.
pub fn start_password_by_fingerprint(namespace: String) {
    let _ = std::thread::Builder::new().name("ghalbol-find-password".into()).spawn(move || {
        let found = host::password_by_fingerprint(&namespace).map(|password| password.to_string());
        *lock_slot(&FOUND_PASSWORD) = Some(found);
        wake_ui();
    });
}

pub fn take_found_password() -> Option<PasswordResult> {
    lock_slot(&FOUND_PASSWORD).take()
}

/// Start the network; a failure is a line for the hub, not a failed unlock.
fn network_status(namespace: &str) -> String {
    match host::start_network(namespace) {
        Ok(_) => String::new(),
        Err(e) => format!("Network: {e}"),
    }
}

fn opened(session: host::UnlockedSession) -> UnlockOutcome {
    UnlockOutcome::Session { net_status: network_status(&session.app_namespace), session, creating: false }
}

/// Open one of the accounts that `password` opens. If it is the open one, only this window was locked.
fn open_account(namespace: &str, password: &str, public_key_hex: String) -> UnlockOutcome {
    let is_open = host::running_session(namespace).is_some_and(|s| s.public_key_hex == public_key_hex);
    let outcome = if is_open {
        host::reveal_secret(namespace, password).map(|_| UnlockOutcome::RelockOk { public_key_hex })
    } else {
        host::unlock_chosen(namespace, password, &public_key_hex).map(opened)
    };
    outcome.unwrap_or_else(UnlockOutcome::Err)
}

/// Open the only one of `accounts`, or let the person choose. `None` without any.
fn open_or_choose(namespace: &str, password: &str, mut accounts: Vec<host::AccountHere>) -> Option<UnlockOutcome> {
    if accounts.len() > 1 {
        return Some(UnlockOutcome::Choose(accounts));
    }
    accounts.pop().map(|only| open_account(namespace, password, only.public_key_hex))
}

/// Start Argon2 unlock (+ optional `start_network`) off the UI thread.
/// Returns false if a job is already running.
pub fn start_unlock(
    namespace: String,
    password: String,
    create_new: bool,
    algorithm: String,
    secret: String,
    relock_only: bool,
    by_key: bool,
    // Instead of the account of this device, which is put aside.
    start_over: bool,
    // "Other account on this device": which of them does the password open?
    other: bool,
) -> bool {
    {
        let mut s = lock_slot(unlock_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-unlock".into())
        .spawn(move || {
            let found = if other { host::accounts_with_password(&namespace, &password) } else { Vec::new() };
            // The password doesn't fit the account used last. All were tried already if `other`.
            let open_another = |error: String| {
                let others = if other { Vec::new() } else { host::other_accounts_with_password(&namespace, &password, &error) };
                open_or_choose(&namespace, &password, others).unwrap_or(UnlockOutcome::Err(error))
            };
            let outcome = if let Some(outcome) = open_or_choose(&namespace, &password, found) {
                outcome
            } else if by_key {
                let before = host::running_session(&namespace).map(|s| s.public_key_hex);
                match host::unlock_with_private_key(&namespace, &secret, &algorithm, &password) {
                    // The key of an account that was put aside opens that one instead.
                    Ok(s) if relock_only && before == Some(s.public_key_hex.clone()) => UnlockOutcome::RelockOk {
                        public_key_hex: String::new(),
                    },
                    Ok(session) => opened(session),
                    Err(e) => UnlockOutcome::Err(e),
                }
            } else if relock_only {
                match host::reveal_secret(&namespace, &password) {
                    Ok(_) => UnlockOutcome::RelockOk {
                        public_key_hex: String::new(),
                    },
                    Err(e) => open_another(e),
                }
            } else if !start_over && host::keystore_exists(&namespace) {
                match host::unlock(&namespace, &password) {
                    Ok(session) => opened(session),
                    Err(e) => open_another(e),
                }
            } else {
                let secret_opt = if create_new {
                    None
                } else if secret.trim().is_empty() {
                    None
                } else {
                    Some(secret.as_str())
                };
                let open = || host::unlock_with_options(&namespace, &password, Some(&algorithm), secret_opt);
                match if start_over { host::start_over(&namespace, open) } else { open() } {
                    Ok(session) => {
                        let net_status = if create_new {
                            String::new()
                        } else {
                            network_status(&session.app_namespace)
                        };
                        UnlockOutcome::Session {
                            session,
                            creating: create_new,
                            net_status,
                        }
                    }
                    Err(e) => UnlockOutcome::Err(e),
                }
            };
            {
                let mut s = lock_slot(unlock_slot());
                s.result = Some(outcome);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

/// Open the account that was chosen from [`UnlockOutcome::Choose`]. If it is the open one, only this
/// window was locked.
pub fn start_chosen_account(namespace: String, password: String, public_key_hex: String) {
    lock_slot(unlock_slot()).busy = true;
    let started = std::thread::Builder::new().name("ghalbol-chosen-account".into()).spawn(move || {
        let result = Some(open_account(&namespace, &password, public_key_hex));
        *lock_slot(unlock_slot()) = UnlockSlot { busy: false, result };
        wake_ui();
    });
    if started.is_err() {
        lock_slot(unlock_slot()).busy = false;
    }
}

/// Open a copy of the account in the unlock slot: with its password, or with the private key and
/// its algorithm, and `password` as the new one.
pub fn start_open_copy(
    namespace: String,
    source: host::CopySource,
    password: String,
    by_key: Option<(String, String)>,
    start_over: bool,
) {
    {
        let mut s = lock_slot(unlock_slot());
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new().name("ghalbol-open-copy".into()).spawn(move || {
        let open = || match by_key {
            Some((secret, algorithm)) => {
                host::open_copy_with_private_key(&namespace, source, &secret, &algorithm, &password)
            }
            None => host::open_copy(&namespace, source, &password),
        };
        let outcome = match if start_over { host::start_over(&namespace, open) } else { open() } {
            Ok(session) => UnlockOutcome::Session {
                net_status: network_status(&session.app_namespace),
                session,
                creating: false,
            },
            Err(e) => UnlockOutcome::Err(e),
        };
        {
            let mut s = lock_slot(unlock_slot());
            s.result = Some(outcome);
            s.busy = false;
        }
        wake_ui();
    });
}

pub fn take_unlock_result() -> Option<UnlockOutcome> {
    lock_slot(unlock_slot()).result.take()
}

/// Fill RelockOk public key from the live session (worker does not know it).
pub fn patch_relock_pk(outcome: &mut UnlockOutcome, pk: String) {
    if let UnlockOutcome::RelockOk { public_key_hex } = outcome {
        *public_key_hex = pk;
    }
}

// --- How the messages stand -------------------------------------------------

struct DeliverySlot {
    busy: bool,
    result: Option<host::DeliveryState>,
}

fn delivery_slot() -> &'static Mutex<DeliverySlot> {
    static S: Mutex<DeliverySlot> = Mutex::new(DeliverySlot { busy: false, result: None });
    &S
}

pub fn start_delivery_state(namespace: String) {
    {
        let mut s = lock_slot(delivery_slot());
        if s.busy {
            return;
        }
        *s = DeliverySlot { busy: true, result: None };
    }
    let started = std::thread::Builder::new().name("ghalbol-delivery".into()).spawn(move || {
        let state = host::delivery_state(&namespace);
        *lock_slot(delivery_slot()) = DeliverySlot { busy: false, result: Some(state) };
        wake_ui();
    });
    if started.is_err() {
        lock_slot(delivery_slot()).busy = false;
    }
}

pub fn take_delivery_state() -> Option<host::DeliveryState> {
    lock_slot(delivery_slot()).result.take()
}

// --- Copies of the account ------------------------------------------------

/// What was asked for is done, with the account file if one was wanted.
type CopiesResult = Result<Option<Vec<u8>>, String>;

struct CopiesSlot {
    busy: bool,
    result: Option<CopiesResult>,
}

static COPIES: Mutex<CopiesSlot> = Mutex::new(CopiesSlot { busy: false, result: None });

/// Keep these copies from now on, and make an account file if `file`. A long chat history takes a
/// moment. False while the last request still runs.
pub fn start_copies(namespace: String, google: bool, messages: bool, file: bool) -> bool {
    {
        let mut s = lock_slot(&COPIES);
        if s.busy {
            return false;
        }
        s.busy = true;
    }
    let _ = std::thread::Builder::new().name("ghalbol-copies".into()).spawn(move || {
        let result = host::set_copies(&namespace, google, messages)
            .and_then(|()| file.then(|| host::account_file(&namespace)).transpose());
        {
            let mut s = lock_slot(&COPIES);
            s.result = Some(result);
            s.busy = false;
        }
        wake_ui();
    });
    true
}

pub fn take_copies() -> Option<CopiesResult> {
    lock_slot(&COPIES).result.take()
}

/// A finished [`start_contacts_export`] or [`start_contacts_import`].
pub enum ContactsJob {
    /// The file, and how many people are in it.
    Export(Result<(Vec<u8>, usize), String>),
    Import(Result<host::ImportedContacts, String>),
}

/// Whether one runs, and the last result. The password of the file takes a moment to check.
static CONTACTS: Mutex<(bool, Option<ContactsJob>)> = Mutex::new((false, None));

fn start_contacts_job(job: impl FnOnce() -> ContactsJob + Send + 'static) {
    if std::mem::replace(&mut lock_slot(&CONTACTS).0, true) {
        return;
    }
    let run = || {
        let done = job();
        *lock_slot(&CONTACTS) = (false, Some(done));
        wake_ui();
    };
    if std::thread::Builder::new().name("ghalbol-contacts".into()).spawn(run).is_err() {
        lock_slot(&CONTACTS).0 = false;
    }
}

pub fn start_contacts_export(namespace: String, password: Option<String>) {
    start_contacts_job(move || ContactsJob::Export(host::export_contacts(&namespace, password.as_deref())));
}

pub fn start_contacts_import(namespace: String, file: Vec<u8>, typed: String) {
    start_contacts_job(move || ContactsJob::Import(host::import_contacts(&namespace, &file, &typed)));
}

pub fn take_contacts_job() -> Option<ContactsJob> {
    lock_slot(&CONTACTS).1.take()
}

// --- Password change ------------------------------------------------------

struct PasswordSlot {
    busy: bool,
    result: Option<Result<String, String>>,
}

fn password_slot() -> &'static Mutex<PasswordSlot> {
    static S: OnceLock<Mutex<PasswordSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(PasswordSlot {
        busy: false,
        result: None,
    }))
}

pub fn password_busy() -> bool {
    lock_slot(password_slot()).busy
}

pub fn start_password_change(namespace: String, current: String, new_password: String) -> bool {
    {
        let mut s = lock_slot(password_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-password".into())
        .spawn(move || {
            let result = host::change_password(&namespace, &current, &new_password).map(|()| {
                "Password changed. Export a new backup. Older backups still use the old password."
                    .into()
            });
            {
                let mut s = lock_slot(password_slot());
                s.result = Some(result);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

pub fn take_password_change() -> Option<Result<String, String>> {
    lock_slot(password_slot()).result.take()
}

// --- Newer version ----------------------------------------------------------

struct UpdateSlot {
    busy: bool,
    ask_again: Option<SystemTime>,
    /// What the last answer said, until it is taken.
    result: Option<Option<Newer>>,
}

static UPDATE: Mutex<UpdateSlot> =
    Mutex::new(UpdateSlot { busy: false, ask_again: None, result: None });

/// Ask for a newer version, every hour while the app is used; ten minutes after a
/// question without an answer.
pub fn look_for_update() {
    const HOUR: Duration = Duration::from_secs(60 * 60);
    const TEN_MINUTES: Duration = Duration::from_secs(10 * 60);
    {
        let mut s = lock_slot(&UPDATE);
        // The time of day, because the other clock stands still while a phone sleeps. More than
        // an hour to go: somebody set the clock back.
        let now = SystemTime::now();
        let wait = s.ask_again.and_then(|at| at.duration_since(now).ok());
        if s.busy || wait.is_some_and(|w| w > Duration::ZERO && w <= HOUR) {
            return;
        }
        s.busy = true;
    }
    let started = std::thread::Builder::new().name("ghalbol-update".into()).spawn(|| {
        let answer = newer_version(crate::app_help::VERSION);
        let pause = if answer.is_ok() { HOUR } else { TEN_MINUTES };
        {
            let mut s = lock_slot(&UPDATE);
            s.busy = false;
            s.ask_again = Some(SystemTime::now() + pause);
            match answer {
                Ok(newer) => s.result = Some(newer),
                Err(e) => host::log_warning("update", &e),
            }
        }
        wake_ui();
    });
    if started.is_err() {
        lock_slot(&UPDATE).busy = false;
    }
}

/// Show every step of getting the newer version at once.
pub fn follow_update() {
    ghalbol_core::self_update::when_changed(wake_ui);
}

pub fn take_update() -> Option<Option<Newer>> {
    lock_slot(&UPDATE).result.take()
}

// --- Accept invite (paste / deep link / QR text) --------------------------------

pub struct InviteJoinResult {
    pub raw: String,
    pub result: Result<String, String>,
}

struct InviteSlot {
    busy: bool,
    result: Option<InviteJoinResult>,
}

fn invite_slot() -> &'static Mutex<InviteSlot> {
    static S: OnceLock<Mutex<InviteSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(InviteSlot {
        busy: false,
        result: None,
    }))
}

pub fn invite_busy() -> bool {
    lock_slot(invite_slot()).busy
}

pub fn start_accept_invite(namespace: String, raw: String) -> bool {
    if raw.trim().is_empty() {
        return false;
    }
    {
        let mut s = lock_slot(invite_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-invite".into())
        .spawn(move || {
            let result = host::accept_invite(&namespace, raw.trim());
            let out = InviteJoinResult { raw, result };
            {
                let mut s = lock_slot(invite_slot());
                s.result = Some(out);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

pub fn take_accept_invite() -> Option<InviteJoinResult> {
    lock_slot(invite_slot()).result.take()
}

// --- start_network (can wait on p2p stop join) ----------------------------------

struct NetworkSlot {
    busy: bool,
    result: Option<Result<(), String>>,
}

fn network_slot() -> &'static Mutex<NetworkSlot> {
    static S: OnceLock<Mutex<NetworkSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(NetworkSlot {
        busy: false,
        result: None,
    }))
}

pub fn start_network_bg(namespace: String) -> bool {
    {
        let mut s = lock_slot(network_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-network".into())
        .spawn(move || {
            let result = host::start_network(&namespace).map(|_| ());
            {
                let mut s = lock_slot(network_slot());
                s.result = Some(result);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

pub fn take_start_network() -> Option<Result<(), String>> {
    lock_slot(network_slot()).result.take()
}

// --- QR picture decode + join (image decode off UI thread) ----------------------

struct QrJoinSlot {
    busy: bool,
    result: Option<Result<String, String>>,
}

fn qr_join_slot() -> &'static Mutex<QrJoinSlot> {
    static S: OnceLock<Mutex<QrJoinSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(QrJoinSlot {
        busy: false,
        result: None,
    }))
}

pub fn qr_join_busy() -> bool {
    lock_slot(qr_join_slot()).busy
}

pub fn start_qr_picture_join(namespace: String, path: String) -> bool {
    {
        let mut s = lock_slot(qr_join_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-qr-join".into())
        .spawn(move || {
            let result =
                host::decode_qr_file(&path).and_then(|text| host::accept_invite(&namespace, &text));
            {
                let mut s = lock_slot(qr_join_slot());
                s.result = Some(result);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

pub fn take_qr_picture_join() -> Option<Result<String, String>> {
    lock_slot(qr_join_slot()).result.take()
}

// --- Send files and forward (a large file is read to its end first) --------------------------

fn sent() -> &'static Mutex<Vec<Result<&'static str, String>>> {
    static S: Mutex<Vec<Result<&'static str, String>>> = Mutex::new(Vec::new());
    &S
}

/// Run `send` off the UI thread; [`take_sent`] gives its result, `note` if it went well.
pub fn send_off(note: &'static str, send: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let started = std::thread::Builder::new().name("ghalbol-send-file".into()).spawn(move || {
        let result = send().map(|()| note);
        lock_slot(sent()).push(result);
        wake_ui();
    });
    if let Err(e) = started {
        lock_slot(sent()).push(Err(e.to_string()));
    }
}

pub fn take_sent() -> Option<Result<&'static str, String>> {
    lock_slot(sent()).pop()
}

type LetterResult = Result<ghalbol_core::write_to_us::Sent, String>;

fn letter() -> &'static Mutex<Option<LetterResult>> {
    static S: Mutex<Option<LetterResult>> = Mutex::new(None);
    &S
}

/// Send a letter to us off the UI thread; [`take_letter`] gives what came of it.
pub fn send_letter(namespace: String, text: String) {
    let started = std::thread::Builder::new().name("ghalbol-letter".into()).spawn(move || {
        let result = ghalbol_core::write_to_us::send(&namespace, &text);
        *lock_slot(letter()) = Some(result);
        wake_ui();
    });
    if let Err(e) = started {
        *lock_slot(letter()) = Some(Err(e.to_string()));
    }
}

pub fn take_letter() -> Option<LetterResult> {
    lock_slot(letter()).take()
}

/// A new number for each page before sending, so that a late answer is not taken for the wrong one.
#[cfg(target_os = "android")]
pub fn next_round() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// The page it was picked for, and where the file is kept.
#[cfg(target_os = "android")]
type KeptFile = (u64, Result<String, String>);

#[cfg(target_os = "android")]
fn kept_files() -> &'static Mutex<Vec<KeptFile>> {
    static S: Mutex<Vec<KeptFile>> = Mutex::new(Vec::new());
    &S
}

/// Keep picked files encrypted, one after the other; [`take_kept_files`] gives those that are done.
#[cfg(target_os = "android")]
pub fn keep_picked_files(namespace: String, round: u64, picked: Vec<String>) {
    let count = picked.len();
    let started = std::thread::Builder::new().name("ghalbol-keep-files".into()).spawn(move || {
        for uri in picked {
            let kept = host::keep_picked_file(&namespace, &uri);
            lock_slot(kept_files()).push((round, kept));
            wake_ui();
        }
    });
    if let Err(e) = started {
        lock_slot(kept_files()).extend((0..count).map(|_| (round, Err(e.to_string()))));
    }
}

#[cfg(target_os = "android")]
pub fn take_kept_files() -> Vec<KeptFile> {
    std::mem::take(&mut *lock_slot(kept_files()))
}

// --- Attachment tap-to-download (host RPC + p2p lock off UI thread) -------------

pub struct AttachmentFetchJob {
    pub result: Result<String, String>,
}

struct AttachFetchSlot {
    busy: bool,
    result: Option<AttachmentFetchJob>,
}

fn attach_fetch_slot() -> &'static Mutex<AttachFetchSlot> {
    static S: OnceLock<Mutex<AttachFetchSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(AttachFetchSlot {
        busy: false,
        result: None,
    }))
}

pub fn attachment_fetch_busy() -> bool {
    lock_slot(attach_fetch_slot()).busy
}

pub fn start_attachment_fetch(peer: String, offer_id: String) -> bool {
    if peer.trim().is_empty() || offer_id.trim().is_empty() {
        return false;
    }
    {
        let mut s = lock_slot(attach_fetch_slot());
        if s.busy {
            return false;
        }
        s.busy = true;
        s.result = None;
    }
    let _ = std::thread::Builder::new()
        .name("ghalbol-attach".into())
        .spawn(move || {
            let result = host::fetch_attachment(&peer, &offer_id);
            let out = AttachmentFetchJob { result };
            {
                let mut s = lock_slot(attach_fetch_slot());
                s.result = Some(out);
                s.busy = false;
            }
            wake_ui();
        });
    true
}

pub fn take_attachment_fetch() -> Option<AttachmentFetchJob> {
    lock_slot(attach_fetch_slot()).result.take()
}

// --- Search in the messages -------------------------------------------------

struct SearchSlot {
    busy: bool,
    /// The newest words looked for; a search that runs is not waited for by the ones in between.
    wanted: Option<(String, String, usize)>,
    /// Counted up when nobody wants the results any more.
    round: u64,
    result: Option<(String, Vec<host::FoundMessage>)>,
}

fn search_slot() -> &'static Mutex<SearchSlot> {
    static S: OnceLock<Mutex<SearchSlot>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(SearchSlot { busy: false, wanted: None, round: 0, result: None }))
}

/// Look for `words` in all messages; the chats are read and opened off the UI thread.
pub fn start_search(namespace: String, words: String, limit: usize) {
    {
        let mut s = lock_slot(search_slot());
        s.wanted = Some((namespace, words, limit));
        if s.busy {
            return;
        }
        s.busy = true;
    }
    let started = std::thread::Builder::new().name("ghalbol-search".into()).spawn(|| {
        loop {
            let (round, (namespace, words, limit)) = {
                let mut s = lock_slot(search_slot());
                let Some(wanted) = s.wanted.take() else {
                    s.busy = false;
                    return;
                };
                (s.round, wanted)
            };
            let found = host::search_messages(&namespace, &words, limit).unwrap_or_default();
            {
                let mut s = lock_slot(search_slot());
                if s.round == round {
                    s.result = Some((words, found));
                }
            }
            wake_ui();
        }
    });
    if started.is_err() {
        lock_slot(search_slot()).busy = false;
    }
}

/// The words and what was found for them.
pub fn take_search() -> Option<(String, Vec<host::FoundMessage>)> {
    lock_slot(search_slot()).result.take()
}

pub fn forget_search() {
    let mut s = lock_slot(search_slot());
    s.wanted = None;
    s.result = None;
    s.round += 1;
}
