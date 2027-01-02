//! Accounts blocked for good by whoever holds their private key (`docs/ACCOUNT_BLOCK.md`).
//!
//! The owner of a stolen key can't take it back, but can make the account worthless. The proof is a
//! text signed with the account's own key, so it counts from whoever it comes, and every app checks
//! it itself. Nothing lifts such a block.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::DecryptedIdentity;
use crate::app_paths::{storage_config_for_namespace, ui_data_dir};
use crate::chat_about::{About, AboutKind};
use crate::delivery_auth::{sign_delivery_challenge, verify_delivery_signature};
use crate::local_store::{self, Document, StoreKey};
use crate::p2p::native_log;
use crate::public_key_util::normalize_contact_identity_wire;

/// The signed text. The servers keep it, and give it to whoever asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub identity_wire: String,
    pub at_ms: i64,
    pub signature_hex: String,
}

fn bytes_to_sign(at_ms: i64, wire: &str) -> Vec<u8> {
    format!("ghalbol:account-block:v1\n{at_ms}\n{wire}").into_bytes()
}

impl Statement {
    pub(crate) fn sign(ident: &DecryptedIdentity, at_ms: i64) -> Result<Self, String> {
        let identity_wire = normalize_contact_identity_wire(&ident.identity_wire())?;
        let signature_hex = hex::encode(sign_delivery_challenge(ident, &bytes_to_sign(at_ms, &identity_wire))?);
        Ok(Self { identity_wire, at_ms, signature_hex })
    }

    /// From a server or a message; `None` unless the account itself signed it.
    pub(crate) fn checked(raw: &Value) -> Option<Self> {
        let mut statement: Self = serde_json::from_value(raw.clone()).ok()?;
        statement.identity_wire = normalize_contact_identity_wire(&statement.identity_wire).ok()?;
        let signature = hex::decode(&statement.signature_hex).ok()?;
        verify_delivery_signature(
            &statement.identity_wire,
            &bytes_to_sign(statement.at_ms, &statement.identity_wire),
            &signature,
        )
        .ok()?;
        Some(statement)
    }

    /// The proof inside the message to a contact. Its sender is the account.
    pub(crate) fn about(&self) -> Option<About> {
        use base64::Engine;
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hex::decode(&self.signature_hex).ok()?);
        About::new(AboutKind::AccountBlocked, &format!("{}.{signature}", self.at_ms))
    }

    pub(crate) fn of_message(sender_wire: &str, about: &About) -> Option<Self> {
        use base64::Engine;
        let (at_ms, signature) = about.id.split_once('.').filter(|_| about.kind == AboutKind::AccountBlocked)?;
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(signature).ok()?;
        Self::checked(&json!({
            "identity_wire": sender_wire,
            "at_ms": at_ms.parse::<i64>().ok()?,
            "signature_hex": hex::encode(signature),
        }))
    }
}

/// The open account's own block, and which servers have confirmed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Own {
    statement: Statement,
    mailbox: bool,
    calls: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Known {
    own: Option<Own>,
    /// By identity. Only people of this device.
    people: BTreeMap<String, Statement>,
}

const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// What was read last, with the file it is from.
static KNOWN: Mutex<Option<(PathBuf, Known)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Another identity may be open now.
pub(crate) fn forget_read() {
    *lock(&KNOWN) = None;
}

fn with_document<T>(
    app_namespace: &str,
    work: impl FnOnce(&Document, &StoreKey) -> Result<T, String>,
) -> Result<T, String> {
    let dir = ui_data_dir(&storage_config_for_namespace(app_namespace)).map_err(|e| e.to_string())?;
    let plain = dir.join("account_blocks.json");
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    work(&Document { plain: &plain, label: "account_blocks", max_bytes: MAX_BYTES }, &key)
}

/// `f` gets what is known, and says whether it changed.
fn with_known<T>(app_namespace: &str, f: impl FnOnce(&mut Known) -> (T, bool)) -> Result<T, String> {
    let mut last = lock(&KNOWN);
    with_document(app_namespace, |doc, key| {
        let path = doc.sealed_path(key);
        if !last.as_ref().is_some_and(|(of, _)| *of == path) {
            // Unreadable: the servers tell it again.
            let read = doc.read(key).unwrap_or_else(|e| {
                native_log::warn("block", format!("blocked accounts not read: {e}"));
                None
            });
            let known = read.and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default();
            *last = Some((path, known));
        }
        let (_, known) = last.as_mut().ok_or("not read")?;
        let (out, changed) = f(known);
        if changed {
            let json = serde_json::to_vec(known).map_err(|e| e.to_string())?;
            doc.write(key, &json).map_err(|e| e.to_string())?;
            // The list of people shows it.
            crate::contacts_v1::bump_change();
        }
        Ok(out)
    })
}

