//! Accounts that were put aside while the one in use is deleted, with the real identity keys.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use ghalbol_core::host::*;

const NS: &str = "com.ghalbol.debug";

fn open(password: &str) -> String {
    let key = unlock_with_options(NS, password, Some("secp256k1"), None).unwrap().public_key_hex;
    lock();
    key
}

fn new_account(password: &str) -> String {
    let key = start_over(NS, || unlock_with_options(NS, password, Some("secp256k1"), None)).unwrap().public_key_hex;
    set_local_display_name(NS, password).unwrap();
    lock();
    key
}

fn keystores(home: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(home).unwrap().flatten() {
        if entry.path().is_dir() {
            found.extend(keystores(&entry.path()));
        } else if entry.file_name().to_string_lossy().starts_with("keystore_v1.") && !entry.path().ends_with("keystore_v1.json.lock") {
            found.push(entry.path());
        }
    }
    found
}

#[test]
fn an_account_put_aside_takes_the_place_of_a_deleted_one() {
    let home = tempfile::TempDir::new().unwrap();
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_DATA_HOME", home.path().join("share"));
    }
    let first = open("first");
    set_ui_locale(NS, "de").unwrap();
    let second = new_account("second");
    new_account("third");

    // Not without its password, and only this one.
    assert!(delete_identity(NS, "second").is_err());
    assert!(!session_unlocked());
    assert_eq!(open("third").len(), first.len());
    delete_identity(NS, "third").unwrap();
    assert!(keystore_exists(NS) && !session_unlocked());
    assert!(other_account_here(NS), "the first is there too");
    assert_eq!(keystores(home.path()).len(), 2, "nothing is left of the deleted one");
    assert!(unlock_with_options(NS, "third", Some("secp256k1"), None).is_err(), "it does not come back");
    assert_eq!(unlock(NS, "second").unwrap().public_key_hex, second);
    assert_eq!(local_display_name(NS), "second", "with its settings");
    lock();
    assert_eq!(ui_locale(NS).as_deref(), Some("de"));

    delete_identity(NS, "second").unwrap();
    assert!(!other_account_here(NS));
    assert_eq!(open("first"), first);

    // As 1.3.0 left it, or an app that ended while the accounts changed.
    let fourth = new_account("fourth");
    let in_use = keystores(home.path()).into_iter().find(|p| p.ends_with("keystore_v1.json")).unwrap();
    std::fs::remove_file(&in_use).unwrap();
    std::fs::write(in_use.with_file_name("keystore_v1.aside-9999999999999.json"), "damaged").unwrap();
    start_over(NS, || {
        // Another window starts meanwhile.
        use_put_aside_at_start(NS);
        assert!(!keystore_exists(NS));
        Err("closed".into())
    })
    .unwrap_err();
    std::fs::remove_file(&in_use).ok();
    use_put_aside_at_start(NS);
    assert_ne!(open("first"), fourth);
    assert_eq!(open("first"), first);

    std::fs::remove_file(in_use.with_file_name("keystore_v1.aside-9999999999999.json")).ok();
    delete_identity(NS, "first").unwrap();
    use_put_aside_at_start(NS);
    assert!(!keystore_exists(NS), "all are deleted");
    assert!(keystores(home.path()).is_empty());
}
