//! Android Keystore + BiometricPrompt wrapping for optional app-password unlock.
//!
//! Password bytes are encrypted with an AES-GCM key in Android Keystore that requires
//! recent biometric auth. Ciphertext lives under the app files dir (`biometric_unlock.v1`).

#[cfg(not(target_os = "ios"))]
use zeroize::Zeroizing;

/// Why the phone gave no fingerprint or face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoFingerprint {
    /// The person closed the phone's question, or a call did.
    Closed,
    /// It does not open the app any more, because the fingerprints of the phone changed. Only the
    /// password does; after that the app offers the fingerprint again.
    NeedsPassword,
    /// What the phone says, in the phone's language ("Too many attempts. Try again later.").
    Phone(String),
    /// An error of ours.
    Error(String),
}

impl From<String> for NoFingerprint {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

/// `GhalbolBiometricHelper.lastProblem`.
#[cfg(any(target_os = "android", test))]
fn no_fingerprint(problem: &str) -> NoFingerprint {
    match problem.trim() {
        "" => NoFingerprint::Closed,
        "key gone" => NoFingerprint::NeedsPassword,
        error if error == "ask again" || error.starts_with("error: ") => {
            NoFingerprint::Error(format!("biometric {error}"))
        }
        said => NoFingerprint::Phone(said.to_string()),
    }
}

#[cfg(target_os = "android")]
use serde::{Deserialize, Serialize};

#[cfg(target_os = "android")]
const VAULT_FILE: &str = "biometric_unlock.v1";
#[cfg(target_os = "android")]
const WRAP_VERSION: u32 = 1;
/// There once the app has offered the fingerprint. It belongs to this device, so it is not among
/// the settings that go into a copy of the account.
#[cfg(target_os = "android")]
const OFFERED_FILE: &str = "biometric_offered.v1";

#[cfg(target_os = "android")]
#[derive(Serialize, Deserialize)]
struct VaultV1 {
    v: u32,
    ns: String,
    iv: String,
    ct: String,
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;
    use crate::incoming_call_android::app_class;
    use jni::objects::{JByteArray, JObject, JString, JValue};
    use jni::{JavaVM, jni_sig, jni_str};

    fn with_activity<F, T>(f: F) -> Result<T, String>
    where
        F: for<'local> FnOnce(
            &mut jni::Env<'local>,
            &JObject<'local>,
        ) -> Result<T, jni::errors::Error>,
    {
        if !crate::call_media::android_p2p_context_ready() {
            return Err("android context is not installed".into());
        }
        let ctx = crate::android_app::current();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        vm.attach_current_thread(|env| {
            let activity = unsafe {
                JObject::from_raw(env, ctx.context() as jni::sys::jobject)
            };
            let local = env.new_local_ref(&activity)?;
            std::mem::forget(activity);
            f(env, &local)
        })
        .map_err(|e| e.to_string())
    }

    fn read_jbytes(env: &mut jni::Env<'_>, obj: JObject<'_>) -> Result<Vec<u8>, jni::errors::Error> {
        let arr = JByteArray::cast_local(env, obj)?;
        let len = arr.len(env)? as usize;
        let mut buf = vec![0i8; len];
        arr.get_region(env, 0, &mut buf)?;
        Ok(buf.into_iter().map(|b| b as u8).collect())
    }

    pub fn touches_lost() -> Result<i32, String> {
        with_activity(|env, activity| {
            let lost = env
                .call_method(activity, jni_str!("touchesLost"), jni_sig!("()I"), &[])
                .and_then(|lost| lost.i());
            if lost.is_err() {
                env.exception_clear();
            }
            lost
        })
    }

    pub fn secret_shown(shown: bool) -> Result<(), String> {
        with_activity(|env, activity| {
            let told = env.call_method(activity, jni_str!("secretShown"), jni_sig!("(Z)V"), &[jni::JValue::Bool(shown)]);
            if told.is_err() {
                env.exception_clear();
            }
            told.map(|_| ())
        })
    }

