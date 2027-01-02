//! Face ID and Touch ID: the app password in the Keychain, which gives it out only after iOS has
//! recognised the person. The same functions as `android_biometric` has for Android.
//!
//! The entry is bound to the faces or fingers that iOS knows now and to this iPhone. When they
//! change, iOS drops the entry, and the password is asked for again.

use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAError, LAPolicy};
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::passwords::{
    AccessControlOptions, PasswordOptions, delete_generic_password, generic_password,
    set_generic_password_options,
};
use security_framework_sys::item::kSecUseAuthenticationContext;
use zeroize::Zeroizing;

use crate::android_biometric::NoFingerprint;
use crate::storage::{ANDROID_LIBRARY_NAMESPACE, StorageConfig, base_data_dir};

const USE: &str = "open-with-biometrics";
/// Says for which account the entry is. The Keychain itself would ask for the face to answer that,
/// and it outlives the app, while this file goes with it.
const MARK: &str = "biometric_unlock.v1";
const OFFERED: &str = "biometric_offered.v1";
/// `errSecUserCanceled`
const CLOSED: i32 = -128;
/// `errSecItemNotFound`
const NOT_FOUND: i32 = -25300;
const RECOGNISE: LAPolicy = LAPolicy::DeviceOwnerAuthenticationWithBiometrics;

/// The question that is open, so that a call can close it.
static ASKING: Mutex<Option<Question>> = Mutex::new(None);

struct Question(Retained<LAContext>);
// SAFETY: LAContext may be used from any thread (Apple's documentation of `invalidate` and
// `evaluatePolicy` names no thread).
unsafe impl Send for Question {}

fn text(key: &'static str) -> Retained<NSString> {
    NSString::from_str(&crate::i18n::tc(key))
}

impl Question {
    fn open() -> Retained<LAContext> {
        // SAFETY: no conditions.
        let context = unsafe { LAContext::new() };
        // SAFETY: plain texts.
        unsafe {
            context.setLocalizedReason(&text("biometric_prompt_title"));
            context.setLocalizedFallbackTitle(Some(&text("biometric_use_password")));
        }
        *asking() = Some(Self(context.clone()));
        context
    }
}

fn asking() -> std::sync::MutexGuard<'static, Option<Question>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn stop_asking() {
    if let Some(Question(context)) = asking().take() {
        // SAFETY: a whole object.
        unsafe { context.invalidate() };
    }
}

fn file(name: &str) -> Result<PathBuf, String> {
    base_data_dir(&StorageConfig::new(ANDROID_LIBRARY_NAMESPACE))
        .map(|dir| dir.join(name))
        .map_err(|e| e.to_string())
}

fn there(name: &str) -> bool {
    file(name).is_ok_and(|path| path.exists())
}

fn put(name: &str, text: &str) -> Result<(), String> {
    std::fs::write(file(name)?, text).map_err(|e| format!("{name}: {e}"))
}

fn take_away(name: &str) {
    if let Ok(path) = file(name) {
        let _ = std::fs::remove_file(path);
    }
}

/// Why iOS cannot recognise anybody now, in the language of the phone.
fn problem() -> Option<Retained<NSError>> {
    // SAFETY: no conditions.
    unsafe { LAContext::new().canEvaluatePolicy_error(RECOGNISE) }.err()
}

fn words(error: &NSError) -> NoFingerprint {
    match LAError(error.code()) {
        LAError::UserCancel | LAError::UserFallback | LAError::SystemCancel | LAError::AppCancel
        | LAError::InvalidContext => NoFingerprint::Closed,
        _ => NoFingerprint::Phone(error.localizedDescription().to_string()),
    }
}

pub fn biometric_hardware_available() -> bool {
    problem().is_none()
}

pub fn biometric_unlock_available(namespace: &str) -> bool {
    file(MARK).and_then(|path| std::fs::read_to_string(path).map_err(|e| e.to_string()))
        .is_ok_and(|whose| whose == namespace)
        && biometric_hardware_available()
}

