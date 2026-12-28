//! A file with the person's contacts, to take them to another account. `docs/ACCOUNT_COPY.md`.
//!
//! `GBCONT1\0` and then parts as in [`crate::account_copy`]. The contacts are sealed with a key made
//! for this one file. The file holds that key twice: [`LOCK`] opens with the password chosen for the
//! file, and [`OWNER`] with the key of the account that made it, so the private key and its algorithm
//! open everything that is the person's, here too. No key of the account itself is in the file, and
//! nothing that says whose it is.

use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::account_copy::{open_json, read_parts, seal_json, write_parts};
use crate::contacts_v1::SavedContact;
use crate::keystore_v1::{self, KeystoreV1};
use crate::local_store::StoreKey;
use crate::{DecryptedIdentity, IdentityAlgorithm};

const MAGIC: &[u8; 8] = b"GBCONT1\0";
const LOCK: u8 = 1;
const OWNER: u8 = 2;
const PEOPLE: u8 = 3;
const OWNER_LABEL: &str = "contacts-file-key";
const PEOPLE_LABEL: &str = "contacts-file";

/// About 20,000 contacts.
pub const MAX_BYTES: usize = 1024 * 1024;

pub(crate) const NOT_CONTACTS: &str = "That file holds no GhalBol contacts.";
const WRONG_PASSWORD: &str = "Wrong password, or the saved data is damaged.";

/// What goes into the file, and all that is read from one: who it is, their name, whether they are
/// added or blocked, and "Hide my address".
fn person(contact: SavedContact) -> SavedContact {
    SavedContact {
        display_alias: contact.display_alias,
        is_known: contact.is_known,
        is_blocked: contact.is_blocked,
        hide_address: contact.hide_address,
        ..SavedContact::unknown(contact.public_key_hex)
    }
}

/// People the owner added or blocked. Whoever only wrote is no contact.
pub(crate) fn people(contacts: Vec<SavedContact>) -> Vec<SavedContact> {
    contacts.into_iter().filter(|c| c.has_public_key() && (c.is_known || c.is_blocked)).map(person).collect()
}

pub(crate) fn write(owner: &DecryptedIdentity, people: &[SavedContact], password: &str) -> Result<Vec<u8>, String> {
    // A key pair that exists for this file only: the keystore format locks it with the password.
    let (mut lock, file_key) = crate::create_keystore_v1(password, None).map_err(|e| e.to_string())?;
    lock.identity_public_key.clear();
    let lock = serde_json::to_vec(&lock).map_err(|e| e.to_string())?;
    let secret = Zeroizing::new(keystore_v1::secret_key_hex_from_identity(&file_key));
    let for_owner = StoreKey::from_identity(owner).seal(OWNER_LABEL, secret.as_bytes()).map_err(|e| e.to_string())?;
    let list: Vec<Value> = people.iter().map(SavedContact::to_json).collect();
    let sealed = seal_json(&StoreKey::from_identity(&file_key), PEOPLE_LABEL, &json!({ "contacts": list }))?;
    let file = write_parts(MAGIC, &[(LOCK, &lock), (OWNER, &for_owner), (PEOPLE, &sealed)]);
    if file.len() > MAX_BYTES {
        return Err("contacts file exceeds size limit".into());
    }
    Ok(file)
}

fn part(file: &[u8], kind: u8) -> Result<&[u8], String> {
    let parts = read_parts(MAGIC, file).ok_or(NOT_CONTACTS)?;
    Ok(parts.into_iter().find(|(k, _)| *k == kind).ok_or(NOT_CONTACTS)?.1)
}

/// An error for a file that no password could open.
pub(crate) fn check(file: &[u8]) -> Result<(), String> {
    part(file, LOCK).and(part(file, PEOPLE)).map(|_| ())
}

fn read_people(file: &[u8], file_key: &DecryptedIdentity) -> Result<Vec<SavedContact>, String> {
    let root = open_json(&StoreKey::from_identity(file_key), PEOPLE_LABEL, part(file, PEOPLE)?)?;
    let list = root["contacts"].as_array().ok_or(NOT_CONTACTS)?;
    Ok(people(list.iter().filter_map(SavedContact::from_json).collect()))
}

/// Open it as the account that made it. `None` for any other account.
pub(crate) fn open_as_owner(file: &[u8], owner: &DecryptedIdentity) -> Option<Result<Vec<SavedContact>, String>> {
    let sealed = part(file, OWNER).ok()?.to_vec();
    let secret = Zeroizing::new(StoreKey::from_identity(owner).open(OWNER_LABEL, sealed).ok()?);
    let secret = Zeroizing::new(hex::decode(secret.as_slice()).ok()?);
    let file_key = keystore_v1::identity_from_secret(IdentityAlgorithm::Secp256k1, &secret).ok()?;
    Some(read_people(file, &file_key))
}