/// When this person's account was blocked, if it was.
pub(crate) fn blocked_since(app_namespace: &str, public_key_hex: &str) -> Option<i64> {
    let wire = normalize_contact_identity_wire(public_key_hex).ok()?;
    with_known(app_namespace, |known| (known.people.get(&wire).map(|s| s.at_ms), false)).ok().flatten()
}

fn own(app_namespace: &str) -> Option<Own> {
    with_known(app_namespace, |known| (known.own.clone(), false)).ok().flatten()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnBlock {
    pub at_ms: i64,
    /// Both servers have it.
    pub confirmed: bool,
}

/// The open account was blocked, here or elsewhere.
pub fn own_block(app_namespace: &str) -> Option<OwnBlock> {
    own(app_namespace).map(|own| OwnBlock { at_ms: own.statement.at_ms, confirmed: own.mailbox && own.calls })
}

/// The mailbox has the block of the open account, so it doesn't let this device in any more.
pub(crate) fn mailbox_is_closed() -> bool {
    crate::dm_event_handler::active_app_namespace().and_then(|ns| own(&ns)).is_some_and(|own| own.mailbox)
}

/// Write the signed text down before anything goes out, so that it goes out also after a restart.
fn keep_own(app_namespace: &str, statement: Statement, mailbox: bool, calls: bool) -> Result<(), String> {
    with_known(app_namespace, |known| {
        let now = match known.own.take() {
            Some(own) => Own { mailbox: own.mailbox || mailbox, calls: own.calls || calls, ..own },
            None => Own { statement, mailbox, calls },
        };
        known.own = Some(now);
        ((), true)
    })
}

/// A server or a message says that an account is blocked. Ours: this device stops too. Somebody of
/// this device: they are shut out from now on, and the chat says why.
pub(crate) fn learned(raw: &Value) {
    let Some(ns) = crate::dm_event_handler::active_app_namespace() else {
        return;
    };
    match Statement::checked(raw) {
        Some(statement) => {
            if let Err(e) = note(&ns, statement) {
                native_log::warn("block", format!("a blocked account was not noted: {e}"));
            }
        }
        None => native_log::warn("block", "a block without a valid signature was ignored"),
    }
}

/// [`learned`] for the parts that wait for an answer of the server.
pub(crate) fn learned_meanwhile(raw: &Value) {
    let raw = raw.clone();
    if let Err(e) = std::thread::Builder::new().name("account_block".into()).spawn(move || learned(&raw)) {
        native_log::warn("block", format!("thread spawn failed: {e}"));
    }
}

/// An error when it could not be written down.
pub(crate) fn note(ns: &str, statement: Statement) -> Result<(), String> {
    let me = crate::session_runtime::unlocked_identity_clone()?.identity_wire();
    let me = normalize_contact_identity_wire(&me)?;
    if me != statement.identity_wire {
        return note_person(ns, &me, statement);
    }
    let first = own(ns).is_none();
    keep_own(ns, statement, true, false)?;
    if first {
        // A call that runs directly between two devices. Not here: ending it waits for other threads.
        let _ = std::thread::Builder::new().name("account_block".into()).spawn(crate::host::end_call);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn block_own_in_test(ns: &str, ident: &DecryptedIdentity) {
    keep_own(ns, Statement::sign(ident, now_ms()).unwrap(), true, true).unwrap();
}

fn note_person(ns: &str, me: &str, statement: Statement) -> Result<(), String> {
    let wire = statement.identity_wire.clone();
    let here = crate::contacts_v1::find_by_public_key(ns, &wire).map_err(|e| e.to_string())?;
    if here.is_none() || blocked_since(ns, &wire).is_some() {
        return Ok(());
    }
    // First the line in the chat: afterwards nothing of theirs gets in.
    if !here.is_some_and(|c| c.is_blocked) {
        crate::delivery_runtime::take_block_notice(&wire, &notice_id(me), &statement)?;
    }
    with_known(ns, |known| (known.people.insert(wire.clone(), statement), true))?;
    // Its notice came before the block was known here and may offer to answer.
    crate::message_notify::take_replies();
    // Not here: ending a call waits for other threads.
    let _ = std::thread::Builder::new().name("account_block".into()).spawn(move || crate::host::end_with_blocked(&wire));
    Ok(())
}

/// The same for the message from the account and for the line that an app writes itself, so that
/// there is one. It says nothing in the mailbox, which keeps only this one message of a blocked
/// account for each contact (`forget_blocked` there).
pub(crate) fn notice_id(recipient_wire: &str) -> String {
    format!("blocked-{}", &recipient_wire[recipient_wire.len().saturating_sub(24)..])
}

/// Telling the contacts must not hold up the block itself.
const TELLING: Duration = Duration::from_secs(30);

/// Block the open account. Returns once it is written down; the servers and the contacts are told in
/// the background, as often as needed.
pub(crate) fn block_open_account(app_namespace: &str) -> Result<(), String> {
    if own(app_namespace).is_none() {
        let ident = crate::session_runtime::unlocked_identity_clone().map_err(|e| e.to_string())?;
        keep_own(app_namespace, Statement::sign(&ident, now_ms())?, false, false)?;
    }
    carry_out();
    Ok(())
}

/// Block an account of which there is only the private key. No contacts are told from here: their own
/// apps ask the server.
pub(crate) fn block_with_key(ident: &DecryptedIdentity) -> Result<(), String> {
    let statement = Statement::sign(ident, now_ms())?;
    let url = crate::delivery_runtime::delivery_url().ok_or("GHALBOL_DELIVERY_URL not set")?;
    let mailbox = crate::delivery_client::blocking_send_block(&url, &statement);
    let calls = tell_call_servers(&statement);
    mailbox.and(calls)
}

fn tell_call_servers(statement: &Statement) -> Result<(), String> {
    let urls = crate::coord_runtime::coord_base_urls();
    if urls.is_empty() {
        return Err("coord base url not set".into());
    }
    let body = serde_json::to_value(statement).map_err(|e| e.to_string())?;
    for base in urls {
        crate::coord_runtime::post_block(&base, &body)?;
    }
    Ok(())
}

static BUSY: AtomicBool = AtomicBool::new(false);
static TRIED: Mutex<Option<Instant>> = Mutex::new(None);
const AGAIN_AFTER: Duration = Duration::from_secs(60);

/// What a server has not confirmed yet goes out again.
pub(crate) fn upkeep() {
    let due = lock(&TRIED).is_none_or(|at| at.elapsed() >= AGAIN_AFTER);
    let open = || {
        let ns = crate::dm_event_handler::active_app_namespace()?;
        own(&ns).filter(|own| !(own.mailbox && own.calls))
    };
    if due && open().is_some() {
        carry_out();
    }
}

fn carry_out() {
    *lock(&TRIED) = Some(Instant::now());
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("account_block".into()).spawn(|| {
        if let Err(e) = tell_everybody() {
            native_log::warn("block", format!("not confirmed yet: {e}"));
        }
        BUSY.store(false, Ordering::SeqCst);
    });
    if spawned.is_err() {
        BUSY.store(false, Ordering::SeqCst);
    }
}

fn tell_everybody() -> Result<(), String> {
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    let Own { statement, mailbox, calls } = own(&ns).ok_or("not blocked")?;
    let ident = crate::session_runtime::unlocked_identity_clone().map_err(|e| e.to_string())?;
    if normalize_contact_identity_wire(&ident.identity_wire())? != statement.identity_wire {
        return Err("identity not unlocked".into());
    }
    let mut result = Ok(());
    if !mailbox {
        let url = crate::delivery_runtime::delivery_url().ok_or("GHALBOL_DELIVERY_URL not set")?;
        match crate::delivery_client::blocking_block(&url, &ident, &statement, notices(&ns, &statement), TELLING) {
            Ok(()) => keep_own(&ns, statement.clone(), true, false)?,
            Err(e) => result = Err(e),
        }
    }
    if !calls {
        match tell_call_servers(&statement) {
            Ok(()) => keep_own(&ns, statement, false, true)?,
            Err(e) => result = Err(e),
        }
    }
    result
}

/// A message to each person, the latest chats first.
pub(crate) struct Notice {
    pub message_id: String,
    pub recipient_wire: String,
    pub text: String,
    pub about: About,
}

fn notices(ns: &str, statement: &Statement) -> Vec<Notice> {
    let Some(about) = statement.about() else {
        return Vec::new();
    };
    // The marks for our own screens stay here.
    let text = crate::i18n::tc(NOTICE_KEY).replace(['\u{200B}', crate::i18n::RLM], "");
    let people = crate::contacts_v1::list_contacts(ns).unwrap_or_default();
    people
        .into_iter()
        .filter(|c| c.has_public_key() && c.is_known && !c.is_blocked)
        .filter_map(|c| normalize_contact_identity_wire(&c.public_key_hex).ok())
        .filter(|wire| *wire != statement.identity_wire)
        .map(|recipient_wire| Notice {
            message_id: notice_id(&recipient_wire),
            recipient_wire,
            text: text.clone(),
            about: about.clone(),
        })
        .collect()
}

/// What a contact reads about the blocked account.
pub(crate) const NOTICE_KEY: &str = "account_blocked_contact";

/// A new look whether somebody of this device is blocked, at most this often.
const LOOK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// Whether, and about whom, the mailbox is to be asked now: only how the hashes of their keys begin,
/// so that it doesn't learn who knows whom.
pub(crate) struct Look {
    hashes: Vec<String>,
    whose: String,
    version: u64,
}

struct Looked {
    look: Look,
    at: Instant,
}

static LOOKED: Mutex<Option<Looked>> = Mutex::new(None);

impl Look {
    pub(crate) fn due(ident: &DecryptedIdentity) -> Option<Self> {
        let whose = ident.identity_wire();
        let version = crate::contacts_v1::contacts_change_version();
        let mut looked = lock(&LOOKED);
        let mut fresh = looked.as_mut().filter(|l| l.look.whose == whose && l.at.elapsed() < LOOK_EVERY);
        if fresh.as_ref().is_some_and(|l| l.look.version == version) {
            return None;
        }
        let ns = crate::dm_event_handler::active_app_namespace()?;
        let people = crate::contacts_v1::list_contacts(&ns).ok()?;
        let hashes: Vec<String> = people
            .iter()
            .filter_map(|c| normalize_contact_identity_wire(&c.public_key_hex).ok())
            .filter(|wire| blocked_since(&ns, wire).is_none())
            .map(|wire| hex::encode(Sha256::digest(wire.as_bytes())))
            .collect();
        // Somebody new is looked up at once, before anything is written to them.
        if let Some(l) = &mut fresh
            && hashes.iter().all(|h| l.look.hashes.contains(h))
        {
            l.look.version = version;
            return None;
        }
        Some(Self { hashes, whose, version })
    }

    #[cfg(test)]
    pub(crate) fn about(wires: &[String]) -> Self {
        let hash = |w: &String| hex::encode(Sha256::digest(normalize_contact_identity_wire(w).unwrap().as_bytes()));
        Self { hashes: wires.iter().map(hash).collect(), whose: String::new(), version: 0 }
    }

    /// The first `len` characters of each hash that begins with one of `of`, or of all.
    pub(crate) fn starts(&self, len: usize, of: Option<&[String]>) -> Vec<String> {
        let mut starts: Vec<String> = self
            .hashes
            .iter()
            .filter(|h| of.is_none_or(|of| of.iter().any(|start| h.starts_with(start.as_str()))))
            .map(|h| h[..len.min(h.len())].to_string())
            .collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    }

    pub(crate) fn done(self) {
        *lock(&LOOKED) = Some(Looked { look: self, at: Instant::now() });
    }
}

fn now_ms() -> i64 {
    crate::call_state::now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IdentityAlgorithm;
    use crate::keystore_v1::create_keystore_v1_with_algorithm;

    fn person(algorithm: IdentityAlgorithm) -> DecryptedIdentity {
        create_keystore_v1_with_algorithm("pw", algorithm, None).unwrap().1
    }

    #[test]
    fn only_the_account_itself_can_sign_its_block_and_it_fits_into_a_message() {
        for algorithm in [IdentityAlgorithm::Secp256k1, IdentityAlgorithm::Ed25519, IdentityAlgorithm::EcdsaP256] {
            let (stolen, other) = (person(algorithm), person(algorithm));
            let statement = Statement::sign(&stolen, 1_798_875_000_000).unwrap();
            let raw = serde_json::to_value(&statement).unwrap();
            assert_eq!(Statement::checked(&raw), Some(statement.clone()));

            let about = statement.about().expect("short enough");
            assert_eq!(Statement::of_message(&stolen.identity_wire(), &about), Some(statement.clone()));
            assert_eq!(Statement::of_message(&other.identity_wire(), &about), None);
            for (field, value) in [("at_ms", json!(5)), ("identity_wire", json!(other.identity_wire()))] {
                let mut wrong = raw.clone();
                wrong[field] = value;
                assert_eq!(Statement::checked(&wrong), None, "{field}");
            }
        }
    }

    #[test]
    fn the_mailbox_hears_only_how_hashes_begin() {
        let look = Look { hashes: vec!["ab12".into(), "ab34".into(), "cd56".into()], whose: String::new(), version: 0 };
        assert_eq!(look.starts(2, None), ["ab", "cd"]);
        assert_eq!(look.starts(3, Some(&["ab".into()])), ["ab1", "ab3"]);
    }
}
