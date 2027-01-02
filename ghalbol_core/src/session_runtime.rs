//! In-process identity session for the desktop app.

use std::panic::{self, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::app_paths::resolved_storage_config;
use crate::dm_event_handler::set_p2p_handler_context;

fn session_mx() -> &'static Mutex<Option<crate::DecryptedIdentity>> {
    static S: OnceLock<Mutex<Option<crate::DecryptedIdentity>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

pub(crate) fn unlocked_identity_clone() -> Result<crate::DecryptedIdentity, &'static str> {
    session_mx()
        .lock()
        .map_err(|_| "session mutex poisoned")?
        .as_ref()
        .cloned()
        .ok_or("identity not unlocked")
}

/// Key for this identity's files on disk (`local_store`).
#[cfg(not(test))]
pub(crate) fn store_key() -> Result<crate::local_store::StoreKey, &'static str> {
    session_mx()
        .lock()
        .map_err(|_| "session mutex poisoned")?
        .as_ref()
        .map(crate::local_store::StoreKey::from_identity)
        .ok_or("identity not unlocked")
}

fn install_session(ident: crate::DecryptedIdentity) -> Result<(), &'static str> {
    session_mx()
        .lock()
        .map_err(|_| "session mutex poisoned")
        .map(|mut g| {
            let _prev = g.replace(ident);
            drop(_prev);
            crate::contacts_v1::forget_read_contacts();
            crate::account_block::forget_read();
        })
}

pub fn unlock_identity(app_namespace: &str, password: &str) -> Value {
    let cfg = resolved_storage_config(app_namespace);
    let unlocked = panic::catch_unwind(AssertUnwindSafe(|| {
        crate::create_or_unlock_identity_v1(&cfg, password)
    }));
    match unlocked {
        Ok(Ok(ident)) => {
            let pk = ident.public_key_hex();
            let libp2p_peer_id = Some(ident.identity_wire());
            if session_unlocked() {
                crate::p2p_runtime::p2p_stop();
            }
            if let Err(e) = install_session(ident) {
                return serde_json::json!({ "ok": false, "error": e });
            }
            set_p2p_handler_context(app_namespace);
            crate::local_upgrade::after_unlock(app_namespace);
            #[cfg(not(target_arch = "wasm32"))]
            crate::delivery_runtime::delivery_start();
            serde_json::json!({
                "ok": true,
                "app_namespace": app_namespace,
                "public_key_hex": pk,
                "libp2p_peer_id": libp2p_peer_id,
            })
        }
        Ok(Err(e)) => serde_json::json!({ "ok": false, "error": format!("{e}") }),
        Err(_) => serde_json::json!({ "ok": false, "error": "Rust panic during unlock" }),
    }
}

pub fn lock_identity() {
    if !session_unlocked() {
        return;
    }
    crate::p2p_runtime::p2p_stop();
    if let Ok(mut g) = session_mx().lock() {
        *g = None;
    }
    crate::local_media::remove_open_copies();
}

pub fn session_unlocked() -> bool {
    session_mx()
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|_| ()))
        .is_some()
}

/// `(public_key_hex, identity_wire)` of the unlocked identity.
pub(crate) fn unlocked_keys() -> Option<(String, String)> {
    let held = session_mx().lock().ok()?;
    held.as_ref().map(|ident| (ident.public_key_hex(), ident.identity_wire()))
}

/// Installs the unlocked identity for the in-process session.
pub(crate) fn install_unlocked_identity(
    ident: crate::DecryptedIdentity,
) -> Result<(), &'static str> {
    install_session(ident)
}

#[cfg(test)]
mod lock_teardown_tests {
    use super::*;
    use crate::create_keystore_v1;

    #[test]
    fn lock_identity_clears_unlocked_session() {
        let _guard = crate::app_paths::test_storage_isolation_lock().lock().unwrap_or_else(|e| e.into_inner());
        crate::p2p_runtime::p2p_stop();
        let (_ks, id) = create_keystore_v1("pw", None).unwrap();
        install_unlocked_identity(id).unwrap();
        assert!(session_unlocked());
        crate::p2p::sync_foreground_peer_now(Some("aa".repeat(32)));
        crate::p2p::set_app_ack_read_enabled(true);
        lock_identity();
        assert!(!session_unlocked());
        assert!(crate::p2p::live_foreground_peer_pk().is_none());
        assert!(!crate::p2p::may_send_read_ack_for_contact_pk(&"aa".repeat(32)));
    }
}
