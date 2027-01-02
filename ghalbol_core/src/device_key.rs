//! Locks a few bytes so that only this device, and on a computer only this person's sign-in, opens
//! them again: Android Keystore, the key store of the Linux desktop (Secret Service: GNOME Keyring,
//! KWallet), Windows' data protection, Apple's Keychain. Used by [`crate::kept_open`].

use zeroize::Zeroizing;

/// The system has nowhere to keep a key, or it is closed now.
pub(crate) const NO_PLACE: &str = "This device has no safe place to keep your key, so GhalBol keeps asking. \
                                    On Linux, GNOME Keyring or KWallet is such a place.";

#[cfg(all(not(test), target_os = "linux"))]
use linux as imp;
#[cfg(all(not(test), target_os = "windows"))]
use windows_imp as imp;
#[cfg(all(not(test), target_os = "android"))]
use android as imp;
#[cfg(all(not(test), target_vendor = "apple"))]
use apple as imp;
#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "windows", target_os = "android", target_vendor = "apple"))
))]
use none as imp;

/// May ask the person to open the system's key store.
pub(crate) fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    imp::seal(namespace, plain).map_err(said)
}

/// Never asks anything.
pub(crate) fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    imp::open(namespace, sealed).map_err(said)
}

pub(crate) fn forget(namespace: &str) {
    if let Err(e) = imp::forget(namespace) {
        crate::flow_log::warn("Storage", format!("device key not removed: {e}"));
    }
}

/// The system's own words are for the log.
fn said(error: String) -> String {
    crate::flow_log::warn("Storage", format!("device key: {error}"));
    NO_PLACE.into()
}

/// A fresh key in the desktop's key store; the file has what it locks.
#[cfg(all(not(test), target_os = "linux"))]
mod linux {
    use std::collections::HashMap;
    use std::time::Duration;

