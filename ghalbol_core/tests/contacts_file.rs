//! Contacts taken from an old account to a new one, with the real identity keys.
//! Its own test binary: it sets the process-wide data folder and session.
#![cfg(target_os = "linux")]

use ghalbol_core::host::{self, ImportedContacts};

const NS: &str = "com.ghalbol.debug";
const AMINA: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
const BORIS: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
const CLARA: &str = "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9";

fn person(key: &str) -> host::RosterEntry {
    let roster = host::list_roster(NS).unwrap();
    assert_eq!(roster.iter().filter(|c| c.public_key_hex == key).count(), 1);
    roster.into_iter().find(|c| c.public_key_hex == key).unwrap()
}

fn counts(added: usize, already_here: usize, new_to_them: bool) -> ImportedContacts {
    ImportedContacts { added, already_here, new_to_them }
}

#[test]
fn a_new_account_gets_the_contacts_of_the_old_one() {
    let home = tempfile::TempDir::new().unwrap();
    // SAFETY: the only test in this binary, before any thread is started.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_DATA_HOME", home.path().join("share"));
    }

    let old = host::unlock_with_options(NS, "old", Some("ed25519"), None).unwrap().identity_wire;
    assert_eq!(host::contacts_to_export(NS), 0);
    host::add_contact(NS, AMINA, Some("Amina")).unwrap();
    host::add_contact(NS, BORIS, Some("Boris")).unwrap();
    host::set_blocked(NS, BORIS, true).unwrap();
    host::set_contact_hide_address(NS, AMINA, true).unwrap();
    assert!(host::export_contacts(NS, Some(" ")).is_err());
    let (file, n) = host::export_contacts(NS, Some("f")).unwrap();
    assert_eq!((n, host::contacts_to_export(NS)), (2, 2));
    host::check_contacts_file(&file).unwrap();
    assert!(host::check_account_file(&file).is_err(), "it is no account");
    assert!(host::check_contacts_file(&host::account_file(NS).unwrap()).is_err());
    let key = host::reveal_secret(NS, "old").unwrap();
    let (plain, n) = host::export_contacts(NS, None).unwrap();
    assert!(n == 2 && !host::contacts_file_needs_password(&plain) && host::check_account_file(&plain).is_err());
    let readable = String::from_utf8(plain.clone()).unwrap();
    assert!(readable.contains("Amina") && !readable.contains(&key) && !readable.contains(&old));
    assert_eq!(host::import_contacts(NS, &plain, "").unwrap(), counts(0, 2, false));

    // Where it comes from: no password, nothing to add. Somebody who was removed comes back.
    assert!(!host::contacts_file_needs_password(&file));
    assert_eq!(host::import_contacts(NS, &file, "").unwrap(), counts(0, 2, false));
    host::remove_contact(NS, AMINA).unwrap();
    assert_eq!(host::import_contacts(NS, &file, "").unwrap(), counts(1, 1, false));
    assert_eq!(person(AMINA).title, "Amina");
    host::delete_identity(NS, "old").unwrap();

    // The new account knows somebody already, under another name, and has the old account as a contact.
    let new = host::unlock_with_options(NS, "new", None, None).unwrap().identity_wire;
    host::add_contact(NS, AMINA, Some("My sister")).unwrap();
    host::add_contact(NS, CLARA, None).unwrap();
    assert!(host::contacts_file_needs_password(&file));
    assert!(host::import_contacts(NS, &file, "new").unwrap_err().contains("Wrong password"));
    assert_eq!(host::list_roster(NS).unwrap().len(), 2);
    assert_eq!(host::import_contacts(NS, &file, &key).unwrap(), counts(1, 1, true));
    assert_eq!(host::import_contacts(NS, &file, "f").unwrap(), counts(0, 2, true), "a second time");
    assert_eq!(host::list_roster(NS).unwrap().len(), 3);
    assert_eq!((person(AMINA).title.as_str(), person(AMINA).hide_address), ("My sister", true));
    assert!(person(BORIS).is_blocked && person(BORIS).title == "Boris");
    assert!(host::add_contact(NS, BORIS, None).is_err(), "a block is not lifted");
    assert!(!person(CLARA).is_blocked);

    // Nobody becomes a contact of themselves.
    host::add_contact(NS, &old, Some("Me, before")).unwrap();
    let (file, n) = host::export_contacts(NS, Some("g")).unwrap();
    assert_eq!(n, 4);
    let (plain, _) = host::export_contacts(NS, None).unwrap();
    host::start_over(NS, || host::unlock_with_options(NS, "third", None, None)).unwrap();
    assert!(host::list_roster(NS).unwrap().is_empty());
    host::add_contact(NS, &new, None).unwrap();
    let (with_new, _) = host::export_contacts(NS, Some("h")).unwrap();
    assert_eq!(host::import_contacts(NS, &file, "g").unwrap(), counts(4, 0, true));
    host::lock();
    assert!(host::import_contacts(NS, &file, "g").is_err(), "only into an open account");
    assert!(host::import_contacts(NS, &plain, "").is_err() && host::export_contacts(NS, None).is_err());
    host::unlock_with_options(NS, "new", None, None).unwrap();
    assert_eq!(host::import_contacts(NS, &with_new, "h").unwrap(), counts(0, 0, true));

    // The same with a plain file. A block in it counts, and names stay.
    host::start_over(NS, || host::unlock_with_options(NS, "fourth", None, None)).unwrap();
    host::add_contact(NS, AMINA, Some("A.")).unwrap();
    assert_eq!(host::import_contacts(NS, &plain, "").unwrap(), counts(3, 1, true));
    assert_eq!(host::import_contacts(NS, &plain, "").unwrap(), counts(0, 4, false));
    assert_eq!(person(AMINA).title, "A.");
    assert!(person(BORIS).is_blocked && !person(CLARA).is_blocked);
}
