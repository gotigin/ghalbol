//! Session unlock/lock, keystore, password, and locale.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::keystore_v1::KeystoreV1;
use crate::p2p_runtime::p2p_stop;
use crate::preferences_v1;
use crate::session_runtime::{self, lock_identity, unlock_identity};
use crate::storage::{KeystoreStorageError, keystore_v1_file_exists};

use super::cfg;
use crate::contacts_v1;

/// Install namespace (data directory and desktop id): the app's baked `GHALBOL_APP_ID`
/// (`com.ghalbol` / `com.ghalbol.debug`), else the installed build profile
/// ([`super::install_build_profile`]), else the Cargo profile.
pub fn default_app_namespace() -> String {
    use crate::endpoint_policy::BuildProfile;
    std::env::var("GHALBOL_APP_ID")
        .ok()
        .map(|id| id.trim().to_string())
        .filter(|id| crate::storage::sanitize_namespace(id).is_ok())
        .unwrap_or_else(|| {
            let release = match crate::endpoint_guard::current() {
                Some(profile) => profile == BuildProfile::Production,
                None => !cfg!(debug_assertions),
            };
            if release {
                crate::storage::ANDROID_LIBRARY_NAMESPACE
            } else {
                "com.ghalbol.debug"
            }
            .to_string()
        })
}

/// Ask once per run for notices, if they are not allowed yet: calls and messages need them. True
/// as in [`ask_for_media`].
pub fn ask_for_notices() -> bool {
    #[cfg(target_os = "android")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static ASKED: AtomicBool = AtomicBool::new(false);
        !ASKED.swap(true, Ordering::SeqCst) && crate::incoming_call_android::ask_notices()
    }
    // Apple's systems ask in their own way, and the app does not wait for the answer.
    #[cfg(target_vendor = "apple")]
    crate::apple_notice::ask();
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// What Android does not allow the app, of what the device has. Nothing on other systems.
/// The same bits are in `GhalbolCallActivity.java`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MissingPermissions(i32);

impl MissingPermissions {
    pub const NOTICES: Self = Self(1);
    /// An incoming call on the locked screen; a switch of its own since Android 14.
    pub const LOCK_SCREEN: Self = Self(2);
    pub const MICROPHONE: Self = Self(4);
    pub const CAMERA: Self = Self(8);
    pub const ALL: Self = Self(15);
    /// What reaches a person who is not looking at the app.
    pub const TO_BE_REACHED: Self = Self(3);

    pub fn now() -> Self {
        #[cfg(target_os = "android")]
        {
            Self(crate::incoming_call_android::missing_permissions())
        }
        #[cfg(target_os = "ios")]
        {
            use crate::ios_app::{media_refused, notices_refused};
            [(notices_refused(), Self::NOTICES), (media_refused(true), Self::MICROPHONE), (media_refused(false), Self::CAMERA)]
                .iter()
                .filter(|(refused, _)| *refused)
                .fold(Self(0), |all, (_, one)| Self(all.0 | one.0))
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            Self::default()
        }
    }

    pub fn only(self, of: Self) -> Self {
        Self(self.0 & of.0)
    }

    pub fn has(self, one: Self) -> bool {
        self.0 & one.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The phone's page for the first of them.
    pub fn open_settings(self) {
        #[cfg(target_os = "android")]
        crate::incoming_call_android::open_missing(self.0);
        #[cfg(target_os = "ios")]
        crate::ios_app::open_settings();
    }
}

/// Whether to say now, unasked, that notices or calls over the lock screen are not allowed. True
/// once for each.
pub fn take_missing_notice() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::take_missing_notice()
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Ask for the microphone, the camera or both, if Android has not allowed them yet. True: a
/// question is open, and its answer comes to the app as a permission result.
pub fn ask_for_media(microphone: bool, camera: bool) -> bool {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::ask_media(microphone, camera)
    }
    #[cfg(target_os = "ios")]
    {
        crate::ios_app::ask_media(microphone, camera)
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let _ = (microphone, camera);
        false
    }
}

/// iPhone: true once after each answer to the question of [`ask_for_media`]. Android tells the window.
#[cfg(target_os = "ios")]
pub fn take_media_answer() -> bool {
    crate::ios_app::take_media_answer()
}

/// The phone was told not to give this app the microphone: in a call the other person hears nothing.
pub fn microphone_refused() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::microphone_refused()
    }
    #[cfg(target_os = "ios")]
    {
        crate::ios_app::media_refused(true)
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        false
    }
}

/// The microphone was allowed during a call. The call finds it by itself; the background service
/// has to be told, or the sound stops when another app comes to the front.
pub fn microphone_allowed_in_call() {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::hold_microphone(true);
}

/// The phone's page of settings for this app, for a permission that it no longer asks about.
pub fn open_app_settings() {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::open_app_settings();
    #[cfg(target_os = "ios")]
    crate::ios_app::open_settings();
}