/// Open it with its password, or with the recovery code of the account that made it.
pub(crate) fn open(file: &[u8], typed: &str) -> Result<Vec<SavedContact>, String> {
    check(file)?;
    let lock: KeystoreV1 = serde_json::from_slice(part(file, LOCK)?).map_err(|_| NOT_CONTACTS)?;
    if let Ok((_, file_key)) = lock.unlock_and_name(typed) {
        return read_people(file, &file_key);
    }
    if let Ok((secret, algorithm)) = crate::recovery_code::read(typed) {
        let secret = keystore_v1::parse_secret_bytes_for_algorithm(algorithm, &secret).map_err(|e| e.to_string())?;
        let owner = keystore_v1::identity_from_secret(algorithm, &secret).map_err(|e| e.to_string())?;
        if let Some(people) = open_as_owner(file, &owner) {
            return people;
        }
    }
    Err(WRONG_PASSWORD.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AMINA: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
    const BLOCKED: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
    const WROTE_ONCE: &str = "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9";

    fn contacts() -> Vec<SavedContact> {
        let of = |key: &str| SavedContact::unknown(key.into());
        vec![
            SavedContact {
                display_alias: Some("Amina".into()),
                is_known: true,
                hide_address: true,
                last_message_preview: Some("see you at noon".into()),
                last_message_at_ms: Some(5),
                unread_count: 3,
                ..of(AMINA)
            },
            SavedContact { is_blocked: true, ..of(BLOCKED) },
            SavedContact { last_message_at_ms: Some(5), ..of(WROTE_ONCE) },
        ]
    }

    fn account(algorithm: IdentityAlgorithm) -> DecryptedIdentity {
        keystore_v1::create_keystore_v1_with_algorithm("app", algorithm, None).unwrap().1
    }

    #[test]
    fn password_recovery_code_and_the_account_itself_open_the_file() {
        let owner = account(IdentityAlgorithm::Ed25519);
        let file = write(&owner, &people(contacts()), "x").unwrap();
        let code = crate::recovery_code::write(&owner).unwrap();
        for back in [open(&file, "x"), open(&file, &code), open_as_owner(&file, &owner).unwrap()] {
            let back = back.unwrap();
            assert_eq!(back.len(), 2, "whoever only wrote stays out");
            let amina = back.iter().find(|c| c.public_key_hex == AMINA).unwrap();
            assert_eq!(amina.display_alias.as_deref(), Some("Amina"));
            assert!(amina.is_known && amina.hide_address && !amina.is_blocked);
            assert!(amina.last_message_preview.is_none() && amina.last_message_at_ms.is_none() && amina.unread_count == 0);
            let blocked = back.iter().find(|c| c.public_key_hex == BLOCKED).unwrap();
            assert!(blocked.is_blocked && !blocked.is_known);
        }
        let other = account(IdentityAlgorithm::Secp256k1);
        assert!(open_as_owner(&file, &other).is_none());
        for wrong in ["", "app", "xy", &crate::recovery_code::write(&other).unwrap()] {
            assert_eq!(open(&file, wrong).unwrap_err(), WRONG_PASSWORD);
        }
    }

    #[test]
    fn the_file_shows_nobody_and_a_damaged_one_is_refused() {
        let owner = account(IdentityAlgorithm::Secp256k1);
        let file = write(&owner, &people(contacts()), "x").unwrap();
        let secret = keystore_v1::secret_key_hex_from_identity(&owner);
        for private in [&b"Amina"[..], AMINA.as_bytes(), &hex::decode(AMINA).unwrap(), owner.public_key_bytes(),
            owner.public_key_hex().as_bytes(), secret.as_bytes(), &hex::decode(&secret).unwrap()] {
            assert!(!file.windows(private.len()).any(|w| w == private));
        }
        assert!(check(&file).is_ok());
        for cut in [0, 7, 8, 12, file.len() - 1] {
            assert_eq!(check(&file[..cut]).unwrap_err(), NOT_CONTACTS, "{cut}");
        }
        assert!(check(b"GBCOPY1\0").is_err() && check(b"a picture").is_err());
        let mut bent = file;
        *bent.last_mut().unwrap() ^= 1;
        assert!(open(&bent, "x").is_err());
    }
}