    use chacha20poly1305::aead::rand_core::RngCore;
    use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};
    use zbus::blocking::{Connection, MessageIterator, connection};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    use zeroize::Zeroizing;

    const SERVICE: &str = "org.freedesktop.secrets";
    const PATH: &str = "/org/freedesktop/secrets";
    const NONCE: usize = 24;
    /// A key store that hangs must not keep the password page away.
    const ANSWER_WITHIN: Duration = Duration::from_secs(5);

    /// session, parameters, value, content type
    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    struct Store {
        bus: Connection,
        session: OwnedObjectPath,
    }

    impl Store {
        fn connect() -> zbus::Result<Self> {
            let bus = connection::Builder::session()?.method_timeout(ANSWER_WITHIN).build()?;
            let answer = bus.call_method(
                Some(SERVICE),
                PATH,
                Some("org.freedesktop.Secret.Service"),
                "OpenSession",
                &("plain", Value::from("")),
            )?;
            let (_, session): (OwnedValue, OwnedObjectPath) = answer.body().deserialize()?;
            Ok(Self { bus, session })
        }

        fn service<B>(&self, method: &str, body: &B) -> zbus::Result<zbus::Message>
        where
            B: serde::Serialize + zbus::zvariant::DynamicType,
        {
            self.bus.call_method(Some(SERVICE), PATH, Some("org.freedesktop.Secret.Service"), method, body)
        }

        /// Open `what`; the desktop asks for its password if it has to.
        fn unlock(&self, what: &OwnedObjectPath) -> zbus::Result<bool> {
            let answer = self.service("Unlock", &(vec![what],))?;
            let (open, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = answer.body().deserialize()?;
            Ok(open.contains(what) || (prompt.as_str() != "/" && self.ask(&prompt)?))
        }

        fn ask(&self, prompt: &OwnedObjectPath) -> zbus::Result<bool> {
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .path(prompt.as_str())?
                .interface("org.freedesktop.Secret.Prompt")?
                .member("Completed")?
                .build();
            let mut answers = MessageIterator::for_match_rule(rule, &self.bus, None)?;
            self.bus.call_method(
                Some(SERVICE),
                prompt.as_str(),
                Some("org.freedesktop.Secret.Prompt"),
                "Prompt",
                &("",),
            )?;
            let Some(answer) = answers.next() else { return Ok(false) };
            let (dismissed, _): (bool, OwnedValue) = answer?.body().deserialize()?;
            Ok(!dismissed)
        }

        fn place(&self) -> Result<OwnedObjectPath, String> {
            let answer = self.service("ReadAlias", &("default",)).map_err(text)?;
            let place: OwnedObjectPath = answer.body().deserialize().map_err(text)?;
            if place.as_str() == "/" {
                return Err("the desktop has no default key store".into());
            }
            Ok(place)
        }

        /// Open ones only.
        fn items(&self, namespace: &str) -> zbus::Result<Vec<OwnedObjectPath>> {
            let answer = self.service("SearchItems", &(attributes(namespace),))?;
            let (open, _): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = answer.body().deserialize()?;
            Ok(open)
        }
    }

    fn attributes(namespace: &str) -> HashMap<&'static str, String> {
        HashMap::from([("app", namespace.to_string()), ("use", "open-on-this-device".to_string())])
    }

    fn text(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    fn cipher(key: &[u8]) -> Result<XChaCha20Poly1305, String> {
        XChaCha20Poly1305::new_from_slice(key).map_err(text)
    }

    pub fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let store = Store::connect().map_err(text)?;
        let place = store.place()?;
        if !store.unlock(&place).map_err(text)? {
            return Err("the key store stayed closed".into());
        }
        let mut key = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *key);
        let mut sealed = vec![0u8; NONCE];
        OsRng.fill_bytes(&mut sealed);
        let nonce = *XNonce::from_slice(&sealed);
        let body = cipher(&*key)?
            .encrypt(&nonce, Payload { msg: plain, aad: namespace.as_bytes() })
            .map_err(text)?;
        sealed.extend(body);
        let looks = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from("GhalBol")),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(attributes(namespace))),
        ]);
        let secret: Secret = (store.session.clone(), Vec::new(), key.to_vec(), "application/octet-stream".into());
        // In place of an earlier one.
        let answer = store
            .bus
            .call_method(
                Some(SERVICE),
                place.as_str(),
                Some("org.freedesktop.Secret.Collection"),
                "CreateItem",
                &(looks, secret, true),
            )
            .map_err(text)?;
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = answer.body().deserialize().map_err(text)?;
        if prompt.as_str() != "/" && !store.ask(&prompt).map_err(text)? {
            return Err("the key was not saved".into());
        }
        Ok(sealed)
    }

    pub fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let (nonce, body) = sealed.split_at_checked(NONCE).ok_or("too short")?;
        let store = Store::connect().map_err(text)?;
        for item in store.items(namespace).map_err(text)? {
            let answer = store
                .bus
                .call_method(
                    Some(SERVICE),
                    item.as_str(),
                    Some("org.freedesktop.Secret.Item"),
                    "GetSecret",
                    &(&store.session,),
                )
                .map_err(text)?;
            let (_, _, key, _): Secret = answer.body().deserialize().map_err(text)?;
            let key = Zeroizing::new(key);
            let payload = Payload { msg: body, aad: namespace.as_bytes() };
            if let Ok(plain) = cipher(&key)?.decrypt(XNonce::from_slice(nonce), payload) {
                return Ok(Zeroizing::new(plain));
            }
        }
        Err("no key for it in the open key store".into())
    }

    pub fn forget(namespace: &str) -> Result<(), String> {
        let store = Store::connect().map_err(text)?;
        for item in store.items(namespace).map_err(text)? {
            store
                .bus
                .call_method(Some(SERVICE), item.as_str(), Some("org.freedesktop.Secret.Item"), "Delete", &())
                .map_err(text)?;
        }
        Ok(())
    }
}

/// Windows keeps the key itself, for this person's sign-in on this computer.
#[cfg(all(not(test), target_os = "windows"))]
mod windows_imp {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::w;
    use zeroize::{Zeroize, Zeroizing};

    fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
    }

    /// Copy what Windows made, and give its memory back empty.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize) };
        let copy = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        unsafe { LocalFree(Some(HLOCAL(out.pbData.cast()))) };
        copy
    }

    pub fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        let (plain, about) = (blob(plain), blob(namespace.as_bytes()));
        unsafe {
            CryptProtectData(&plain, w!("GhalBol"), Some(&about), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
                .map_err(|e| e.to_string())?;
            Ok(take(out).to_vec())
        }
    }

    pub fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        let (sealed, about) = (blob(sealed), blob(namespace.as_bytes()));
        unsafe {
            CryptUnprotectData(&sealed, None, Some(&about), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
                .map_err(|e| e.to_string())?;
            Ok(take(out))
        }
    }

    /// The file is all there is.
    pub fn forget(_namespace: &str) -> Result<(), String> {
        Ok(())
    }
}

/// `patches/makepad/GhalbolDeviceKey.java`
#[cfg(all(not(test), target_os = "android"))]
mod android {
    use zeroize::Zeroizing;

    pub fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        crate::incoming_call_android::device_key("seal", namespace, plain)
    }

    pub fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        crate::incoming_call_android::device_key("open", namespace, sealed).map(Zeroizing::new)
    }

    pub fn forget(namespace: &str) -> Result<(), String> {
        crate::incoming_call_android::device_key("forget", namespace, &[]).map(|_| ())
    }
}