/// Hand this process's Java VM and Activity to native audio, camera, and HTTPS.
/// The Makepad app calls this when it starts, and again when it is opened anew in the same process.
#[cfg(target_os = "android")]
pub fn install_android_context(vm: *mut std::ffi::c_void, activity: *mut std::ffi::c_void) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if vm.is_null() || activity.is_null() {
        return;
    }
    crate::android_app::set(vm, activity);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        set_android_data_folder();
        return;
    }
    unsafe {
        ndk_context::initialize_android_context(vm, activity);
    }
    crate::call_media::set_android_audio_ready();
    crate::rustls_init::ensure_rustls_crypto_provider();
    let vm = unsafe { jni::JavaVM::from_raw(vm.cast()) };
    crate::incoming_call_android::report_earlier_exception(&vm);
    let verifier = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity_ref = unsafe { jni::objects::JObject::from_raw(env, activity as jni::sys::jobject) };
        let context = env.new_local_ref(&activity_ref)?;
        // `activity` is Makepad's global ref. Dropping `activity_ref` would delete it.
        std::mem::forget(activity_ref);
        rustls_platform_verifier::android::init_with_env(env, context)?;
        Ok(())
    });
    if let Err(e) = verifier {
        crate::flow_log::warn("app", format!("certificate check not ready: {e}"));
    }
    set_android_data_folder();
}

/// The same from Java, in a process that has no window. `context`: the application's.
///
/// # Safety
/// Both must be the arguments of a native method that Java is calling now.
#[cfg(target_os = "android")]
pub unsafe fn install_android_context_from_java(env: *mut std::ffi::c_void, context: *mut std::ffi::c_void) {
    if crate::call_media::android_p2p_context_ready() {
        // A window has been here, or is.
        return;
    }
    super::messaging::note_no_window();
    let mut env = unsafe { jni::EnvUnowned::from_raw(env.cast()) };
    let outcome = env.with_env(|env| -> jni::errors::Result<_> {
        let vm = env.get_java_vm()?.get_raw();
        let context = unsafe { jni::objects::JObject::from_raw(env, context.cast()) };
        // Never deleted, like the activities in `android_app`.
        Ok((vm, env.new_global_ref(&context)?.into_raw()))
    });
    match outcome.into_outcome() {
        jni::Outcome::Ok((vm, context)) => install_android_context(vm.cast(), context.cast()),
        _ => crate::flow_log::warn("app", "no context without a window"),
    }
}

/// Until this has worked there is no data folder, and nothing is read, made or offered.
#[cfg(target_os = "android")]
fn set_android_data_folder() {
    if crate::app_paths::has_android_data_directory() {
        return;
    }
    match crate::incoming_call_android::android_files_dir() {
        Ok(dir) => {
            if let Err(e) = crate::flutter_upgrade::copy_old_data(std::path::Path::new(&dir)) {
                crate::flow_log::warn("app", format!("data of the earlier version: {e}"));
            }
            crate::app_paths::configure_android_data_directory(&dir);
        }
        Err(e) => crate::flow_log::warn("Storage", format!("no data folder: {e}")),
    }
}

/// Also true when that can't be told: the password page then says what is wrong.
pub fn keystore_exists(app_namespace: &str) -> bool {
    let cfg = cfg(app_namespace);
    keystore_v1_file_exists(&cfg).unwrap_or_else(|e| {
        // Without a data folder the start has said so already, or is not that far yet.
        if !matches!(e, KeystoreStorageError::NoDataDir) {
            crate::flow_log::warn("Storage", format!("the account can't be read: {e}"));
        }
        true
    })
}

#[derive(Clone, Debug)]
pub struct UnlockedSession {
    pub app_namespace: String,
    pub public_key_hex: String,
    pub identity_wire: String,
}

/// Soft ceiling — Argon2 on multi‑MiB passwords is a local DoS.
const MAX_APP_PASSWORD_BYTES: usize = 1024;
/// Argon2 unlock is expensive; bound guess storms per namespace.
const UNLOCK_MAX_ATTEMPTS: u32 = 8;
const TOO_MANY: &str = "Too many unlock attempts. Try again shortly.";
const UNLOCK_WINDOW: Duration = Duration::from_secs(60);
const UNLOCK_TRACKED_NAMESPACES: usize = 64;

struct UnlockWindow {
    start: Instant,
    hits: u32,
}

fn unlock_rate_mx() -> &'static Mutex<HashMap<String, UnlockWindow>> {
    static M: OnceLock<Mutex<HashMap<String, UnlockWindow>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The password or key was right: earlier wrong tries no longer count.
fn forget_unlock_attempts(app_namespace: &str) {
    if let Ok(mut g) = unlock_rate_mx().lock() {
        g.remove(app_namespace.trim());
    }
}

/// Whether [`allow_unlock_attempt`] would allow one more, without counting it.
fn may_try_to_unlock(app_namespace: &str) -> bool {
    let Ok(g) = unlock_rate_mx().lock() else { return true };
    let used_up = |w: &UnlockWindow| w.hits >= UNLOCK_MAX_ATTEMPTS && w.start.elapsed() < UNLOCK_WINDOW;
    !g.get(app_namespace.trim()).is_some_and(used_up)
}

