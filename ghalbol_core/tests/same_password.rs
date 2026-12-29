//! Several accounts of this device with the same password, with the real identity keys.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use ghalbol_core::host::*;

const NS: &str = "com.ghalbol.debug";

/// The accounts that `password` opens, as `(public key, name)`.
fn choice(password: &str) -> Vec<(String, String)> {
    let all = accounts_with_password(NS, password);
    assert!(all.is_sorted_by(|a, b| a.used_at_ms >= b.used_at_ms), "the one used last comes first");
    all.into_iter().map(|a| (a.public_key_hex, a.name)).collect()
}

fn new_account(password: &str, name: &str) -> (String, String) {
    let open = || unlock_with_options(NS, password, Some("secp256k1"), None);
    let session = if keystore_exists(NS) { start_over(NS, open) } else { open() };
    set_local_display_name(NS, name).unwrap();
    (session.unwrap().public_key_hex, name.to_string())
}

#[test]
fn a_password_of_several_accounts_leaves_the_choice() {
    let home = tempfile::TempDir::new().unwrap();
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_DATA_HOME", home.path().join("share"));
    }
    let zara = new_account("one", "Zara");
    assert!(choice("one").is_empty(), "there is only one");
    assert!(!other_account_here(NS));
    let at_work = new_account("one", "Zara at work");
    add_contact(NS, &zara.0, Some("Zara")).unwrap();
    let third = new_account("three", "");
    lock();
    assert!(other_account_here(NS));
    for password in ["three", "wrong", ""] {
        assert!(choice(password).is_empty());
    }
    let others = other_accounts_with_password(NS, "one", "");
    assert_eq!(others.iter().map(|a| &a.public_key_hex).collect::<Vec<_>>(), [&at_work.0, &zara.0]);
    assert_eq!(others.iter().map(|a| a.contacts).collect::<Vec<_>>(), [1, 0]);
    assert_eq!(accounts_with_password(NS, "one").iter().map(|a| a.contacts).collect::<Vec<_>>(), [1, 0]);
    assert_eq!(choice("one"), [at_work.clone(), zara.clone()]);
    // Each brings its own settings, and the other one stays.
    for (chosen, other) in [(&zara, &at_work), (&at_work, &zara), (&zara, &at_work)] {
        assert_eq!(unlock_chosen(NS, "one", &chosen.0).unwrap().public_key_hex, chosen.0);
        assert_eq!(local_display_name(NS), chosen.1);
        lock();
        assert_eq!(choice("one"), [chosen.clone(), other.clone()]);
    }
    assert_eq!(unlock(NS, "one").unwrap().public_key_hex, zara.0, "the one used last opens at once");
    lock();
    assert!(unlock_chosen(NS, "wrong", &at_work.0).is_err());
    assert_eq!(unlock_with_options(NS, "three", None, None).unwrap().public_key_hex, third.0);
    lock();
    assert_eq!(choice("three"), [], "only the usual one");
    // Guessing is limited here too.
    for _ in 0..8 {
        assert!(reveal_secret(NS, "wrong").is_err());
    }
    assert!(choice("one").is_empty());
}