    /// The person closed the window, or swiped it away. Otherwise Android closed it, and makes the next
    /// one at once or when the person comes back.
    pub fn activity_finishing() -> Result<bool, String> {
        with_activity(|env, activity| {
            let finishing = env
                .call_method(activity, jni_str!("isFinishing"), jni_sig!("()Z"), &[])
                .and_then(|finishing| finishing.z());
            if finishing.is_err() {
                env.exception_clear();
            }
            finishing
        })
    }

    pub fn leave_secret_fields() -> Result<(), String> {
        with_activity(|env, activity| {
            let left =
                env.call_method(activity, jni_str!("leaveSecretField"), jni_sig!("()V"), &[]);
            // A Java error left pending would stop the app at its next call.
            if left.is_err() {
                env.exception_clear();
            }
            left.map(|_| ())
        })
    }

    pub fn biometric_hardware_available() -> Result<bool, String> {
        with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let avail = env
                .call_static_method(
                    &helper,
                    jni_str!("isBiometricAvailable"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(activity)],
                )?
                .z()?;
            Ok(avail)
        })
    }

    pub fn keystore_key_present(namespace: &str) -> Result<bool, String> {
        let ns = namespace.to_string();
        with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let jns = env.new_string(&ns)?;
            let present = env
                .call_static_method(
                    &helper,
                    jni_str!("hasKey"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
                    &[JValue::Object(activity), JValue::Object(&jns)],
                )?
                .z()?;
            Ok(present)
        })
    }

    pub fn delete_keystore_key(namespace: &str) -> Result<(), String> {
        let ns = namespace.to_string();
        with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let jns = env.new_string(&ns)?;
            env.call_static_method(
                &helper,
                jni_str!("deleteKey"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
                &[JValue::Object(activity), JValue::Object(&jns)],
            )?;
            Ok(())
        })
    }

    /// Why the last question to the phone gave nothing.
    fn last_problem(detail: &str) -> NoFingerprint {
        crate::flow_log::warn("biometric", detail);
        let said = with_activity(|env, activity| {
            env.exception_clear();
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let said = env
                .call_static_method(
                    &helper,
                    jni_str!("lastProblem"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let said = JString::cast_local(env, said)?;
            said.try_to_string(env)
        });
        no_fingerprint(&said.unwrap_or_default())
    }

    /// Close the phone's question, if it is open.
    pub fn stop_asking() {
        let _ = with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            env.call_static_method(&helper, jni_str!("stopAsking"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }

    fn offered_path() -> Result<std::path::PathBuf, String> {
        Ok(vault_path()?.with_file_name(OFFERED_FILE))
    }

    /// Worth offering: the phone has a fingerprint set up, it does not open the app yet, and the
    /// app has not offered it before.
    pub fn to_offer(namespace: &str) -> bool {
        let (Ok(vault), Ok(offered)) = (vault_path(), offered_path()) else {
            return false;
        };
        // Its key went with the phone's screen lock: like never switched on.
        if vault.exists() && !keystore_key_present(namespace).unwrap_or(true) {
            switched_off_by_itself(namespace);
        }
        !vault.exists() && !offered.exists() && biometric_hardware_available().unwrap_or(false)
    }

    pub fn note_offered() {
        if let Err(e) = offered_path().and_then(|p| std::fs::write(p, b"").map_err(|e| e.to_string())) {
            crate::flow_log::warn("biometric", format!("not noted as offered: {e}"));
        }
    }

    /// The person had chosen the fingerprint and did not switch it off: it is offered again.
    pub fn switched_off_by_itself(namespace: &str) {
        if vault_path().is_ok_and(|vault| vault.exists()) {
            forget_offered();
        }
        disable_biometric(namespace);
    }

    pub fn forget_offered() {
        if let Ok(path) = offered_path() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn wrap_password(namespace: &str, password: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
        let ns = namespace.to_string();
        let pwd = password.to_vec();
        with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let jns = env.new_string(&ns)?;
            let jpwd = env.byte_array_from_slice(&pwd)?;
            let packed = env
                .call_static_method(
                    &helper,
                    jni_str!("enableWrap"),
                    jni_sig!("(Landroid/app/Activity;Ljava/lang/String;[B)[B"),
                    &[
                        JValue::Object(activity),
                        JValue::Object(&jns),
                        JValue::Object(&jpwd),
                    ],
                )?
                .l()?;
            if packed.is_null() {
                return Err(jni::errors::Error::NullPtr("enableWrap returned null"));
            }
            let out = read_jbytes(env, packed)?;
            if out.len() < 13 {
                return Err(jni::errors::Error::ParseFailed("bad wrap blob".into()));
            }
            let iv_len = out[0] as usize;
            if iv_len + 1 >= out.len() {
                return Err(jni::errors::Error::ParseFailed("bad iv length".into()));
            }
            let iv = out[1..1 + iv_len].to_vec();
            let ct = out[1 + iv_len..].to_vec();
            Ok((iv, ct))
        })
    }

    fn unwrap_password(namespace: &str, iv: &[u8], ct: &[u8]) -> Result<Vec<u8>, String> {
        let ns = namespace.to_string();
        with_activity(|env, activity| {
            let helper = app_class(env, activity, "GhalbolBiometricHelper")?;
            let jns = env.new_string(&ns)?;
            let jiv = env.byte_array_from_slice(iv)?;
            let jct = env.byte_array_from_slice(ct)?;
            let jpwd = env
                .call_static_method(
                    &helper,
                    jni_str!("unlockUnwrap"),
                    jni_sig!("(Landroid/app/Activity;Ljava/lang/String;[B[B)[B"),
                    &[
                        JValue::Object(activity),
                        JValue::Object(&jns),
                        JValue::Object(&jiv),
                        JValue::Object(&jct),
                    ],
                )?
                .l()?;
            if jpwd.is_null() {
                return Err(jni::errors::Error::NullPtr("unlockUnwrap returned null"));
            }
            read_jbytes(env, jpwd)
        })
    }

    pub fn vault_path() -> Result<std::path::PathBuf, String> {
        let dir = crate::incoming_call_android::android_files_dir()?;
        Ok(std::path::PathBuf::from(dir).join(VAULT_FILE))
    }

    fn read_vault(namespace: &str) -> Result<VaultV1, String> {
        let path = vault_path()?;
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("read vault: {e}"))?;
        let vault: VaultV1 =
            serde_json::from_str(&raw).map_err(|e| format!("parse vault: {e}"))?;
        if vault.v != WRAP_VERSION || vault.ns != namespace {
            return Err("biometric vault mismatch".into());
        }
        Ok(vault)
    }

    fn write_vault(namespace: &str, iv: &[u8], ct: &[u8]) -> Result<(), String> {
        let vault = VaultV1 {
            v: WRAP_VERSION,
            ns: namespace.to_string(),
            iv: base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                iv,
            ),
            ct: base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                ct,
            ),
        };
        let json = serde_json::to_string(&vault).map_err(|e| e.to_string())?;
        let path = vault_path()?;
        let tmp = path.with_extension("v1.tmp");
        std::fs::write(&tmp, json.as_bytes()).map_err(|e| format!("write vault: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("commit vault: {e}"))?;
        Ok(())
    }

    fn remove_vault_file() {
        if let Ok(path) = vault_path() {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn biometric_unlock_available(namespace: &str) -> bool {
        let Ok(path) = vault_path() else {
            return false;
        };
        if std::fs::metadata(&path).is_err() {
            return false;
        }
        if !keystore_key_present(namespace).unwrap_or(false) {
            return false;
        }
        biometric_hardware_available().unwrap_or(false)
    }

    pub fn enable_biometric_after_unlock(namespace: &str, password: &str) -> Result<(), NoFingerprint> {
        let pwd = Zeroizing::new(password.as_bytes().to_vec());
        let (iv, ct) = wrap_password(namespace, &pwd).map_err(|e| last_problem(&e))?;
        write_vault(namespace, &iv, &ct)?;
        Ok(())
    }

    pub fn disable_biometric(namespace: &str) {
        remove_vault_file();
        let _ = delete_keystore_key(namespace);
    }

    pub fn biometric_unlock_password(namespace: &str) -> Result<Zeroizing<String>, NoFingerprint> {
        let vault = read_vault(namespace)?;
        let iv = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            vault.iv.as_bytes(),
        )
        .map_err(|e| format!("vault iv: {e}"))?;
        let ct = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            vault.ct.as_bytes(),
        )
        .map_err(|e| format!("vault ct: {e}"))?;
        let pwd_bytes = unwrap_password(namespace, &iv, &ct)
            .map_err(|e| last_problem(&e))
            .inspect_err(|no| {
                if *no == NoFingerprint::NeedsPassword {
                    switched_off_by_itself(namespace);
                }
            })?;
        let password = String::from_utf8(pwd_bytes).map_err(|_| "bad password utf8".to_string())?;
        Ok(Zeroizing::new(password))
    }
}

#[cfg(target_os = "ios")]
pub use crate::ios_biometric::{
    biometric_hardware_available, biometric_unlock_available, biometric_unlock_password,
    disable_biometric, enable_biometric_after_unlock, forget_offered, note_offered, stop_asking,
    switched_off_by_itself, to_offer,
};
#[cfg(target_os = "android")]
pub use imp::{
    biometric_unlock_available, biometric_unlock_password, disable_biometric,
    enable_biometric_after_unlock, forget_offered, note_offered, stop_asking,
    switched_off_by_itself, to_offer,
};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn biometric_hardware_available() -> bool {
    false
}

#[cfg(target_os = "android")]
pub fn biometric_hardware_available() -> bool {
    imp::biometric_hardware_available().unwrap_or(false)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn biometric_unlock_available(_namespace: &str) -> bool {
    false
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn enable_biometric_after_unlock(_namespace: &str, _password: &str) -> Result<(), NoFingerprint> {
    Err("not available".to_string().into())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn to_offer(_namespace: &str) -> bool {
    false
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn note_offered() {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn stop_asking() {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn forget_offered() {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn switched_off_by_itself(_namespace: &str) {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn disable_biometric(_namespace: &str) {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn biometric_unlock_password(_namespace: &str) -> Result<Zeroizing<String>, NoFingerprint> {
    Err("not available".to_string().into())
}

#[cfg(target_os = "android")]
pub(crate) use imp::{activity_finishing, leave_secret_fields, secret_shown, touches_lost};

pub(crate) fn on_identity_removed(namespace: &str) {
    disable_biometric(namespace);
    // The next account is a new question.
    forget_offered();
}

/// The fingerprint keeps the old password. Android asks for the finger to keep the new one too, so
/// the app offers it again after the next unlock with the password.
pub(crate) fn on_password_changed(namespace: &str) {
    switched_off_by_itself(namespace);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_question_is_not_an_error() {
        assert_eq!(no_fingerprint(""), NoFingerprint::Closed);
        assert_eq!(no_fingerprint("key gone"), NoFingerprint::NeedsPassword);
        for ours in ["ask again", "error: java.security.ProviderException"] {
            assert!(matches!(no_fingerprint(ours), NoFingerprint::Error(_)), "{ours}");
        }
        let said = "Zu viele Versuche. Später noch einmal versuchen.";
        assert_eq!(no_fingerprint(said), NoFingerprint::Phone(said.into()));
    }
}
