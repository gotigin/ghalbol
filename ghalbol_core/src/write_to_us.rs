//! "Write to us": what a person wants to tell the makers of the app, with the app's log if they add it.
//!
//! Nothing goes out by itself. What goes out is the text the person could read before
//! ([`compose`]), locked with our key ([`OUR_KEY`]) on this device, through the mailbox that the
//! messages take. The sender is a key made for this one letter, so it does not say whose it is and two
//! letters of one person can't be told to belong together. A letter written without a connection
//! waits, locked, in [`DIR`].

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::delivery_client::{connect_and_auth, ws_url_from_base};
use crate::delivery_msg_v1::build_text_envelope;
use crate::endpoint_policy::BuildProfile;
use crate::identity::{IdentityAlgorithm, generate_secret};
use crate::keystore_v1::identity_from_secret;
use crate::p2p::native_log;

/// Only the company has the private key to it (docs/WRITE_TO_US.md).
const OUR_KEY: &str = "03fece19ac50a215956eef9bc687518b6e1c9879a6eb61c268efbb03295f1b4499";
const DIR: &str = "to_us";
/// The person has to be able to read it before, on the page itself.
const MAX_LOG_BYTES: usize = 100 * 1024;
pub const MAX_TEXT_CHARS: usize = 20_000;
/// Then the mailbox would have dropped it too.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
const MOST_WAITING: usize = 20;
/// The person looks at "Sending…". After it the letter waits for the next connection.
const LONGEST: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Arrived,
    /// It goes out with the next connection.
    Waits,
}

