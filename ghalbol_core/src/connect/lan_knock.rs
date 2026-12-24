//! What comes before the Noise handshake on a local network connection.
//!
//! The caller shows that it is a contact before the called device says who it is. To anyone else
//! the connection only closes.
//!
//! 1. Called device: 32 random bytes.
//! 2. Caller: frame sealed to the called identity with a fresh handshake key, the caller's
//!    identity and its signature over both sides' values.
//!
//! The Noise handshake that follows needs the handshake key, so only the two of them can run it.

use rand_core::{OsRng, RngCore};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::DecryptedIdentity;
use crate::identity::Identity;
use crate::offline_seal_v1::{open_sealed_for_identity, seal_to_identity_public};
use crate::public_key_util::normalize_contact_identity_wire;

const SIGN_DOMAIN: &[u8] = b"ghalbol_connect_v1/lan-knock";
/// Read from people we know nothing about yet, so keep it small.
const MAX_KNOCK_BYTES: usize = 2048;

pub type HandshakeKey = [u8; 32];

fn sign_bytes(challenge: &[u8; 32], key: &HandshakeKey, to: &str) -> Vec<u8> {
    [SIGN_DOMAIN, challenge, key, to.as_bytes()].concat()
}

/// Caller side. `to` is the identity that is expected to answer.
pub async fn knock<S: AsyncRead + AsyncWrite + Unpin>(
    ident: &DecryptedIdentity,
    to: &str,
    stream: &mut S,
) -> Result<HandshakeKey, String> {
    let to = normalize_contact_identity_wire(to)?;
    let recipient = Identity::parse(&to)?;
    let mut challenge = [0u8; 32];
    stream.read_exact(&mut challenge).await.map_err(|e| format!("knock: {e}"))?;
    let mut key = HandshakeKey::default();
    OsRng.fill_bytes(&mut key);
    let sig = ident.sign_message(&sign_bytes(&challenge, &key, &to))?;
    let plain = serde_json::json!({
        "key_hex": hex::encode(key),
        "identity_wire": ident.identity_wire(),
        "sig_hex": hex::encode(sig),
    })
    .to_string();
    let sealed =
        seal_to_identity_public(recipient.algorithm, &recipient.public_key, plain.as_bytes())?;
    let len = u16::try_from(sealed.len()).map_err(|_| "knock too long")?;
    let frame = [&len.to_be_bytes()[..], &sealed].concat();
    stream.write_all(&frame).await.map_err(|e| format!("knock: {e}"))?;
    stream.flush().await.map_err(|e| format!("knock: {e}"))?;
    Ok(key)
}

/// Called side. Returns the caller too, once `admits` accepts it.
pub async fn answer_knock<S: AsyncRead + AsyncWrite + Unpin>(
    ident: &DecryptedIdentity,
    admits: impl Fn(&str) -> bool,
    stream: &mut S,
) -> Result<(HandshakeKey, String), String> {
    let mut challenge = [0u8; 32];
    OsRng.fill_bytes(&mut challenge);
    stream.write_all(&challenge).await.map_err(|e| format!("knock: {e}"))?;
    stream.flush().await.map_err(|e| format!("knock: {e}"))?;

    let mut len = [0u8; 2];
    stream.read_exact(&mut len).await.map_err(|e| format!("knock: {e}"))?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_KNOCK_BYTES {
        return Err("knock too long".into());
    }
    let mut sealed = vec![0u8; len];
    stream.read_exact(&mut sealed).await.map_err(|e| format!("knock: {e}"))?;

    let plain = open_sealed_for_identity(ident, &sealed)?;
    let v: serde_json::Value =
        serde_json::from_slice(&plain).map_err(|e| format!("knock json: {e}"))?;
    let field = |name: &str| v[name].as_str().ok_or(format!("knock missing {name}"));
    let key: HandshakeKey = hex::decode(field("key_hex")?)
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or("knock key invalid")?;
    let caller = normalize_contact_identity_wire(field("identity_wire")?)?;
    if !admits(&caller) {
        return Err("knock not from a contact who may see this address".into());
    }
    let sig = hex::decode(field("sig_hex")?).map_err(|e| format!("knock signature: {e}"))?;
    let us = normalize_contact_identity_wire(&ident.identity_wire())?;
    crate::identity_sign::verify_identity_signature(
        &caller,
        &sign_bytes(&challenge, &key, &us),
        &sig,
    )?;
    Ok((key, caller))
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;
    use crate::identity::IdentityAlgorithm;

    fn new_identity(algorithm: IdentityAlgorithm) -> DecryptedIdentity {
        crate::keystore_v1::create_keystore_v1_with_algorithm("pw", algorithm, None).unwrap().1
    }

    #[tokio::test]
    async fn contacts_of_every_algorithm_get_the_same_key() {
        for ours in IdentityAlgorithm::creatable_algorithms() {
            for theirs in IdentityAlgorithm::creatable_algorithms() {
                let (us, them) = (new_identity(*ours), new_identity(*theirs));
                let (mut a, mut b) = duplex(4096);
                let friend = them.identity_wire();
                let to = us.identity_wire();
                let (sent, got) = tokio::join!(
                    knock(&them, &to, &mut a),
                    answer_knock(&us, |who| who == friend, &mut b),
                );
                assert_eq!((sent.unwrap(), friend.clone()), got.unwrap());
            }
        }
    }

    #[tokio::test]
    async fn others_get_nothing_but_random_bytes() {
        let algorithm = IdentityAlgorithm::Secp256k1;
        let (us, friend, stranger) =
            (new_identity(algorithm), new_identity(algorithm), new_identity(algorithm));
        let admits = |who: &str| who == friend.identity_wire();

        // A stranger, and a contact who expects someone else here.
        let (mut a, mut b) = duplex(4096);
        let to = us.identity_wire();
        let (_, got) =
            tokio::join!(knock(&stranger, &to, &mut a), answer_knock(&us, admits, &mut b));
        assert!(got.is_err());
        let (mut a, mut b) = duplex(4096);
        let to = stranger.identity_wire();
        let (_, got) = tokio::join!(knock(&friend, &to, &mut a), answer_knock(&us, admits, &mut b));
        assert!(got.is_err());

        // A real knock, recorded and sent again.
        let (mut a, mut b) = duplex(4096);
        a.write_all(&[7u8; 32]).await.unwrap();
        knock(&friend, &us.identity_wire(), &mut b).await.unwrap();
        drop(b);
        let mut recorded = Vec::new();
        a.read_to_end(&mut recorded).await.unwrap();
        let (mut a, mut b) = duplex(4096);
        a.write_all(&recorded).await.unwrap();
        assert!(answer_knock(&us, admits, &mut b).await.is_err());
        drop(b);
        let mut seen = Vec::new();
        a.read_to_end(&mut seen).await.unwrap();
        assert_eq!(seen.len(), 32);
    }

    #[tokio::test]
    async fn oversized_knock_is_refused_before_reading_it() {
        let us = new_identity(IdentityAlgorithm::Secp256k1);
        let (mut a, mut b) = duplex(4096);
        a.write_all(&(MAX_KNOCK_BYTES as u16 + 1).to_be_bytes()).await.unwrap();
        let err = answer_knock(&us, |_| true, &mut b).await.unwrap_err();
        assert!(err.contains("too long"), "{err}");
    }
}
