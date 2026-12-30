//! An account copied on one device and put back on another, with the real identity key.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};

use ghalbol_core::host::{self, CopySource};
use serde_json::json;

const NS: &str = "com.ghalbol.debug";
const FRIEND: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
const PASSWORD: &str = "river lamp sofa";

/// Start as a device that never had the app.
fn new_device(home: &Path) -> PathBuf {
    host::lock();
    let _ = fs::remove_dir_all(home);
    fs::create_dir_all(home).unwrap();
    home.join("share").join(NS)
}

fn friend() -> host::RosterEntry {
    let roster = host::list_roster(NS).unwrap();
    assert_eq!(roster.len(), 1);
    roster.into_iter().next().unwrap()
}

fn texts() -> Vec<String> {
    host::load_transcript(NS, FRIEND, 50).unwrap().lines.into_iter().map(|l| l.text).collect()
}

/// What Android's backup agent does on install.
fn google_gives_back(data: &Path, saved: &[(&str, Vec<u8>)]) {
    fs::create_dir_all(data.join("copy")).unwrap();
    for (name, bytes) in saved {
        fs::write(data.join("copy").join(format!("found-{name}")), bytes).unwrap();
    }
}

#[test]
fn an_account_comes_back_on_a_new_device() {
    let root = tempfile::TempDir::new().unwrap();
    let home = root.path().join("home");
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join("share"));
    }
    let data = new_device(&home);

    // One contact and one chat, as an earlier version left them.
    let session = host::unlock_with_options(NS, PASSWORD, Some("ed25519"), None).unwrap();
    host::lock();
    let store = data.join("ghalbol");
    fs::create_dir_all(&store).unwrap();
    let contacts = json!({ NS: [{
        "public_key_hex": FRIEND, "display_alias": "Amina", "is_known": true, "hide_address": true,
        "last_message_preview": "see you at noon", "unread_count": 2,
    }]});
    let chats = json!({ NS: { FRIEND: [
        { "local_id": "1", "message_id": "m1", "text": "see you at noon", "outgoing": false,
          "delivery": "", "created_at_ms": 1_000 },
        { "local_id": "2", "message_id": "m2", "text": "yes", "outgoing": true,
          "delivery": "read", "created_at_ms": 2_000 },
    ]}});
    fs::write(store.join("contacts_v1.json"), contacts.to_string()).unwrap();
    fs::write(store.join("chat_transcript_v1.json"), chats.to_string()).unwrap();
    host::unlock(NS, PASSWORD).unwrap();
    host::set_local_display_name(NS, "Zara").unwrap();
    assert_eq!(texts(), ["see you at noon", "yes"]);

    // Messages are in unless the person takes them out; no copy without their choice.
    let status = host::copy_status(NS);
    assert!(status.messages && !status.google && status.file_at_ms.is_none());
    assert!(!data.join("copy").exists());
    let full_file = host::account_file(NS).unwrap();
    host::note_account_file_saved(NS).unwrap();
    assert_eq!(host::copy_status(NS).contacts_since_file, 0);
    host::set_copies(NS, true, true).unwrap();
    let google = ["account", "messages"].map(|n| (n, fs::read(data.join("copy").join(n)).unwrap()));
    host::set_copies(NS, true, false).unwrap();
    assert!(!data.join("copy/messages").exists());
    let small_file = host::account_file(NS).unwrap();
    let secret = host::reveal_secret(NS, PASSWORD).unwrap().lines().last().unwrap().to_string();

    // Nobody who stores a copy learns anything from it, not even whose it is.
    let key = session.public_key_hex.rsplit(':').next().unwrap().to_string();
    let bare = hex::decode(&key).unwrap();
    for file in [&full_file, &small_file, &google[0].1, &google[1].1] {
        let numbers = bare.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        for private in [b"Amina".as_slice(), b"noon", b"Zara", key.as_bytes(), &bare, numbers.as_bytes(), FRIEND.as_bytes()] {
            assert!(!file.windows(private.len()).any(|w| w == private));
        }
    }

    // The Google copy, with the password.
    let data = new_device(&home);
    assert_eq!(host::found_copy(NS), None);
    google_gives_back(&data, &google);
    assert!(host::found_copy(NS).unwrap() > 1_700_000_000_000);
    assert!(host::open_copy(NS, CopySource::Google, "wrong password").unwrap_err().contains("Wrong password"));
    assert!(!host::keystore_exists(NS));
    let back = host::open_copy(NS, CopySource::Google, PASSWORD).unwrap();
    assert_eq!(back.identity_wire, session.identity_wire);
    assert_eq!(friend().title, "Amina");
    assert_eq!(host::local_display_name(NS), "Zara");
    assert_eq!(texts(), ["see you at noon", "yes"]);
    assert!(!data.join("copy/found-account").exists());
    assert_eq!(host::found_copy(NS), None);
    // The file that was saved before is still known.
    assert!(host::copy_status(NS).file_at_ms.is_some());
    // The password still opens the app the next time.
    host::lock();
    host::unlock(NS, PASSWORD).unwrap();
    assert_eq!(texts().len(), 2);

    // Damaged messages don't keep the account away.
    let data = new_device(&home);
    let mut damaged = google.clone();
    let last = damaged[1].1.len() - 1;
    damaged[1].1[last] ^= 1;
    google_gives_back(&data, &damaged);
    host::open_copy(NS, CopySource::Google, PASSWORD).unwrap();
    assert_eq!(friend().title, "Amina");
    assert!(texts().is_empty());

    // The file without messages, by private key and algorithm alone.
    new_device(&home);
    let other = "11".repeat(32);
    let by_key = |secret: &str, algorithm: &str| {
        host::open_copy_with_private_key(NS, CopySource::File(small_file.clone()), secret, algorithm, "a new lamp sofa")
    };
    assert!(by_key(&other, "ed25519").unwrap_err().contains("different account"));
    assert!(by_key(&secret, "secp256k1").unwrap_err().contains("different account"));
    assert!(!host::keystore_exists(NS));
    assert_eq!(by_key(&secret, "ed25519").unwrap().identity_wire, session.identity_wire);
    assert_eq!(friend().title, "Amina");
    assert!(texts().is_empty());
    host::lock();
    host::unlock(NS, "a new lamp sofa").unwrap();
    // An account here already is never replaced.
    assert!(host::open_copy(NS, CopySource::File(full_file.clone()), PASSWORD).is_err());

    // The full file, and a backup of an earlier version.
    let old_backup = host::export_keystore(NS).unwrap();
    new_device(&home);
    host::open_copy(NS, CopySource::File(full_file), PASSWORD).unwrap();
    assert_eq!(texts(), ["see you at noon", "yes"]);
    // The person still has that file, so the app doesn't suggest saving another one.
    let status = host::copy_status(NS);
    assert!(status.file_at_ms.unwrap() > 1_700_000_000_000 && status.contacts_since_file == 0);
    new_device(&home);
    let old = host::open_copy(NS, CopySource::File(old_backup.clone().into_bytes()), "a new lamp sofa").unwrap();
    assert_eq!(old.identity_wire, session.identity_wire);
    assert_eq!(host::copy_status(NS).file_at_ms, None);
    new_device(&home);
    assert!(host::open_copy(NS, CopySource::File(b"a picture".to_vec()), PASSWORD).is_err());

    // The private key, as the app saves it, opens everything: the file, the Google copy, the backup of an
    // earlier version, and the data already on a device whose password is forgotten.
    let data = new_device(&home);
    host::open_copy(NS, CopySource::File(small_file.clone()), PASSWORD).unwrap();
    let text = host::open_key_text().unwrap();
    assert_eq!(text, host::reveal_secret(NS, PASSWORD).unwrap());
    let (hex, algorithm) = host::read_key_file(text.as_bytes()).unwrap();
    let other_key = format!("{}{}", if hex.starts_with('a') { "b" } else { "a" }, &hex[1..]);
    for source in [None, Some(CopySource::File(small_file.clone())), Some(CopySource::File(old_backup.clone().into_bytes()))] {
        assert!(host::key_fits(NS, source.as_ref(), &hex, algorithm));
        assert!(!host::key_fits(NS, source.as_ref(), &other_key, algorithm));
    }
    // The choice of copies is due until the person has gone on from it.
    assert!(!host::copies_offer_due(NS));
    host::copies_offer(NS, true);
    host::lock();
    host::unlock(NS, PASSWORD).unwrap();
    assert!(host::copies_offer_due(NS));
    host::copies_offer(NS, false);
    assert!(!host::copies_offer_due(NS));
    assert_eq!((hex.as_str(), algorithm.wire_id()), (secret.as_str(), "ed25519"));
    // Whoever starts anew meanwhile doesn't see the old account's people, and loses nothing.
    host::start_over(NS, || host::unlock(NS, "1")).unwrap();
    assert!(host::list_roster(NS).unwrap().is_empty());
    host::unlock_with_private_key(NS, &hex, algorithm.wire_id(), "2").unwrap();
    assert_eq!(friend().title, "Amina");
    // A file with a password that is still known, instead of the account here.
    let by_file = |password: &str| {
        host::start_over(NS, || host::open_copy(NS, CopySource::File(small_file.clone()), password))
    };
    assert!(by_file("wrong").is_err());
    host::unlock(NS, "2").unwrap();
    assert_eq!(by_file(PASSWORD).unwrap().identity_wire, session.identity_wire);
    assert_eq!(friend().title, "Amina");
    let old_backup = host::export_keystore(NS).unwrap();
    for source in [CopySource::File(small_file.clone()), CopySource::File(old_backup.into_bytes()), CopySource::Google] {
        let data = new_device(&home);
        google_gives_back(&data, &google);
        let back = host::open_copy_with_private_key(NS, source, &hex, algorithm.wire_id(), "3").unwrap();
        assert_eq!(back.identity_wire, session.identity_wire);
        host::lock();
        host::unlock(NS, "3").unwrap();
    }
    assert_eq!(friend().title, "Amina");
    drop(data);

    // Somebody who is blocked comes back blocked, from both copies.
    let data = new_device(&home);
    host::open_copy(NS, CopySource::File(small_file.clone()), PASSWORD).unwrap();
    assert!(!friend().is_blocked);
    host::set_blocked(NS, FRIEND, true).unwrap();
    host::set_copies(NS, true, true).unwrap();
    let blocked_google = ["account", "messages"].map(|n| (n, fs::read(data.join("copy").join(n)).unwrap_or_default()));
    let blocked_file = host::account_file(NS).unwrap();
    let data = new_device(&home);
    google_gives_back(&data, &blocked_google);
    host::open_copy(NS, CopySource::Google, PASSWORD).unwrap();
    assert!(friend().is_blocked);
    new_device(&home);
    host::open_copy(NS, CopySource::File(blocked_file.clone()), PASSWORD).unwrap();
    assert!(friend().is_blocked);
    // Also where the contact is here already: a block on either side stays.
    let keystore_is_lost = |data: &Path| {
        host::lock();
        fs::remove_file(data.join("keystore_v1.json")).unwrap();
        assert!(!host::keystore_exists(NS));
    };
    keystore_is_lost(&data);
    host::open_copy(NS, CopySource::File(small_file.clone()), PASSWORD).unwrap();
    assert!(friend().is_blocked);
    host::set_blocked(NS, FRIEND, false).unwrap();
    keystore_is_lost(&data);
    host::open_copy(NS, CopySource::File(blocked_file), PASSWORD).unwrap();
    assert!(friend().is_blocked);
    assert!(host::add_contact(NS, FRIEND, None).is_err());

    // Somebody who was removed stays away, and "Hide my address" for them is not forgotten.
    new_device(&home);
    host::open_copy(NS, CopySource::File(small_file.clone()), PASSWORD).unwrap();
    host::remove_contact(NS, FRIEND).unwrap();
    let removed_file = host::account_file(NS).unwrap();
    new_device(&home);
    host::open_copy(NS, CopySource::File(removed_file), PASSWORD).unwrap();
    assert!(host::list_roster(NS).unwrap().is_empty());
    host::add_contact(NS, FRIEND, None).unwrap();
    assert!(friend().hide_address);

    // Deleting the account takes the copy out of the Google backup.
    let data = new_device(&home);
    host::unlock_with_options(NS, PASSWORD, None, None).unwrap();
    host::set_copies(NS, true, true).unwrap();
    assert!(data.join("copy/account").exists());
    host::delete_identity(NS, PASSWORD).unwrap();
    assert!(!data.join("copy/account").exists());
}
