//! An account with thousands of contacts stays quick, and nobody is lost or doubled.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use ghalbol_core::host::{self, CopySource, ImportedContacts};
use rand_core::{OsRng, RngCore};
use serde_json::json;

const NS: &str = "com.ghalbol.debug";
const PEOPLE: usize = 5000;
/// Far above what it takes, and far below what comparing everybody with everybody would.
const QUICK: Duration = Duration::from_secs(20);

/// A key of each kind in turn.
fn somebody(n: usize) -> String {
    let mut secret = [0u8; 32];
    OsRng.fill_bytes(&mut secret);
    secret[0] = 0; // Valid for every curve.
    match n % 3 {
        0 => {
            let secp = secp256k1::Secp256k1::new();
            let key = secp256k1::SecretKey::from_byte_array(secret).unwrap().public_key(&secp);
            hex::encode(key.serialize())
        }
        1 => {
            let key = ed25519_dalek::SigningKey::from_bytes(&secret).verifying_key();
            format!("ed25519:{}", hex::encode(key.to_bytes()))
        }
        _ => {
            let key = p256::ecdsa::SigningKey::from_slice(&secret).unwrap().verifying_key().to_encoded_point(false);
            format!("ecdsa-p256:{}", hex::encode(key.as_bytes()))
        }
    }
}

fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = work();
    let took = start.elapsed();
    eprintln!("{what}: {took:?}");
    assert!(took < QUICK, "{what} took {took:?}");
    out
}

#[test]
fn five_thousand_people() {
    let home = tempfile::TempDir::new().unwrap();
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_DATA_HOME", home.path().join("share"));
    }
    let n: usize = std::env::var("PEOPLE").ok().and_then(|n| n.parse().ok()).unwrap_or(PEOPLE);
    host::unlock_with_options(NS, "a", None, None).unwrap();

    let keys: Vec<String> = (0..n).map(somebody).collect();
    let is_blocked = |i: usize| i % 10 == 3;
    let mut people: Vec<_> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| json!({ "name": format!("Person {i}"), "public_key": key, "blocked": is_blocked(i) }))
        .collect();
    // The first one twice: still one person.
    people.push(json!({ "name": "Again", "public_key": keys[0].to_uppercase() }));
    let file = serde_json::to_vec(&json!({ "ghalbol_contacts": 1, "contacts": people })).unwrap();

    let first = timed("import", || host::import_contacts(NS, &file, "").unwrap());
    assert_eq!(first, ImportedContacts { added: n, already_here: 1, new_to_them: true });
    let again = timed("import again", || host::import_contacts(NS, &file, "").unwrap());
    assert_eq!(again, ImportedContacts { added: 0, already_here: n + 1, new_to_them: false });

    let check = |what: &str| {
        let roster = timed(what, || host::list_roster(NS).unwrap());
        assert_eq!(roster.len(), n);
        let by_key: std::collections::HashMap<_, _> = roster.iter().map(|r| (r.public_key_hex.as_str(), r)).collect();
        for (i, key) in keys.iter().enumerate() {
            let person = by_key[key.as_str()];
            assert_eq!((person.title.as_str(), person.is_blocked), (format!("Person {i}").as_str(), is_blocked(i)));
        }
    };
    check("list");
    timed("search", || host::search_messages(NS, "word", 60).unwrap());
    timed("delivery state", || host::delivery_state(NS));
    timed("rename 20 people", || {
        for (i, key) in keys.iter().enumerate().take(20) {
            host::rename_contact(NS, key, &format!("Person {i}")).unwrap();
        }
    });
    let copy = timed("account file", || host::account_file(NS).unwrap());
    let (plain, exported) = timed("export", || host::export_contacts(NS, None).unwrap());
    assert_eq!(exported, n);
    assert!(plain.len() <= host::MAX_CONTACTS_FILE_BYTES);

    host::lock();
    timed("unlock", || host::unlock_with_options(NS, "a", None, None).unwrap());
    check("list after unlock");
    host::delete_identity(NS, "a").unwrap();
    timed("account file back", || host::open_copy(NS, CopySource::File(copy), "a").unwrap());
    check("list after restore");
}