/// The app's log as it would go out: newest first, without anything that names someone.
pub fn log_text() -> String {
    let mut out = String::new();
    for line in native_log::recent_lines(SystemTime::now()) {
        if out.len() + line.len() >= MAX_LOG_BYTES {
            break;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The whole letter, word for word. `person`: the public key of somebody it complains about.
/// `note`: where the app failed ([`crate::problem_note`]).
pub fn compose(version: &str, text: &str, person: Option<&str>, note: Option<&str>, log: Option<&str>) -> String {
    let text: String = text.trim().chars().take(MAX_TEXT_CHARS).collect();
    let mut parts = vec![text];
    if let Some(person) = person {
        parts.push(format!("About: {person}"));
    }
    parts.push(format!("GhalBol {version} · {}", system()));
    if let Some(note) = note {
        parts.push(format!("Failed at:\n{}", note.trim()));
    }
    if let Some(log) = log {
        parts.push(format!("Log:\n{}", log.trim_end()));
    }
    parts.retain(|part| !part.is_empty());
    parts.join("\n\n")
}

fn system() -> String {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    #[cfg(target_os = "android")]
    if let Ok(sdk) = crate::incoming_call_android::sdk_int() {
        return format!("{os} SDK {sdk} {arch}");
    }
    format!("{os} {arch}")
}

/// Lock the letter and send it, or keep it until there is a connection. An error: it is not kept.
/// Blocks.
pub fn send(app_namespace: &str, letter: &str) -> Result<Sent, String> {
    let dir = dir(app_namespace)?;
    let file = keep(&dir, &recipient(), letter)?;
    // Another thread may be sending this one as well: its turn is over when we get ours.
    send_all(&dir);
    Ok(if file.exists() { Sent::Waits } else { Sent::Arrived })
}

/// The mailbox can be reached: letters that wait go out, beside everything else.
pub(crate) fn send_waiting() {
    let Some(ns) = crate::dm_event_handler::active_app_namespace() else {
        return;
    };
    let Ok(dir) = dir(&ns) else { return };
    if waiting(&dir).is_empty() {
        return;
    }
    let _ = std::thread::Builder::new().name("ghalbol-to-us".into()).spawn(move || send_all(&dir));
}

/// The holder of the private key `secret_hex`, who reads the letters: for `tools/letters`.
pub fn reader(secret_hex: &str) -> Result<crate::DecryptedIdentity, String> {
    let secret = Zeroizing::new(hex::decode(secret_hex.trim()).map_err(|_| "the key is not hex")?);
    identity_from_secret(IdentityAlgorithm::Secp256k1, &secret).map_err(|e| e.to_string())
}

fn recipient() -> String {
    // To try it out against a server on this computer.
    if crate::host::build_profile() == Some(BuildProfile::Development)
        && let Ok(key) = std::env::var("GHALBOL_SUPPORT_KEY")
    {
        return key;
    }
    OUR_KEY.into()
}

fn dir(app_namespace: &str) -> Result<PathBuf, String> {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    Ok(crate::app_paths::ui_data_dir(&cfg).map_err(|e| e.to_string())?.join(DIR))
}

/// The files hold the locked letter and the key it is sent with, which opens nothing.
fn waiting(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn keep(dir: &Path, to: &str, letter: &str) -> Result<PathBuf, String> {
    if waiting(dir).len() >= MOST_WAITING {
        return Err("too many letters wait already".into());
    }
    let algorithm = IdentityAlgorithm::Secp256k1;
    let secret = Zeroizing::new(generate_secret(algorithm)?);
    let sender = identity_from_secret(algorithm, &secret).map_err(|e| e.to_string())?;
    let now = now_ms();
    let id = format!("us-{now}-{}", &sender.public_key_hex()[2..14]);
    let envelope = build_text_envelope(&sender, &id, to, letter, None, now, now)?;
    let file = json!({ "secret": hex::encode(&*secret), "envelope": envelope }).to_string();
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{id}.json"));
    crate::local_store::write_atomic(&path, file.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

fn send_all(dir: &Path) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let Some(url) = crate::delivery_runtime::delivery_url() else {
        return;
    };
    send_all_to(dir, &ws_url_from_base(&url));
}

fn send_all_to(dir: &Path, ws_url: &str) {
    for path in waiting(dir) {
        let old = fs::metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT));
        let gone = old
            || match upload(&path, ws_url) {
                Ok(()) => true,
                Err(e) => {
                    native_log::warn("to_us", format!("a letter waits: {e}"));
                    false
                }
            };
        if gone && let Err(e) = fs::remove_file(&path) {
            native_log::warn("to_us", format!("a sent letter is not removed: {e}"));
        }
        if !gone {
            // The others would fail like it.
            return;
        }
    }
}

fn upload(path: &Path, ws_url: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let file: Value = serde_json::from_str(&text).map_err(|_| "not readable")?;
    let secret = file["secret"].as_str().and_then(|s| hex::decode(s).ok()).map(Zeroizing::new).ok_or("no key")?;
    let sender = identity_from_secret(IdentityAlgorithm::Secp256k1, &secret).map_err(|e| e.to_string())?;
    let envelope = file["envelope"].clone();
    crate::rustls_init::ensure_rustls_crypto_provider();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let sent = runtime.block_on(async {
        tokio::time::timeout(LONGEST, async {
            let mut session = connect_and_auth(ws_url, &sender, None).await?;
            session.upload_envelope(&sender, envelope, false, None).await.map(|_| ())
        })
        .await
        .unwrap_or_else(|_| Err("no answer in time".into()))
    });
    runtime.shutdown_background();
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery_msg_v1::open_text_from_envelope;

    fn us() -> (crate::DecryptedIdentity, String) {
        let secret = generate_secret(IdentityAlgorithm::Secp256k1).unwrap();
        let us = identity_from_secret(IdentityAlgorithm::Secp256k1, &secret).unwrap();
        let key = us.identity_wire();
        (us, key)
    }

    fn empty_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ghalbol-to-us-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn our_key_is_a_key() {
        crate::identity::Identity::parse(OUR_KEY).unwrap();
    }

    #[test]
    fn a_letter_says_only_what_was_added() {
        let version = compose("1.4.0", "", None, None, None);
        assert!(version.starts_with("GhalBol 1.4.0 · "));
        assert_eq!(compose("1.4.0", " Hello \n", None, None, None), format!("Hello\n\n{version}"));
        let all = compose("1.4.0", "Hello", Some("02ab"), Some("main.rs:1:2\n"), Some("-0:00:01.0 [info] x: y\n"));
        assert_eq!(
            all,
            format!("Hello\n\nAbout: 02ab\n\n{version}\n\nFailed at:\nmain.rs:1:2\n\nLog:\n-0:00:01.0 [info] x: y")
        );
    }

    #[test]
    fn a_waiting_letter_opens_only_with_our_key_and_each_has_its_own_sender() {
        let dir = empty_dir("locked");
        let (us, to) = us();
        let read = |path: &Path| -> Value { serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap() };
        let (one, two) = (keep(&dir, &to, "secret words").unwrap(), keep(&dir, &to, "more").unwrap());
        assert!(!fs::read_to_string(&one).unwrap().contains("secret words"));
        let (first, second) = (read(&one), read(&two));
        let (_, sender, text) = open_text_from_envelope(&us, &first["envelope"]).unwrap();
        assert_eq!(text, "secret words");
        assert_ne!(sender, second["envelope"]["sender_wire"].as_str().unwrap());
        let secret = hex::decode(first["secret"].as_str().unwrap()).unwrap();
        let own = identity_from_secret(IdentityAlgorithm::Secp256k1, &secret).unwrap();
        assert!(open_text_from_envelope(&own, &first["envelope"]).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_letter_without_a_connection_waits_and_there_is_an_end_to_it() {
        let dir = empty_dir("waits");
        let (_, to) = us();
        let path = keep(&dir, &to, "hello").unwrap();
        crate::rustls_init::ensure_rustls_crypto_provider();
        send_all_to(&dir, "ws://127.0.0.1:1/v1/ws");
        assert!(path.exists());
        for _ in 1..MOST_WAITING {
            keep(&dir, &to, "hello").unwrap();
        }
        assert!(keep(&dir, &to, "one too many").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