/// A fresh key in the Keychain; the file has what it locks.
#[cfg(all(not(test), target_vendor = "apple"))]
mod apple {
    use chacha20poly1305::aead::rand_core::RngCore;
    use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};
    #[cfg(not(target_os = "ios"))]
    use security_framework::passwords::set_generic_password;
    use security_framework::passwords::{delete_generic_password, get_generic_password};
    use zeroize::Zeroizing;

    const NONCE: usize = 24;
    const USE: &str = "open-on-this-device";
    /// `errSecItemNotFound`
    const NOT_FOUND: i32 = -25300;

    fn text(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    fn cipher(key: &[u8]) -> Result<XChaCha20Poly1305, String> {
        XChaCha20Poly1305::new_from_slice(key).map_err(text)
    }

    /// A call can wake the app while the phone is locked: readable then too, but not before the first
    /// unlock after a start of the phone, and never on another device.
    #[cfg(target_os = "ios")]
    fn keep(namespace: &str, key: &[u8]) -> Result<(), String> {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::passwords::{PasswordOptions, set_generic_password_options};
        forget(namespace)?;
        let when = ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly;
        let mut options = PasswordOptions::new_generic_password(namespace, USE);
        options.set_access_control(SecAccessControl::create_with_protection(Some(when), 0).map_err(text)?);
        set_generic_password_options(key, options).map_err(text)
    }

    pub fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut key = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *key);
        let mut sealed = vec![0u8; NONCE];
        OsRng.fill_bytes(&mut sealed);
        let nonce = *XNonce::from_slice(&sealed);
        let body = cipher(&*key)?
            .encrypt(&nonce, Payload { msg: plain, aad: namespace.as_bytes() })
            .map_err(text)?;
        sealed.extend(body);
        // In place of an earlier one. A Mac lets another version of the app (from the store, or the
        // .dmg) write over it, but then not read it.
        #[cfg(target_os = "ios")]
        keep(namespace, &*key)?;
        #[cfg(not(target_os = "ios"))]
        {
            forget(namespace)?;
            set_generic_password(namespace, USE, &*key).map_err(text)?;
        }
        Ok(sealed)
    }

    pub fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let (nonce, body) = sealed.split_at_checked(NONCE).ok_or("too short")?;
        // Otherwise a Mac asks for the password of its Keychain when that is closed.
        #[cfg(target_os = "macos")]
        let _quiet = security_framework::os::macos::keychain::SecKeychain::disable_user_interaction();
        let key = Zeroizing::new(get_generic_password(namespace, USE).map_err(text)?);
        let payload = Payload { msg: body, aad: namespace.as_bytes() };
        cipher(&key)?.decrypt(XNonce::from_slice(nonce), payload).map(Zeroizing::new).map_err(text)
    }

    pub fn forget(namespace: &str) -> Result<(), String> {
        match delete_generic_password(namespace, USE) {
            Err(e) if e.code() != NOT_FOUND => Err(text(e)),
            _ => Ok(()),
        }
    }
}

#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "windows", target_os = "android", target_vendor = "apple"))
))]
mod none {
    use zeroize::Zeroizing;

    /// In tests the "key store" is a list in memory; elsewhere there is none.
    #[cfg(test)]
    static KEPT: std::sync::Mutex<Vec<(String, Vec<u8>, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

    #[cfg(test)]
    pub fn seal(namespace: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut kept = KEPT.lock().unwrap();
        kept.retain(|(ns, ..)| ns != namespace);
        use chacha20poly1305::aead::rand_core::RngCore;
        let mut sealed = vec![0u8; 16];
        chacha20poly1305::aead::OsRng.fill_bytes(&mut sealed);
        kept.push((namespace.into(), sealed.clone(), plain.to_vec()));
        Ok(sealed)
    }

    #[cfg(test)]
    pub fn open(namespace: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let kept = KEPT.lock().unwrap();
        let found = kept.iter().find(|(ns, s, _)| ns == namespace && s == sealed);
        found.map(|(.., plain)| Zeroizing::new(plain.clone())).ok_or_else(|| "gone".into())
    }

    #[cfg(test)]
    pub fn forget(namespace: &str) -> Result<(), String> {
        KEPT.lock().unwrap().retain(|(ns, ..)| ns != namespace);
        Ok(())
    }

    #[cfg(not(test))]
    pub fn seal(_namespace: &str, _plain: &[u8]) -> Result<Vec<u8>, String> {
        Err("not on this system".into())
    }

    #[cfg(not(test))]
    pub fn open(_namespace: &str, _sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        Err("not on this system".into())
    }

    #[cfg(not(test))]
    pub fn forget(_namespace: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The key store was emptied behind our back.
#[cfg(test)]
pub(crate) fn lose_for_test(namespace: &str) {
    let _ = none::forget(namespace);
}
