//! What earlier versions saved unencrypted, opened by this version with the real identity key.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ghalbol_core::host;
use serde_json::json;

const NS: &str = "com.ghalbol.debug";
const PEER: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
/// Text that must not be findable anywhere on disk afterwards.
const PRIVATE: [&str; 7] = [
    "Amina",
    "see you at noon",
    "At the shop",
    "Bilal",
    "passport",
    "picture-bytes",
    "voice-bytes",
];

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            out.extend(files_under(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

fn leaks(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for file in files_under(dir) {
        let raw = fs::read(&file).unwrap_or_default();
        for text in PRIVATE {
            if file.to_string_lossy().contains(text)
                || raw.windows(text.len()).any(|w| w == text.as_bytes())
            {
                found.push(format!("{text} in {}", file.display()));
            }
        }
    }
    found
}

fn first_message() -> String {
    host::load_transcript(NS, PEER, 50).unwrap().lines[0].text.clone()
}

#[test]
fn earlier_data_is_encrypted_on_unlock_and_stays_readable() {
    let home = tempfile::TempDir::new().unwrap();
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_DATA_HOME", home.path().join("share"));
    }
    let data = home.path().join("share").join(NS);
    let store = data.join("ghalbol");
    let photo = store.join("attach/downloads/m2-passport.jpg");
    let voice = store.join("voice/m3.opus");
    for (path, bytes) in [
        (&photo, "picture-bytes"),
        (&voice, "voice-bytes"),
        (&store.join("voice/m3.wav"), "voice-bytes"),
        (&store.join("attach/outgoing/17-ab/passport.pdf"), "picture-bytes"),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let contacts = json!({ NS: [{
        "public_key_hex": PEER, "display_alias": "Amina", "is_known": true,
        "last_message_preview": "see you at noon", "unread_count": 1, "hide_address": true,
    }]});
    let chats = json!({ NS: { PEER: [
        { "local_id": "m1", "message_id": "m1", "text": "see you at noon", "outgoing": false,
          "delivery": "delivered", "created_at_ms": 1 },
        { "local_id": "m2", "message_id": "m2", "text": "file", "outgoing": false,
          "delivery": "delivered", "created_at_ms": 2, "msg_kind": "attachment_offer",
          "file_name": "passport.jpg", "local_path": photo },
    ]}});
    let prefs = json!({
        "format_version": 1, "availability_status": "At the shop",
        "local_display_name": "Bilal", "ui_locale": "en", "hide_address": true,
    });
    fs::write(store.join("contacts_v1.json"), contacts.to_string()).unwrap();
    fs::write(store.join("chat_transcript_v1.json"), chats.to_string()).unwrap();
    fs::write(store.join("chat_transcript_v1.json.tmp"), "{\"cut off see you at noon").unwrap();
    fs::write(data.join("preferences_v1.json"), prefs.to_string()).unwrap();
    assert!(!leaks(home.path()).is_empty());

    host::unlock_with_options(NS, "first password", None, None).unwrap();
    // Photos and files are moved on their own thread.
    let until = Instant::now() + Duration::from_secs(20);
    while !leaks(home.path()).is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(leaks(home.path()), Vec::<String>::new());

    let check_hidden = |everyone: bool, contact: bool| {
        assert_eq!(host::hide_address(NS), everyone);
        assert_eq!(host::list_roster(NS).unwrap()[0].hide_address, contact);
    };
    let check = || {
        assert_eq!(host::list_roster(NS).unwrap().len(), 1);
        check_hidden(true, true);
        assert_eq!(first_message(), "see you at noon");
        assert_eq!(host::local_display_name(NS), "Bilal");
        assert_eq!(host::ui_locale(NS).as_deref(), Some("en"));
    };
    check();

    // Saving a photo is the person's own choice to have it unencrypted, in Downloads.
    host::save_attachment(photo.to_str().unwrap()).unwrap();
    let saved = home.path().join("Downloads/m2-passport.jpg");
    assert_eq!(fs::read(&saved).unwrap(), b"picture-bytes");
    fs::remove_file(&saved).unwrap();

    // Logged out: nothing opens, and settings needed before unlock still work without losing the rest.
    host::lock();
    assert!(host::list_roster(NS).is_err());
    assert!(host::load_transcript(NS, PEER, 50).is_err());
    assert!(host::save_attachment(photo.to_str().unwrap()).is_err());
    assert_eq!(host::local_display_name(NS), "");
    assert!(host::hide_address(NS));
    assert!(host::set_hide_address(NS, false).is_err());
    host::set_ui_locale(NS, "en").unwrap();
    assert!(host::unlock(NS, "wrong password").is_err());
    assert!(host::list_roster(NS).is_err());

    // A copy opened in another app and left by a killed run goes before any password is entered.
    let opened = store.join("open/0a1b/passport.jpg");
    fs::create_dir_all(opened.parent().unwrap()).unwrap();
    fs::write(&opened, "picture-bytes").unwrap();
    host::remove_opened_copies();
    assert!(!opened.exists());

    // A new password opens the same data, now and after the next start.
    host::unlock(NS, "first password").unwrap();
    check();
    host::change_password(NS, "first password", "second password").unwrap();
    check();
    host::lock();
    host::unlock(NS, "second password").unwrap();
    check();
    assert_eq!(leaks(home.path()), Vec::<String>::new());

    // Forgotten password: the private key and its algorithm are enough.
    let shown = host::reveal_secret(NS, "second password").unwrap();
    let key = shown.lines().last().unwrap().to_string();
    let algorithm = host::unlocked_algorithm().unwrap();
    host::lock();
    assert_eq!(host::stored_algorithm(NS), Some(algorithm.clone()));
    let other_key = "11".repeat(32);
    assert!(host::unlock_with_private_key(NS, &other_key, &algorithm, "third password").is_err());
    assert!(host::reveal_secret(NS, "second password").is_ok());
    host::unlock_with_private_key(NS, &key, &algorithm, "third password").unwrap();
    check();
    host::lock();
    assert!(host::reveal_secret(NS, "second password").is_err());
    host::unlock(NS, "third password").unwrap();
    check();
    host::lock();

    // The app's data on a new device, in another folder and without the keystore.
    let new_home = tempfile::TempDir::new().unwrap();
    let new_data = new_home.path().join("other-user").join(NS);
    for file in files_under(&data) {
        if !file.file_name().unwrap().to_string_lossy().starts_with("keystore_v1") {
            let to = new_data.join(file.strip_prefix(&data).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(&file, to).unwrap();
        }
    }
    fs::remove_dir_all(&data).unwrap();
    // SAFETY: no thread of this test reads the environment now.
    unsafe { std::env::set_var("XDG_DATA_HOME", new_home.path().join("other-user")) };
    assert!(!host::keystore_exists(NS));
    host::unlock_with_options(NS, "new device", Some(&algorithm), Some(&key)).unwrap();
    check();
    host::save_attachment(photo.to_str().unwrap()).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), b"picture-bytes");

    // "Hide my address" switched off stays off too, for everyone and for the contact separately.
    host::set_hide_address(NS, false).unwrap();
    check_hidden(false, true);
    host::set_contact_hide_address(NS, PEER, false).unwrap();
    host::lock();
    host::set_ui_locale(NS, "hi").unwrap();
    host::unlock(NS, "new device").unwrap();
    check_hidden(false, false);
    host::lock();
}
