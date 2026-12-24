//! The name a device uses on the local network.
//!
//! It is new for every announcement: a random part, and a check value over that part and the
//! identity. People who know the identity can recompute the check value; for everyone else two
//! names of one device have nothing in common.

use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

use crate::public_key_util::normalize_contact_identity_wire;

const DOMAIN: &[u8] = b"ghalbol_connect_v1/lan-name";
const RANDOM_LEN: usize = 12;
const CHECK_LEN: usize = 16;
/// Hex characters of a whole name; a DNS label holds at most 63.
const NAME_CHARS: usize = 2 * (RANDOM_LEN + CHECK_LEN);

fn check_value(random: &[u8], identity_wire: &str) -> Result<[u8; CHECK_LEN], String> {
    let wire = normalize_contact_identity_wire(identity_wire)?;
    let mut h = Sha256::new();
    h.update(DOMAIN);
    h.update(random);
    h.update(wire.as_bytes());
    let mut out = [0u8; CHECK_LEN];
    out.copy_from_slice(&h.finalize()[..CHECK_LEN]);
    Ok(out)
}

/// A fresh name for `identity_wire`.
pub fn new_lan_name(identity_wire: &str) -> Result<String, String> {
    let mut random = [0u8; RANDOM_LEN];
    OsRng.fill_bytes(&mut random);
    let check = check_value(&random, identity_wire)?;
    Ok(hex::encode(random) + &hex::encode(check))
}

/// Who of `identities` announced `name`.
pub fn owner_of_lan_name<'a>(
    name: &str,
    mut identities: impl Iterator<Item = &'a String>,
) -> Option<&'a String> {
    if name.len() != NAME_CHARS {
        return None;
    }
    let bytes = hex::decode(name).ok()?;
    let (random, check) = bytes.split_at(RANDOM_LEN);
    identities.find(|wire| check_value(random, wire).is_ok_and(|c| c == check))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIRE: &str = "0220899663decabbb1b9f19c2e7baa610e123badd98cfe6e43484f941c45a36d0c";

    #[test]
    fn contacts_recognise_every_name_and_names_share_nothing() {
        let other = crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let contacts = vec![other.clone(), WIRE.to_string()];
        let (a, b) = (new_lan_name(WIRE).unwrap(), new_lan_name(WIRE).unwrap());
        assert!(a.len() <= 63);
        assert_ne!(a[..2 * RANDOM_LEN], b[..2 * RANDOM_LEN]);
        assert_ne!(a[2 * RANDOM_LEN..], b[2 * RANDOM_LEN..]);
        for name in [&a, &b, &a.to_uppercase()] {
            assert_eq!(owner_of_lan_name(name, contacts.iter()), Some(&contacts[1]));
            assert_eq!(owner_of_lan_name(name, contacts[..1].iter()), None);
        }
    }

    #[test]
    fn same_name_owner_for_all_spellings_of_an_identity() {
        let spelled = vec![format!("secp256k1:{}", WIRE.to_uppercase())];
        let name = new_lan_name(WIRE).unwrap();
        assert_eq!(owner_of_lan_name(&name, spelled.iter()), Some(&spelled[0]));
    }

    #[test]
    fn foreign_names_have_no_owner() {
        let contacts = vec![WIRE.to_string()];
        for name in ["", "printer", &"g".repeat(NAME_CHARS), &"0".repeat(NAME_CHARS), &"é".repeat(28)] {
            assert_eq!(owner_of_lan_name(name, contacts.iter()), None);
        }
    }
}
