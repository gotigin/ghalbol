//! A file with the person's contacts, to take them to another account. `docs/ACCOUNT_COPY.md`.
//!
//! Plain or locked, as the person chooses. The plain one is JSON that anybody can read.
//!
//! The locked one is `GBCONT1\0` and then parts as in [`crate::account_copy`]. The contacts are sealed with a key made
//! for this one file. The file holds that key twice: [`LOCK`] opens with the password chosen for the
//! file, and [`OWNER`] with the key of the account that made it, so the private key and its algorithm
//! open everything that is the person's, here too. No key of the account itself is in either file, and
//! nothing that says whose it is.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::account_copy::{open_json, read_parts, seal_json, write_parts};
use crate::contacts_v1::SavedContact;
use crate::keystore_v1::{self, KeystoreV1};
use crate::local_store::StoreKey;
use crate::public_key_util::normalize_contact_identity_wire;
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

/// The plain file. Unknown fields are ignored; a file of another version is refused.
#[derive(Serialize, Deserialize)]
struct Plain {
    ghalbol_contacts: u32,
    contacts: Vec<PlainPerson>,
}

const PLAIN_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct PlainPerson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    public_key: String,
    /// False for somebody who was blocked without having been added.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    added: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    blocked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    hide_address: bool,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_false(b: &bool) -> bool {
    !*b
}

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

pub(crate) fn write_plain(people: Vec<SavedContact>) -> Result<Vec<u8>, String> {
    let contacts = people
        .into_iter()
        .map(|c| PlainPerson {
            name: c.display_alias,
            public_key: c.public_key_hex,
            added: c.is_known,
            blocked: c.is_blocked,
            hide_address: c.hide_address,
        })
        .collect();
    let file = serde_json::to_vec_pretty(&Plain { ghalbol_contacts: PLAIN_VERSION, contacts }).map_err(|e| e.to_string())?;
    if file.len() > MAX_BYTES {
        return Err("contacts file exceeds size limit".into());
    }
    Ok(file)
}

/// All of a plain file, or an error when anything in it is not as it should be: somebody may have
/// changed it, or made it to deceive.
pub(crate) fn read_plain(file: &[u8]) -> Result<Vec<SavedContact>, String> {
    // Some editors put a byte order mark in front.
    let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    let plain: Plain = serde_json::from_slice(file).map_err(|_| NOT_CONTACTS)?;
    if plain.ghalbol_contacts != PLAIN_VERSION || file.len() > MAX_BYTES {
        return Err(NOT_CONTACTS.into());
    }
    let read = |c: PlainPerson| {
        Ok(SavedContact {
            display_alias: c.name.as_deref().and_then(crate::preferences_v1::sanitize_peer_display_alias),
            is_known: c.added,
            is_blocked: c.blocked,
            hide_address: c.hide_address,
            ..SavedContact::unknown(normalize_contact_identity_wire(&c.public_key).map_err(|_| NOT_CONTACTS)?)
        })
    };
    let all = plain.contacts.into_iter().map(read).collect::<Result<Vec<_>, String>>()?;
    Ok(people(all))
}

pub(crate) fn is_locked(file: &[u8]) -> bool {
    file.starts_with(MAGIC)
}

fn part(file: &[u8], kind: u8) -> Result<&[u8], String> {
    let parts = read_parts(MAGIC, file).ok_or(NOT_CONTACTS)?;
    Ok(parts.into_iter().find(|(k, _)| *k == kind).ok_or(NOT_CONTACTS)?.1)
}

