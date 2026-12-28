//! The private key and its algorithm as plain text: what the app shows, copies and saves as a file,
//! and reads back from a file or a paste. `docs/IDENTITY.md` § Private key.
//!
//! The words around the two are in the person's language and may be changed, so reading looks only
//! for the 64 hex digits and the name of the algorithm.

use zeroize::Zeroizing;

use crate::IdentityAlgorithm;

/// A file that was edited is still small.
const MAX_BYTES: usize = 16 * 1024;
const HEX: usize = 64;
const ALGORITHMS: [IdentityAlgorithm; 3] =
    [IdentityAlgorithm::Secp256k1, IdentityAlgorithm::Ed25519, IdentityAlgorithm::EcdsaP256];

pub(crate) fn write(secret_hex: &str, algorithm: IdentityAlgorithm) -> String {
    // The key comes last: some words begin with a letter that is a hex digit as well.
    format!("Anyone with this key can control this account.\n\nAlgorithm: {}\n\n{secret_hex}", algorithm.wire_id())
}

/// The only key in `text`.
fn key_in(text: &str) -> Option<&str> {
    let mut keys = text.split(|c: char| !c.is_ascii_hexdigit()).filter(|part| part.len() == HEX);
    let key = keys.next()?;
    keys.next().is_none().then_some(key)
}

/// The private key (hex) and its algorithm. `None` unless there is exactly one of each.
pub fn read(text: &str) -> Option<(Zeroizing<String>, IdentityAlgorithm)> {
    let key = key_in(text)?;
    let words = Zeroizing::new(text.replace(key, " ").to_lowercase());
    let mut named = ALGORITHMS.into_iter().filter(|a| words.contains(a.wire_id()));
    let algorithm = named.next()?;
    named.next().is_none().then(|| (Zeroizing::new(key.to_lowercase()), algorithm))
}

/// As [`read`], from a file. Windows editors may save it as UTF-16.
pub fn read_file(bytes: &[u8]) -> Option<(Zeroizing<String>, IdentityAlgorithm)> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let wide = |unit: fn([u8; 2]) -> u16| {
        let units = Zeroizing::new(bytes[2..].chunks_exact(2).map(|two| unit([two[0], two[1]])).collect::<Vec<u16>>());
        String::from_utf16(&units).ok()
    };
    let text = Zeroizing::new(match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes)?,
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes)?,
        _ => std::str::from_utf8(bytes).ok()?.to_string(),
    });
    read(&text)
}

/// Whose key was typed or pasted. The algorithm may be missing: then each of them is one.
pub(crate) fn owners(typed: &str) -> Vec<crate::DecryptedIdentity> {
    let found = match read(typed) {
        Some((key, algorithm)) => vec![(key, algorithm)],
        None => key_in(typed).map_or(Vec::new(), |key| ALGORITHMS.map(|a| (Zeroizing::new(key.to_string()), a)).into()),
    };
    let owner = |(key, algorithm): (Zeroizing<String>, IdentityAlgorithm)| {
        let secret = Zeroizing::new(crate::keystore_v1::parse_secret_bytes_for_algorithm(algorithm, &key).ok()?);
        crate::keystore_v1::identity_from_secret(algorithm, &secret).ok()
    };
    found.into_iter().filter_map(owner).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0b30557a9fc4e90e33587da2c7ec11365b80a5caef14395e83a8cdf2173c6186";

    #[test]
    fn what_the_app_saves_is_read_back_in_every_language_and_editor() {
        for algorithm in ALGORITHMS {
            let english = write(KEY, algorithm);
            for language in crate::i18n::LANGUAGES {
                let text = crate::i18n::shown(language.code, &english);
                for text in [text.clone(), text.replace('\n', "\r\n"), text.replace('\n', " "), format!("\u{feff}{text}\n"), text.to_uppercase()] {
                    let (key, which) = read_file(text.as_bytes()).unwrap_or_else(|| panic!("{}: {text}", language.code));
                    assert_eq!((key.as_str(), which), (KEY, algorithm));
                }
                let little: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
                let big: Vec<u8> = [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect();
                assert!(read_file(&little).is_some() && read_file(&big).is_some());
            }
        }
    }

    #[test]
    fn anything_that_is_not_one_key_with_its_algorithm_is_no_key_file() {
        let good = write(KEY, IdentityAlgorithm::Ed25519);
        for text in [
            String::new(),
            KEY.to_string(),
            good.replace(KEY, &KEY[1..]),
            good.replace(KEY, &format!("{KEY}a")),
            format!("{good}\n{KEY}"),
            format!("{good} secp256k1"),
            good.replace("ed25519", "rsa"),
            "x".repeat(MAX_BYTES + 1),
        ] {
            assert!(read_file(text.as_bytes()).is_none(), "{text}");
        }
        assert!(read_file(&[0xFF]).is_none() && read_file(&[0xFF, 0xFE]).is_none() && read_file(b"\x00\xFF\x01").is_none());
        assert_eq!((owners(KEY).len(), owners(&good).len(), owners("my password").len()), (3, 1, 0));
    }
}