pub(super) fn allow_unlock_attempt(app_namespace: &str) -> Result<(), String> {
    let key = app_namespace.trim().to_string();
    if key.is_empty() {
        return Err("App namespace is required.".into());
    }
    // Same path-safe rules as storage — reject before allocating rate-limit map slots.
    crate::storage::sanitize_namespace(&key).map_err(|_| {
        "Invalid app namespace.".to_string()
    })?;
    let Ok(mut g) = unlock_rate_mx().lock() else {
        return Ok(());
    };
    let now = Instant::now();
    if g.len() >= UNLOCK_TRACKED_NAMESPACES {
        g.retain(|_, w| now.duration_since(w.start) < UNLOCK_WINDOW);
    }
    if g.len() >= UNLOCK_TRACKED_NAMESPACES && !g.contains_key(&key) {
        return Err(TOO_MANY.into());
    }
    match g.get_mut(&key) {
        Some(w) if now.duration_since(w.start) < UNLOCK_WINDOW => {
            if w.hits >= UNLOCK_MAX_ATTEMPTS {
                return Err(TOO_MANY.into());
            }
            w.hits = w.hits.saturating_add(1);
        }
        _ => {
            g.insert(
                key,
                UnlockWindow {
                    start: now,
                    hits: 1,
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
fn reset_unlock_rate_limits_for_test() {
    if let Ok(mut g) = unlock_rate_mx().lock() {
        g.clear();
    }
}

fn reject_oversized_password(password: &str) -> Result<(), String> {
    if password.len() > MAX_APP_PASSWORD_BYTES {
        return Err("App password is too long.".into());
    }
    Ok(())
}

pub(super) fn require_app_password(password: &str) -> Result<(), String> {
    if password.trim().is_empty() {
        return Err("App password is required.".into());
    }
    reject_oversized_password(password)
}

pub fn unlock(app_namespace: &str, password: &str) -> Result<UnlockedSession, String> {
    require_app_password(password)?;
    allow_unlock_attempt(app_namespace)?;
    let v = unlock_identity(app_namespace, password);
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        let err = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("unlock failed");
        return Err(err.to_string());
    }
    super::keep_google_copy_current(app_namespace);
    forget_aside(app_namespace);
    note_used(app_namespace);
    let public_key_hex = v
        .get("public_key_hex")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let identity_wire = v
        .get("libp2p_peer_id")
        .and_then(|x| x.as_str())
        .unwrap_or(&public_key_hex)
        .to_string();
    Ok(UnlockedSession {
        app_namespace: app_namespace.to_string(),
        public_key_hex,
        identity_wire,
    })
}

pub fn lock() {
    super::forget_lock();
    p2p_stop();
    #[cfg(target_os = "android")]
    crate::android_network::hold_multicast_lock(false);
    lock_identity();
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::cancel_all();
        crate::incoming_call_android::logged_out();
    }
    crate::background::put_off_time_aside();
}

pub fn session_unlocked() -> bool {
    session_runtime::session_unlocked()
}

/// The account that is already open when a window starts. Android can close the window and keep
/// the app running: calls and messages go on, and the new window belongs to them.
pub fn running_session(app_namespace: &str) -> Option<UnlockedSession> {
    let (public_key_hex, identity_wire) = session_runtime::unlocked_keys()?;
    Some(UnlockedSession { app_namespace: app_namespace.to_string(), public_key_hex, identity_wire })
}

pub fn unlock_with_options(
    app_namespace: &str,
    password: &str,
    create_algorithm: Option<&str>,
    import_secret_hex: Option<&str>,
) -> Result<UnlockedSession, String> {
    require_app_password(password)?;
    if keystore_exists(app_namespace) {
        // The password of an account that was put aside brings that one back.
        return unlock(app_namespace, password).or_else(|e| unlock_put_aside(app_namespace, password, e));
    }
    allow_unlock_attempt(app_namespace)?;
    let algorithm = match create_algorithm {
        Some(id) => crate::IdentityAlgorithm::from_wire_id(id)?,
        None => crate::IdentityAlgorithm::Secp256k1,
    };
    let ident = if let Some(secret) = import_secret_hex.map(str::trim).filter(|s| !s.is_empty()) {
        // Put aside on this device: it comes back with its settings.
        if change_account(app_namespace, has_key(secret, algorithm)?)? {
            return unlock_with_private_key(app_namespace, secret, algorithm.wire_id(), password);
        }
        crate::import_identity_from_secret_hex_v1_with_algorithm(
            &cfg(app_namespace),
            password,
            secret,
            algorithm,
        )
        .map_err(|e| e.to_string())?
    } else {
        crate::create_or_unlock_identity_v1_with_algorithm(
            &cfg(app_namespace),
            password,
            Some(algorithm),
        )
        .map_err(|e| e.to_string())?
    };
    install_unlocked(app_namespace, ident)
}

pub fn import_keystore(
    app_namespace: &str,
    password: &str,
    keystore_json: &str,
) -> Result<UnlockedSession, String> {
    require_app_password(password)?;
    allow_unlock_attempt(app_namespace)?;
    let ident = crate::import_keystore_from_json_v1(
        &cfg(app_namespace),
        password,
        keystore_json,
    )
    .map_err(|e| e.to_string())?;
    install_unlocked(app_namespace, ident)
}

pub fn delete_identity(app_namespace: &str, password: &str) -> Result<(), String> {
    require_app_password(password)?;
    unlock(app_namespace, password)?;
    forget_aside(app_namespace);
    let language = ui_locale(app_namespace);
    // While its key and settings can still be read. If the next step fails, the copy can be chosen again.
    super::drop_google_copy(app_namespace);
    crate::delete_stored_identity_v1(&cfg(app_namespace)).map_err(|e| e.to_string())?;
    use_put_aside(app_namespace);
    keep_language(app_namespace, language);
    // Else the next start would bring the deleted identity back.
    crate::flutter_upgrade::delete_old_identity(&cfg(app_namespace)).map_err(|e| e.to_string())?;
    forget_on_device(app_namespace);
    lock();
    Ok(())
}

/// The language was chosen for this device: it outlasts the account whose settings held it. An account
/// that brought one of its own keeps that.
fn keep_language(app_namespace: &str, language: Option<String>) {
    let Some(language) = language.filter(|_| ui_locale(app_namespace).is_none()) else {
        return;
    };
    if let Err(e) = set_ui_locale(app_namespace, &language) {
        crate::flow_log::warn("Storage", format!("the language is not saved: {e}"));
    }
}

/// How many are changing the account of this device. It can have none for a moment then.
static CHANGING: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

struct Changing;

impl Changing {
    fn begin() -> Self {
        *CHANGING.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Self
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        *CHANGING.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

/// The app starts. If accounts were put aside and none is in use, the last of them is again: up to
/// 1.3.0 none took the place of a deleted one, and the app can end while accounts change.
pub fn use_put_aside_at_start(app_namespace: &str) {
    let changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    if *changing > 0 || keystore_exists(app_namespace) {
        return;
    }
    let language = ui_locale(app_namespace);
    use_put_aside(app_namespace);
    keep_language(app_namespace, language);
}

fn use_put_aside(app_namespace: &str) {
    if let Err(e) = crate::storage::use_identity_aside_v1(&cfg(app_namespace)) {
        crate::flow_log::warn("Storage", format!("the account put aside is not back: {e}"));
    }
}

/// Start anew without the password: `open` makes or opens another account. The one of this device
/// stays in the data folder, locked as it was, under another name; if `open` fails, it keeps its place.
/// Its chats and contacts have names of their own, so a new account leaves them be.
pub fn start_over(
    app_namespace: &str,
    open: impl FnOnce() -> Result<UnlockedSession, String>,
) -> Result<UnlockedSession, String> {
    let _changing = Changing::begin();
    let cfg = cfg(app_namespace);
    let language = ui_locale(app_namespace);
    let owner = crate::load_keystore_v1(&cfg).ok().flatten().map(|k| k.keystore.identity_public_key);
    let ask = super::ask_password(app_namespace);
    lock();
    crate::storage::put_identity_aside_v1(&cfg).map_err(|e| e.to_string())?;
    let session = match open() {
        Ok(session) => session,
        Err(e) => {
            crate::storage::bring_identity_back_v1(&cfg).map_err(|e| e.to_string())?;
            return Err(e);
        }
    };
    keep_language(app_namespace, language);
    // Else the next start could bring the old identity back.
    crate::flutter_upgrade::delete_old_identity(&cfg).map_err(|e| e.to_string())?;
    forget_on_device(app_namespace);
    // The same account, from its file: how often this device asks was the person's choice.
    let same = crate::session_runtime::unlocked_identity_clone().is_ok_and(|id| owner.as_deref() == Some(id.public_key_bytes()));
    if same && ask != super::AskPassword::Start
        && let Err(e) = super::set_ask_password(app_namespace, ask)
    {
        crate::flow_log::warn("Storage", format!("how often to ask is not kept: {e}"));
    }
    Ok(session)
}

/// The account of this device is deleted or put aside: neither the fingerprint nor a kept key opens it.
fn forget_on_device(app_namespace: &str) {
    crate::android_biometric::on_identity_removed(app_namespace);
    crate::kept_open::forget(&cfg(app_namespace), app_namespace);
}

/// Whether a keystore belongs to this private key.
fn has_key(secret_hex: &str, algorithm: crate::IdentityAlgorithm) -> Result<impl Fn(&KeystoreV1) -> bool, String> {
    let secret = crate::keystore_v1::parse_secret_bytes_for_algorithm(algorithm, secret_hex).map_err(|e| e.to_string())?;
    let id = crate::keystore_v1::identity_from_secret(algorithm, &secret).map_err(|e| e.to_string())?;
    Ok(move |k: &KeystoreV1| k.identity_public_key == id.public_key_bytes())
}

/// Put the account of this device aside for one that was put aside earlier and that `opens` accepts.
fn change_account(app_namespace: &str, opens: impl Fn(&KeystoreV1) -> bool) -> Result<bool, String> {
    let _changing = Changing::begin();
    let changed = crate::storage::change_to_identity_aside_v1(&cfg(app_namespace), opens).map_err(|e| e.to_string())?;
    if changed {
        lock();
        forget_on_device(app_namespace);
    }
    Ok(changed)
}

/// After `password` failed with `error`: open the account that was put aside, or came back from the
/// Google backup and was left there, and has this password.
/// `error` comes back if there is none.
pub fn unlock_put_aside(app_namespace: &str, password: &str, error: String) -> Result<UnlockedSession, String> {
    let opens = |k: &KeystoreV1| crate::keystore_v1::unlock_keystore_v1(password, k).is_ok();
    if error == TOO_MANY {
        return Err(error);
    }
    if change_account(app_namespace, opens)? {
        return unlock(app_namespace, password);
    }
    super::open_found_instead(app_namespace, password).unwrap_or(Err(error))
}

/// An account of this device: the usual one, one that was put aside, or one from the Google backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountHere {
    pub public_key_hex: String,
    /// Empty if its owner chose none.
    pub name: String,
    pub contacts: usize,
    pub used_at_ms: i64,
}

/// Whether there is another account on this device than the usual one, whatever its password.
pub fn other_account_here(app_namespace: &str) -> bool {
    keystore_exists(app_namespace)
        && (crate::storage::has_identity_aside_v1(&cfg(app_namespace)) || super::found_is_left(app_namespace))
}

fn account_here(
    cfg: &crate::StorageConfig,
    ident: &crate::DecryptedIdentity,
    preferences: &std::path::Path,
    used_at_ms: i64,
) -> AccountHere {
    AccountHere {
        public_key_hex: ident.public_key_hex(),
        name: preferences_v1::display_name_in(preferences, ident).unwrap_or_default(),
        contacts: crate::contacts_v1::count_for(cfg, ident),
        used_at_ms,
    }
}

/// The accounts besides the usual one that `password` opens, the one used last first, after the
/// usual one failed with `error`.
pub fn other_accounts_with_password(app_namespace: &str, password: &str, error: &str) -> Vec<AccountHere> {
    if error == TOO_MANY {
        return Vec::new();
    }
    let cfg = cfg(app_namespace);
    let aside = crate::storage::identities_aside_with_password_v1(&cfg, password).unwrap_or_default();
    let mut others: Vec<_> = aside.iter().map(|a| account_here(&cfg, &a.identity, &a.preferences, a.at_ms)).collect();
    if let Some(found) = super::found_with_password(app_namespace, password)
        && others.iter().all(|a| a.public_key_hex != found.public_key_hex)
    {
        others.push(found);
    }
    others
}

/// The accounts that `password` opens, the usual one first. Empty if it opens no other than that.
pub fn accounts_with_password(app_namespace: &str, password: &str) -> Vec<AccountHere> {
    if require_app_password(password).is_err() || !may_try_to_unlock(app_namespace) {
        return Vec::new();
    }
    let cfg = cfg(app_namespace);
    let mut all = other_accounts_with_password(app_namespace, password, "");
    if all.is_empty() {
        return all;
    }
    let here = crate::load_keystore_v1(&cfg)
        .ok()
        .flatten()
        .and_then(|stored| crate::keystore_v1::unlock_keystore_v1(password, &stored.keystore).ok())
        .zip(preferences_v1::preferences_v1_path(&cfg).ok())
        .map(|(ident, prefs)| account_here(&cfg, &ident, &prefs, crate::storage::identity_used_at_v1(&cfg).unwrap_or(0)));
    if let Some(here) = here {
        all.retain(|a| a.public_key_hex != here.public_key_hex);
        all.insert(0, here);
    }
    all
}

/// Open one of [`accounts_with_password`].
pub fn unlock_chosen(app_namespace: &str, password: &str, public_key_hex: &str) -> Result<UnlockedSession, String> {
    require_app_password(password)?;
    let chosen = |k: &KeystoreV1| hex::encode(&k.identity_public_key) == public_key_hex;
    let opens = |k: &KeystoreV1| chosen(k) && crate::keystore_v1::unlock_keystore_v1(password, k).is_ok();
    let here = crate::load_keystore_v1(&cfg(app_namespace)).ok().flatten();
    if here.is_some_and(|stored| chosen(&stored.keystore)) || change_account(app_namespace, opens)? {
        return unlock(app_namespace, password);
    }
    super::open_found_instead(app_namespace, password).unwrap_or_else(|| unlock(app_namespace, password))
}

/// The account of this device is in use now: [`AccountHere::used_at_ms`].
pub fn note_used(app_namespace: &str) {
    if let Err(e) = crate::storage::note_identity_used_v1(&cfg(app_namespace)) {
        crate::flow_log::warn("Storage", format!("when the account was used is not noted: {e}"));
    }
}

/// The open account is in use: what was put aside of it has done its work.
fn forget_aside(app_namespace: &str) {
    let done = session_runtime::unlocked_identity_clone().map_err(str::to_string).and_then(|id| {
        crate::storage::forget_identity_aside_v1(&cfg(app_namespace), id.public_key_bytes()).map_err(|e| e.to_string())
    });
    if let Err(e) = done {
        crate::flow_log::warn("Storage", format!("account put aside not removed: {e}"));
    }
}

/// Display name embedded in invitations (`global_alias`). Empty clears.
pub fn local_display_name(app_namespace: &str) -> String {
    preferences_v1::local_display_name_get(&cfg(app_namespace))
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn set_local_display_name(app_namespace: &str, name: &str) -> Result<(), String> {
    preferences_v1::local_display_name_set(&cfg(app_namespace), name).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn contacts_version() -> u64 {
    contacts_v1::contacts_change_version()
}

/// The app came to the front: remember which chat's notice was tapped, or what another app shared.
pub fn note_why_in_front() {
    #[cfg(target_os = "android")]
    {
        crate::incoming_call_android::read_tapped_chat();
        crate::incoming_call_android::read_shared();
    }
}

/// What a tap on a notice opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tapped {
    /// The chat with this contact.
    Chat(String),
    /// The list of chats: notices of several people, or of somebody this account doesn't know.
    Chats,
}

/// What the tapped notice opens, once. Ask when the app is unlocked.
pub fn take_tapped_notice(app_namespace: &str) -> Option<Tapped> {
    let chat = crate::message_notify::take_tapped_chat()?;
    // Another app can start this one with any text, and the notice can be of another account.
    let known = contacts_v1::find_by_public_key(app_namespace, &chat);
    let known = known.ok().flatten().filter(|c| !c.is_blocked);
    Some(known.map_or(Tapped::Chats, |c| Tapped::Chat(c.public_key_hex)))
}

/// Invitation link that the running app was opened with: Android's view intent, once per distinct
/// link; on a computer the link that a second copy was started with.
pub fn take_view_invite() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        let url = crate::incoming_call_android::view_intent_url()?;
        let url = url.trim().to_string();
        if url.is_empty() {
            return None;
        }
        use std::sync::Mutex;
        static SEEN: Mutex<String> = Mutex::new(String::new());
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if *seen == url {
            return None;
        }
        *seen = url.clone();
        return Some(url);
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        crate::one_copy::take_link()
    }
    #[cfg(target_os = "ios")]
    {
        crate::ios_app::take_link()
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Ask Google Play for the invitation that the app was installed from. Only somebody without an
/// account is new; the answer is there long before an account is made.
pub fn ask_install_invite(app_namespace: &str) {
    #[cfg(target_os = "android")]
    if !keystore_exists(app_namespace) {
        crate::incoming_call_android::ask_install_referrer();
    }
    #[cfg(not(target_os = "android"))]
    let _ = app_namespace;
}

/// The invitation that the app was installed from, once, if [`ask_install_invite`] found one.
pub fn take_install_invite() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        static TAKEN: std::sync::Once = std::sync::Once::new();
        let mut invite = None;
        TAKEN.call_once(|| {
            let referrer = crate::incoming_call_android::install_referrer();
            invite = crate::connect_invite_v1::invite_from_referrer(&referrer);
        });
        invite
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// iPhone, before the app starts: how to open the account when a wake-up signal comes and it is
/// closed. True if it is open then.
#[cfg(target_os = "ios")]
pub fn when_woken(open_account: fn() -> bool) {
    crate::ios_wake::at_start(open_account);
}

/// Desktop, before anything else: false when this account is open in a running copy already.
/// That copy came to the front and has `link`, so this one must end.
pub fn is_first_copy(app_namespace: &str, link: Option<&str>) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        crate::one_copy::is_first(app_namespace, link)
    }
    // iOS never starts a second one. It may start this one for a call, without a window.
    #[cfg(target_os = "ios")]
    {
        crate::ios_app::hear_links();
        crate::ios_app::keep_out_of_backups(app_namespace);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (app_namespace, link);
        true
    }
}

/// The app is ending: a copy started now waits for that and then opens itself.
pub fn leave_to_next_copy() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    crate::one_copy::closing();
}

/// No password or private key field is on screen any more. Android keeps the last text field's
/// settings after the keyboard is gone, so it has to be told.
pub fn leave_secret_fields() {
    #[cfg(target_os = "android")]
    if let Err(e) = crate::android_biometric::leave_secret_fields() {
        crate::flow_log::warn("Storage", format!("password field not left: {e}"));
    }
}

/// Identity algorithm of the unlocked session (`secp256k1`, `ed25519`, …).
pub fn unlocked_algorithm() -> Option<String> {
    crate::session_runtime::unlocked_identity_clone()
        .ok()
        .map(|id| id.algorithm().wire_id().to_string())
}

pub fn reveal_secret(app_namespace: &str, password: &str) -> Result<String, String> {
    require_app_password(password)?;
    allow_unlock_attempt(app_namespace)?;
    let (hex, algo) = crate::reveal_secret_key_hex_v1(&cfg(app_namespace), password)
        .map_err(|e| e.to_string())?;
    forget_unlock_attempts(app_namespace);
    Ok(crate::key_text::write(&hex, algo))
}

/// A private key for the clipboard, marked so that Android shows it nowhere.
#[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
pub fn copy_secret(text: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return crate::android_clipboard::copy_secret(text);
    #[cfg(target_os = "ios")]
    return crate::ios_app::copy_secret(text);
    #[cfg(target_os = "macos")]
    return crate::mac_app::copy_secret(text);
}

/// Block the open account for good, everywhere. Takes effect here at once; [`own_account_block`]
/// says when the servers have it.
pub fn block_open_account(app_namespace: &str, password: &str) -> Result<(), String> {
    require_app_password(password)?;
    allow_unlock_attempt(app_namespace)?;
    crate::reveal_secret_key_hex_v1(&cfg(app_namespace), password).map_err(|e| e.to_string())?;
    forget_unlock_attempts(app_namespace);
    crate::account_block::block_open_account(app_namespace)?;
    let _ = super::end_call();
    Ok(())
}

/// Block an account of which there is only the private key. Waits for the servers.
pub fn block_account_with_key(app_namespace: &str, secret_hex: &str, algorithm: &str) -> Result<(), String> {
    let algorithm = crate::IdentityAlgorithm::from_wire_id(algorithm)?;
    let secret = crate::keystore_v1::parse_secret_bytes_for_algorithm(algorithm, secret_hex).map_err(|e| e.to_string())?;
    let ident = crate::keystore_v1::identity_from_secret(algorithm, &secret).map_err(|e| e.to_string())?;
    // No account may be open yet, and so no network.
    crate::host::messaging::set_servers(app_namespace);
    crate::account_block::block_with_key(&ident)
}

pub fn own_account_block(app_namespace: &str) -> Option<crate::account_block::OwnBlock> {
    crate::account_block::own_block(app_namespace)
}

pub fn export_keystore(app_namespace: &str) -> Result<String, String> {
    crate::export_keystore_json_v1(&cfg(app_namespace)).map_err(|e| e.to_string())
}

pub fn change_password(
    app_namespace: &str,
    old_password: &str,
    new_password: &str,
) -> Result<(), String> {
    require_app_password(old_password)?;
    require_app_password(new_password)?;
    allow_unlock_attempt(app_namespace)?;
    let ident = crate::change_password_v1(
        &cfg(app_namespace),
        old_password,
        new_password,
    )
    .map_err(|e| e.to_string())?;
    crate::android_biometric::on_password_changed(app_namespace);
    install_unlocked(app_namespace, ident)?;
    super::account_copy::relock_google_copy(app_namespace);
    Ok(())
}

/// The password was changed, but nobody was told: the app was stopped right after it.
pub fn password_change_untold(app_namespace: &str) -> bool {
    crate::storage::password_change_untold_v1(&cfg(app_namespace)).unwrap_or(false)
}

/// The person knows that the password is changed.
pub fn password_change_told(app_namespace: &str) {
    if let Err(e) = preferences_v1::untold_lock_set(&cfg(app_namespace), None) {
        crate::flow_log::warn("Storage", format!("the message about the password stays: {e}"));
    }
}

pub use crate::android_biometric::NoFingerprint;

pub fn biometric_unlock_available(app_namespace: &str) -> bool {
    crate::android_biometric::biometric_unlock_available(app_namespace)
}

pub fn biometric_unlock_supported() -> bool {
    crate::android_biometric::biometric_hardware_available()
}

/// The app should offer the fingerprint now: this phone has one, and it was not offered before.
pub fn fingerprint_to_offer(app_namespace: &str) -> bool {
    crate::android_biometric::to_offer(app_namespace)
}

/// It is on the screen, or was chosen in Settings: the app does not come back with it.
pub fn note_fingerprint_offered() {
    crate::android_biometric::note_offered();
}

/// Close the phone's question for the fingerprint, if it is open.
pub fn stop_asking_fingerprint() {
    crate::android_biometric::stop_asking();
}

/// Waits until the person has answered the phone: not on the thread that draws.
pub fn enable_biometric_unlock(app_namespace: &str, password: &str) -> Result<(), NoFingerprint> {
    require_app_password(password)?;
    allow_unlock_attempt(app_namespace)?;
    crate::reveal_secret_key_hex_v1(&cfg(app_namespace), password).map_err(|e| e.to_string())?;
    forget_unlock_attempts(app_namespace);
    crate::android_biometric::enable_biometric_after_unlock(app_namespace, password)
}

pub fn disable_biometric_unlock(app_namespace: &str) {
    crate::android_biometric::disable_biometric(app_namespace);
}

pub fn unlock_with_biometric(app_namespace: &str) -> Result<UnlockedSession, NoFingerprint> {
    if !biometric_unlock_available(app_namespace) {
        return Err(NoFingerprint::NeedsPassword);
    }
    let password = crate::android_biometric::biometric_unlock_password(app_namespace)?;
    Ok(unlock(app_namespace, &password)?)
}

/// For somebody who forgot the password and still opens the app with the fingerprint or face: the
/// phone asks for that again, and the password comes back.
pub fn password_by_fingerprint(app_namespace: &str) -> Result<zeroize::Zeroizing<String>, NoFingerprint> {
    crate::android_biometric::biometric_unlock_password(app_namespace)
}

/// The fingerprint or face in place of the password, for a locked app whose account is still open.
pub fn relock_with_biometric(app_namespace: &str) -> Result<(), NoFingerprint> {
    if !biometric_unlock_available(app_namespace) {
        return Err(NoFingerprint::NeedsPassword);
    }
    let password = crate::android_biometric::biometric_unlock_password(app_namespace)?;
    reveal_secret(app_namespace, &password)?;
    Ok(())
}

#[cfg(test)]
mod password_gate_tests {
    use super::{MAX_APP_PASSWORD_BYTES, require_app_password, reject_oversized_password};

    #[test]
    fn rejects_oversized_app_password() {
        let huge = "x".repeat(MAX_APP_PASSWORD_BYTES + 1);
        assert!(reject_oversized_password(&huge)
            .unwrap_err()
            .contains("too long"));
        assert!(reject_oversized_password("ok").is_ok());
    }

    #[test]
    fn require_app_password_rejects_blank() {
        assert!(require_app_password("").unwrap_err().contains("required"));
        assert!(require_app_password("  \t").unwrap_err().contains("required"));
        assert!(require_app_password("ok").is_ok());
    }

    #[test]
    fn unlock_attempt_rate_limit_trips_then_resets_on_clear() {
        use super::{
            UNLOCK_MAX_ATTEMPTS, allow_unlock_attempt, reset_unlock_rate_limits_for_test,
        };
        reset_unlock_rate_limits_for_test();
        let ns = "dev.unlock.rate.limit";
        for _ in 0..UNLOCK_MAX_ATTEMPTS {
            assert!(allow_unlock_attempt(ns).is_ok());
        }
        assert!(
            allow_unlock_attempt(ns)
                .unwrap_err()
                .contains("Too many unlock attempts")
        );
        reset_unlock_rate_limits_for_test();
        assert!(allow_unlock_attempt(ns).is_ok());
    }

    #[test]
    fn unlock_attempt_rejects_unsafe_namespace() {
        use super::allow_unlock_attempt;
        assert!(allow_unlock_attempt("../escape").unwrap_err().contains("Invalid"));
        assert!(allow_unlock_attempt(&"a".repeat(201))
            .unwrap_err()
            .contains("Invalid"));
        assert!(allow_unlock_attempt("has space").is_err());
    }
}

/// Algorithm of the identity on this device, readable before unlock, so that an owner who enters
/// the private key does not have to remember it.
pub fn stored_algorithm(app_namespace: &str) -> Option<String> {
    let stored = crate::load_keystore_v1(&cfg(app_namespace)).ok()??;
    let id = stored.keystore.identity_algorithm.unwrap_or_default();
    let algorithm = if id.is_empty() {
        crate::IdentityAlgorithm::Secp256k1
    } else {
        crate::IdentityAlgorithm::from_wire_id(&id).ok()?
    };
    Some(algorithm.wire_id().to_string())
}

/// Forgotten app password: the private key and its algorithm open the identity on this device and
/// everything saved with it. `new_password` replaces the forgotten one. Attempts are not counted:
/// a private key cannot be guessed.
pub fn unlock_with_private_key(
    app_namespace: &str,
    secret_key_hex: &str,
    algorithm: &str,
    new_password: &str,
) -> Result<UnlockedSession, String> {
    require_app_password(new_password)?;
    let algorithm = crate::IdentityAlgorithm::from_wire_id(algorithm)?;
    let belongs = has_key(secret_key_hex, algorithm)?;
    let here = crate::storage::load_keystore_v1(&cfg(app_namespace)).ok().flatten();
    if here.is_some_and(|stored| !belongs(&stored.keystore))
        && !change_account(app_namespace, belongs)?
        && let Some(opened) = super::open_found_with_key(app_namespace, secret_key_hex, algorithm, new_password)
    {
        return opened;
    }
    let ident = crate::reset_password_with_secret_hex_v1(
        &cfg(app_namespace),
        secret_key_hex,
        algorithm,
        new_password,
    )
    .map_err(|e| e.to_string())?;
    crate::android_biometric::on_password_changed(app_namespace);
    install_unlocked(app_namespace, ident)
}

pub(super) fn install_unlocked(
    app_namespace: &str,
    ident: crate::DecryptedIdentity,
) -> Result<UnlockedSession, String> {
    forget_unlock_attempts(app_namespace);
    let public_key_hex = ident.public_key_hex();
    let identity_wire = ident.identity_wire();
    crate::session_runtime::install_unlocked_identity(ident).map_err(|e| e.to_string())?;
    crate::set_p2p_handler_context(app_namespace);
    crate::local_upgrade::after_unlock(app_namespace);
    crate::delivery_runtime::delivery_start();
    super::keep_google_copy_current(app_namespace);
    forget_aside(app_namespace);
    note_used(app_namespace);
    Ok(UnlockedSession {
        app_namespace: app_namespace.to_string(),
        public_key_hex,
        identity_wire,
    })
}

/// "Hide my address" in settings: every call goes through the bridge.
pub fn hide_address(app_namespace: &str) -> bool {
    crate::address_privacy::hidden_from_everyone(Some(app_namespace))
}

pub fn set_hide_address(app_namespace: &str, hide: bool) -> Result<(), String> {
    preferences_v1::hide_address_set(&cfg(app_namespace), hide).map_err(|e| e.to_string())
}

/// "Say what is happening" in settings, for calls that we make. Also tells the call engine.
pub fn call_voice(app_namespace: &str) -> bool {
    let on = preferences_v1::call_voice_get(&cfg(app_namespace)).unwrap_or(true);
    crate::call_voice::set_on(on);
    on
}

pub fn set_call_voice(app_namespace: &str, on: bool) -> Result<(), String> {
    preferences_v1::call_voice_set(&cfg(app_namespace), on).map_err(|e| e.to_string())?;
    crate::call_voice::set_on(on);
    Ok(())
}

/// "Download new versions by itself" in settings, where [`crate::self_update::has_switch`].
pub fn updates_by_themselves(app_namespace: &str) -> bool {
    preferences_v1::updates_by_themselves_get(&cfg(app_namespace)).unwrap_or(true)
}

pub fn set_updates_by_themselves(app_namespace: &str, on: bool) -> Result<(), String> {
    preferences_v1::updates_by_themselves_set(&cfg(app_namespace), on).map_err(|e| e.to_string())
}

/// Width of the chat list beside an open room, if the person has set one.
pub fn chat_list_width(app_namespace: &str) -> Option<f64> {
    preferences_v1::chat_list_width_get(&cfg(app_namespace)).ok().flatten()
}

/// `None` goes back to the usual width.
pub fn set_chat_list_width(app_namespace: &str, width: Option<f64>) -> Result<(), String> {
    preferences_v1::chat_list_width_set(&cfg(app_namespace), width).map_err(|e| e.to_string())
}

pub fn ui_locale(app_namespace: &str) -> Option<String> {
    preferences_v1::ui_locale_get(&cfg(app_namespace)).ok().flatten()
}

pub fn set_ui_locale(app_namespace: &str, locale: &str) -> Result<(), String> {
    preferences_v1::ui_locale_set(&cfg(app_namespace), locale).map_err(|e| e.to_string())
}