/// An error for a file that holds no contacts, whatever password somebody has.
pub(crate) fn check(file: &[u8]) -> Result<(), String> {
    if !is_locked(file) {
        return read_plain(file).map(|_| ());
    }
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

/// Open a locked file with its password, or with the private key of the account that made it. The
/// algorithm need not be named: only the right one fits.
pub(crate) fn open(file: &[u8], typed: &str) -> Result<Vec<SavedContact>, String> {
    let lock: KeystoreV1 = serde_json::from_slice(part(file, LOCK)?).map_err(|_| NOT_CONTACTS)?;
    if let Ok((_, file_key)) = lock.unlock_and_name(typed) {
        return read_people(file, &file_key);
    }
    for algorithm in [IdentityAlgorithm::Secp256k1, IdentityAlgorithm::Ed25519, IdentityAlgorithm::EcdsaP256] {
        let Ok(secret) = keystore_v1::parse_secret_bytes_for_algorithm(algorithm, typed).map(Zeroizing::new) else {
            continue;
        };
        if let Ok(owner) = keystore_v1::identity_from_secret(algorithm, &secret)
            && let Some(people) = open_as_owner(file, &owner)
        {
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
    fn password_private_key_and_the_account_itself_open_a_locked_file() {
        for algorithm in [IdentityAlgorithm::Secp256k1, IdentityAlgorithm::Ed25519, IdentityAlgorithm::EcdsaP256] {
            let owner = account(algorithm);
            let file = write(&owner, &people(contacts()), "x").unwrap();
            assert!(is_locked(&file) && read_plain(&file).is_err());
            let key = keystore_v1::secret_key_hex_from_identity(&owner);
            assert_back(open(&file, "x").unwrap());
            assert_back(open(&file, &key).unwrap());
            assert_back(open_as_owner(&file, &owner).unwrap().unwrap());
            let other = account(algorithm);
            assert!(open_as_owner(&file, &other).is_none());
            for wrong in ["", "app", "xy", &keystore_v1::secret_key_hex_from_identity(&other)] {
                assert_eq!(open(&file, wrong).unwrap_err(), WRONG_PASSWORD);
            }
        }
    }

    fn assert_back(back: Vec<SavedContact>) {
        assert_eq!(back.len(), 2, "whoever only wrote stays out");
        let amina = back.iter().find(|c| c.public_key_hex == AMINA).unwrap();
        assert_eq!(amina.display_alias.as_deref(), Some("Amina"));
        assert!(amina.is_known && amina.hide_address && !amina.is_blocked);
        assert!(amina.last_message_preview.is_none() && amina.last_message_at_ms.is_none() && amina.unread_count == 0);
        let blocked = back.iter().find(|c| c.public_key_hex == BLOCKED).unwrap();
        assert!(blocked.is_blocked && !blocked.is_known);
    }

    #[test]
    fn a_plain_file_is_readable_and_holds_only_people() {
        let file = write_plain(people(contacts())).unwrap();
        assert!(!is_locked(&file) && check(&file).is_ok());
        assert_back(read_plain(&file).unwrap());
        assert_back(read_plain(&[&b"\xef\xbb\xbf"[..], &file].concat()).unwrap());
        let expected = json!({ "ghalbol_contacts": 1, "contacts": [
            { "name": "Amina", "public_key": AMINA, "hide_address": true },
            { "public_key": BLOCKED, "added": false, "blocked": true },
        ] });
        assert_eq!(serde_json::from_slice::<Value>(&file).unwrap(), expected);
    }

    #[test]
    fn a_plain_file_that_is_not_in_order_is_refused_whole() {
        let of = |version: Value, contacts: Value| json!({ "ghalbol_contacts": version, "contacts": contacts }).to_string();
        let good = json!({ "public_key": AMINA });
        assert_eq!(read_plain(of(json!(1), json!([good])).as_bytes()).unwrap().len(), 1);
        for bad in [
            of(json!(2), json!([good])),
            of(json!("1"), json!([good])),
            of(json!(1), json!({})),
            of(json!(1), json!([good, { "public_key": "02ff" }])),
            of(json!(1), json!([good, { "name": "Nobody" }])),
            of(json!(1), json!([{ "public_key": AMINA, "blocked": "yes" }])),
            of(json!(1), json!([good])) + "x",
            json!({ "contacts": [good] }).to_string(),
            "[]".into(),
            "[".repeat(100_000),
            String::new(),
        ] {
            assert_eq!(read_plain(bad.as_bytes()).unwrap_err(), NOT_CONTACTS, "{}", &bad[..bad.len().min(80)]);
        }
        let long = json!([{ "public_key": AMINA, "name": format!("A\n{}", "b".repeat(500)) }]);
        let name = read_plain(of(json!(1), long).as_bytes()).unwrap().remove(0).display_alias.unwrap();
        assert!(name.starts_with("A b") && name.len() <= 64, "a name is cut as when it is typed");
        assert!(read_plain(of(json!(1), json!([{ "public_key": AMINA, "added": false }])).as_bytes()).unwrap().is_empty());
    }

    #[test]
    fn a_locked_file_shows_nobody_and_a_damaged_one_is_refused() {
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