pub fn to_offer(_namespace: &str) -> bool {
    !there(MARK) && !there(OFFERED) && biometric_hardware_available()
}

pub fn note_offered() {
    if let Err(e) = put(OFFERED, "") {
        crate::flow_log::warn("biometric", format!("not noted as offered: {e}"));
    }
}

pub fn forget_offered() {
    take_away(OFFERED);
}

/// The person had chosen it and did not switch it off: it is offered again.
pub fn switched_off_by_itself(namespace: &str) {
    if there(MARK) {
        forget_offered();
    }
    disable_biometric(namespace);
}

pub fn disable_biometric(namespace: &str) {
    take_away(MARK);
    if let Err(e) = delete_generic_password(namespace, USE)
        && e.code() != NOT_FOUND
    {
        crate::flow_log::warn("biometric", format!("entry not removed: {e}"));
    }
}

/// iOS asks for the face at once, so that the person sees that it works before relying on it.
pub fn enable_biometric_after_unlock(namespace: &str, password: &str) -> Result<(), NoFingerprint> {
    let context = Question::open();
    let (tell, answer) = mpsc::channel();
    let answered = RcBlock::new(move |yes: Bool, error: *mut NSError| {
        // SAFETY: iOS gives nil or a whole object for the length of this call.
        let no = unsafe { error.as_ref() }.map(words).unwrap_or(NoFingerprint::Closed);
        let _ = tell.send(if yes.as_bool() { Ok(()) } else { Err(no) });
    });
    // SAFETY: the block may run on any thread; it only sends.
    unsafe {
        context.evaluatePolicy_localizedReason_reply(
            RECOGNISE,
            &text("biometric_prompt_title"),
            &answered,
        );
    }
    let recognised = answer.recv_timeout(Duration::from_secs(120)).unwrap_or(Err(NoFingerprint::Closed));
    stop_asking();
    recognised?;

    let guard = SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly),
        AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
    )
    .map_err(|e| e.to_string())?;
    // An entry in place of an earlier one, whose guard would ask before it changes.
    disable_biometric(namespace);
    let mut entry = PasswordOptions::new_generic_password(namespace, USE);
    entry.set_access_control(guard);
    set_generic_password_options(password.as_bytes(), entry).map_err(|e| e.to_string())?;
    put(MARK, namespace)?;
    Ok(())
}

/// Shows the question of iOS and waits for the answer: not on the thread that draws.
pub fn biometric_unlock_password(namespace: &str) -> Result<Zeroizing<String>, NoFingerprint> {
    let context = Question::open();
    let mut entry = PasswordOptions::new_generic_password(namespace, USE);
    // The crate has no function for this one, and leaves the list open for it.
    #[allow(deprecated)]
    entry.query.push((
        // SAFETY: a constant of the Security framework.
        unsafe { CFString::wrap_under_get_rule(kSecUseAuthenticationContext) },
        // SAFETY: a whole object, which the list keeps. Any object of Objective-C may stand in a
        // list of Core Foundation.
        unsafe { core_foundation::base::CFType::wrap_under_get_rule(Retained::as_ptr(&context).cast()) },
    ));
    let found = generic_password(entry);
    stop_asking();
    match found {
        Ok(password) => {
            let password = String::from_utf8(password).map_err(|_| "bad password utf8".to_string())?;
            Ok(Zeroizing::new(password))
        }
        Err(e) if e.code() == CLOSED => Err(NoFingerprint::Closed),
        Err(e) if e.code() == NOT_FOUND => {
            switched_off_by_itself(namespace);
            Err(NoFingerprint::NeedsPassword)
        }
        Err(e) => {
            crate::flow_log::warn("biometric", format!("no entry: {e}"));
            Err(problem().map_or_else(|| NoFingerprint::Error(e.to_string()), |why| words(&why)))
        }
    }
}
