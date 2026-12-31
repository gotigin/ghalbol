//! Noise XX handshake with identity proof payloads (`docs/GHALBOL_CONNECT_V1.md`).

use std::io;

use snow::{Builder, HandshakeState, Keypair, TransportState};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use x25519_dalek::{PublicKey, StaticSecret};

use super::lan_knock::HandshakeKey;
use crate::reachability::Pace;

pub const NOISE_PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// After a knock (`lan_knock.rs`): only the two who share its key can run the handshake.
const NOISE_PATTERN_AFTER_KNOCK: &str = "Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"ghalbol_connect_v1";
const PROOF_DOMAIN: &[u8] = b"ghalbol_connect_v1/proof";
const MAX_NOISE_MSG: usize = 65535;
/// Identity proof JSON inside handshake payloads — cap before parse/decode.
const MAX_PROOF_PAYLOAD: usize = 4096;
/// Identity wire strings in proof JSON — align with coord/delivery challenge caps.
const MAX_PROOF_IDENTITY_WIRE_BYTES: usize = 256;

pub struct ConnectNoiseSession {
    transport: TransportState,
}

/// Who answered, from the proof in its handshake message.
pub struct RemotePeer {
    pub identity_wire: String,
    /// Key for the inner layer of calls; `None` from an app that does not send one. Nobody on the
    /// way can take it out: it is in the encrypted handshake payload of the proven identity.
    pub transport_pk: Option<[u8; 32]>,
    /// See [`crate::reachability::patience`]. Older apps say nothing, or only that it is slow.
    pub pace: Pace,
}

impl ConnectNoiseSession {
    /// Initiator: outbound TCP already connected. Tells who we are only to `expected_peer`, or
    /// to whoever answers if that is empty.
    pub async fn initiator<R, W>(
        ident: &crate::DecryptedIdentity,
        transport_pk: &[u8; 32],
        expected_peer: &str,
        knock_key: Option<&HandshakeKey>,
        mut read: R,
        mut write: W,
    ) -> Result<(Self, RemotePeer, R, W), String>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let static_key = StaticSecret::random_from_rng(rand_core::OsRng);
        let mut hs = build_handshake(&static_key, true, knock_key)?;
        let mut msg_buf = vec![0u8; MAX_NOISE_MSG];
        let n1 = hs
            .write_message(&[], &mut msg_buf)
            .map_err(|e| e.to_string())?;
        write_message(&mut write, &msg_buf[..n1])
            .await
            .map_err(|e| e.to_string())?;

        let msg2 = read_message(&mut read).await?;
        // Hash / transcript before msg2 — must match what the responder signed.
        let hash_before_msg2 = hs.get_handshake_hash().to_vec();
        let mut payload2 = vec![0u8; msg2.len()];
        let n2 = hs
            .read_message(&msg2, &mut payload2)
            .map_err(|e| e.to_string())?;
        payload2.truncate(n2);
        let remote_static = hs
            .get_remote_static()
            .ok_or("missing remote static after msg2")?
            .to_vec();
        let peer = verify_remote_proof(&payload2, &hash_before_msg2, &remote_static)?;
        if !expected_peer.is_empty()
            && !crate::identity::same_contact_identity(expected_peer, &peer.identity_wire)
        {
            return Err("noise: another identity answered".into());
        }

        let proof = build_identity_proof(ident, &hs, &static_key, transport_pk)?;
        let n3 = hs
            .write_message(proof.as_bytes(), &mut msg_buf)
            .map_err(|e| e.to_string())?;
        write_message(&mut write, &msg_buf[..n3])
            .await
            .map_err(|e| e.to_string())?;

        let transport = hs.into_transport_mode().map_err(|e| e.to_string())?;
        Ok((Self { transport }, peer, read, write))
    }

    /// Responder: accepted inbound TCP.
    pub async fn responder<R, W>(
        ident: &crate::DecryptedIdentity,
        transport_pk: &[u8; 32],
        knock_key: Option<&HandshakeKey>,
        mut read: R,
        mut write: W,
    ) -> Result<(Self, RemotePeer, R, W), String>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let static_key = StaticSecret::random_from_rng(rand_core::OsRng);
        let mut hs = build_handshake(&static_key, false, knock_key)?;
        let msg1 = read_message(&mut read).await?;
        hs.read_message(&msg1, &mut []).map_err(|e| e.to_string())?;

        let proof = build_identity_proof(ident, &hs, &static_key, transport_pk)?;
        let mut msg_buf = vec![0u8; MAX_NOISE_MSG];
        let n2 = hs
            .write_message(proof.as_bytes(), &mut msg_buf)
            .map_err(|e| e.to_string())?;
        write_message(&mut write, &msg_buf[..n2])
            .await
            .map_err(|e| e.to_string())?;

        let msg3 = read_message(&mut read).await?;
        let hash_before_msg3 = hs.get_handshake_hash().to_vec();
        let mut payload3 = vec![0u8; msg3.len()];
        let n3 = hs
            .read_message(&msg3, &mut payload3)
            .map_err(|e| e.to_string())?;
        payload3.truncate(n3);
        let remote_static = hs
            .get_remote_static()
            .ok_or("missing remote static after msg3")?
            .to_vec();
        let peer = verify_remote_proof(&payload3, &hash_before_msg3, &remote_static)?;

        let transport = hs.into_transport_mode().map_err(|e| e.to_string())?;
        Ok((Self { transport }, peer, read, write))
    }

    /// Encrypt one Noise transport message (no IO) — safe under a short mutex hold.
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        if plaintext.len() > MAX_NOISE_MSG {
            return Err("noise plaintext too large".to_string());
        }
        let mut buf = vec![0u8; plaintext.len() + 64];
        let n = self
            .transport
            .write_message(plaintext, &mut buf)
            .map_err(|e| e.to_string())?;
        buf.truncate(n);
        Ok(buf)
    }

    /// Decrypt one Noise transport message (no IO).
    pub fn open(&mut self, wire: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; wire.len()];
        let n = self
            .transport
            .read_message(wire, &mut out)
            .map_err(|e| e.to_string())?;
        out.truncate(n);
        Ok(out)
    }
}

fn build_handshake(
    static_key: &StaticSecret,
    initiator: bool,
    knock_key: Option<&HandshakeKey>,
) -> Result<HandshakeState, String> {
    let kp = Keypair {
        private: static_key.to_bytes().to_vec(),
        public: PublicKey::from(static_key).to_bytes().to_vec(),
    };
    let pattern = if knock_key.is_some() { NOISE_PATTERN_AFTER_KNOCK } else { NOISE_PATTERN };
    let mut builder = Builder::new(
        pattern
            .parse()
            .map_err(|e: snow::Error| e.to_string())?,
    )
    .local_private_key(&kp.private)
    .map_err(|e: snow::Error| e.to_string())?
    .prologue(PROLOGUE)
    .map_err(|e: snow::Error| e.to_string())?;
    if let Some(key) = knock_key {
        builder = builder.psk(0, key).map_err(|e: snow::Error| e.to_string())?;
    }
    if initiator {
        builder.build_initiator().map_err(|e| e.to_string())
    } else {
        builder.build_responder().map_err(|e| e.to_string())
    }
}

fn build_identity_proof(
    ident: &crate::DecryptedIdentity,
    hs: &HandshakeState,
    static_key: &StaticSecret,
    transport_pk: &[u8; 32],
) -> Result<String, String> {
    let wire = ident.identity_wire();
    let hash = hs.get_handshake_hash();
    let static_pub = PublicKey::from(static_key);
    let mut sign_bytes = Vec::new();
    sign_bytes.extend_from_slice(PROOF_DOMAIN);
    sign_bytes.extend_from_slice(hash);
    sign_bytes.extend_from_slice(static_pub.as_bytes());
    let sig = ident.sign_message(&sign_bytes)?;
    let pace = Pace::of_calls();
    Ok(serde_json::json!({
        "identity_wire": wire,
        "sig_hex": hex::encode(sig),
        "transport_x25519_hex": hex::encode(transport_pk),
        "slow": pace > Pace::Usual,
        "slowest": pace == Pace::Slowest,
    })
    .to_string())
}

fn verify_remote_proof(
    payload: &[u8],
    handshake_hash_before_msg: &[u8],
    remote_static_pub: &[u8],
) -> Result<RemotePeer, String> {
    if payload.len() > MAX_PROOF_PAYLOAD {
        return Err("proof payload too large".into());
    }
    let v: serde_json::Value =
        serde_json::from_slice(payload).map_err(|e| format!("proof json: {e}"))?;
    let wire = v
        .get("identity_wire")
        .and_then(|x| x.as_str())
        .ok_or("proof missing identity_wire")?;
    if wire.is_empty() || wire.len() > MAX_PROOF_IDENTITY_WIRE_BYTES {
        return Err("proof identity_wire length out of range".into());
    }
    let sig_hex = v
        .get("sig_hex")
        .and_then(|x| x.as_str())
        .ok_or("proof missing sig_hex")?;
    let sig_hex = sig_hex.trim();
    // Identity signatures are ≤256 bytes; reject before hex-decoding a multi-MiB blob.
    if sig_hex.len() > 512 || sig_hex.is_empty() || !sig_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("proof sig_hex invalid".into());
    }
    let sig = hex::decode(sig_hex).map_err(|e| format!("sig hex: {e}"))?;
    let mut sign_bytes = Vec::new();
    sign_bytes.extend_from_slice(PROOF_DOMAIN);
    sign_bytes.extend_from_slice(handshake_hash_before_msg);
    sign_bytes.extend_from_slice(remote_static_pub);
    crate::identity_sign::verify_identity_signature(wire, &sign_bytes, &sig)?;
    let transport_pk = match v.get("transport_x25519_hex") {
        Some(x) => Some(crate::transport_kem_v1::parse_transport_pubkey_hex(
            x.as_str().ok_or("proof transport_x25519_hex invalid")?,
        )?),
        None => None,
    };
    let says = |what: &str| v.get(what).and_then(|x| x.as_bool()) == Some(true);
    let pace = match (says("slowest"), says("slow")) {
        (true, _) => Pace::Slowest,
        (false, true) => Pace::Slow,
        (false, false) => Pace::Usual,
    };
    Ok(RemotePeer {
        identity_wire: wire.to_string(),
        transport_pk,
        pace,
    })
}

pub(crate) async fn write_sealed_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    sealed: &[u8],
) -> Result<(), String> {
    write_message(w, sealed).await.map_err(|e| e.to_string())
}

pub(crate) async fn read_sealed_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, String> {
    read_message(r).await
}

async fn write_message<W: AsyncWrite + Unpin>(w: &mut W, msg: &[u8]) -> io::Result<()> {
    if msg.len() > MAX_NOISE_MSG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "noise message too large",
        ));
    }
    // In one piece: two writes would become two packets on the way.
    let mut frame = Vec::with_capacity(4 + msg.len());
    frame.extend_from_slice(&(msg.len() as u32).to_be_bytes());
    frame.extend_from_slice(msg);
    w.write_all(&frame).await?;
    w.flush().await
}

async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_NOISE_MSG {
        return Err("noise message too large".to_string());
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_identity(password: &str) -> crate::DecryptedIdentity {
        crate::create_keystore_v1(password, None)
            .expect("keystore")
            .1
    }

    #[tokio::test]
    async fn noise_xx_handshake_roundtrip_over_duplex() {
        let a = test_identity("pw-a");
        let b = test_identity("pw-b");
        let wire_a = a.identity_wire();
        let wire_b = b.identity_wire();

        let (client, server) = tokio::io::duplex(64 * 1024);
        let (c_read, c_write) = tokio::io::split(client);
        let (s_read, s_write) = tokio::io::split(server);

        let init = tokio::spawn(async move {
            ConnectNoiseSession::initiator(&a, &[1u8; 32], "", None, c_read, c_write).await
        });
        let resp = tokio::spawn(async move {
            ConnectNoiseSession::responder(&b, &[2u8; 32], None, s_read, s_write).await
        });

        let (init_r, resp_r) = tokio::join!(init, resp);
        let (_sess_a, peer_b, _, _) = init_r.unwrap().expect("initiator");
        let (_sess_b, peer_a, _, _) = resp_r.unwrap().expect("responder");
        assert_eq!(peer_b.identity_wire, wire_b);
        assert_eq!(peer_a.identity_wire, wire_a);
        assert_eq!(peer_b.transport_pk, Some([2u8; 32]));
        assert_eq!(peer_a.transport_pk, Some([1u8; 32]));
    }

    /// What each side gets when `a` calls and `b` answers.
    async fn handshake(
        a: &crate::DecryptedIdentity,
        b: &crate::DecryptedIdentity,
        expected: &str,
        keys: [Option<HandshakeKey>; 2],
    ) -> (Result<String, String>, Result<String, String>) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (c_read, c_write) = tokio::io::split(client);
        let (s_read, s_write) = tokio::io::split(server);
        let call = async {
            let key = keys[0].as_ref();
            ConnectNoiseSession::initiator(a, &[1u8; 32], expected, key, c_read, c_write).await
        };
        let answer = async {
            let key = keys[1].as_ref();
            ConnectNoiseSession::responder(b, &[2u8; 32], key, s_read, s_write).await
        };
        let (call, answer) = tokio::join!(call, answer);
        (call.map(|r| r.1.identity_wire), answer.map(|r| r.1.identity_wire))
    }

    #[tokio::test]
    async fn only_both_holders_of_the_knock_key_learn_who_the_other_is() {
        let (a, b) = (test_identity("pw-a"), test_identity("pw-b"));
        let (wire_a, wire_b) = (a.identity_wire(), b.identity_wire());
        let (key, other) = (Some([5u8; 32]), Some([6u8; 32]));
        let (called, caller) = handshake(&a, &b, &wire_b, [key, key]).await;
        assert_eq!((called.unwrap(), caller.unwrap()), (wire_b.clone(), wire_a));
        for keys in [[other, key], [None, key], [key, None]] {
            let (called, caller) = handshake(&a, &b, &wire_b, keys).await;
            assert!(called.is_err() && caller.is_err());
        }
    }

    #[tokio::test]
    async fn caller_stays_unknown_to_someone_else() {
        let (a, b, c) = (test_identity("pw-a"), test_identity("pw-b"), test_identity("pw-c"));
        let (called, caller) = handshake(&a, &c, &b.identity_wire(), [None, None]).await;
        assert!(called.is_err() && caller.is_err());
    }

    #[test]
    fn verify_remote_proof_rejects_oversized_payload() {
        let big = vec![b' '; MAX_PROOF_PAYLOAD + 1];
        let err = verify_remote_proof(&big, &[0u8; 32], &[0u8; 32]).err().unwrap();
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn verify_remote_proof_rejects_long_identity_wire_field() {
        let payload = serde_json::json!({
            "identity_wire": "x".repeat(MAX_PROOF_IDENTITY_WIRE_BYTES + 1),
            "sig_hex": "ab",
        });
        let err = verify_remote_proof(
            &serde_json::to_vec(&payload).unwrap(),
            &[0u8; 32],
            &[0u8; 32],
        )
        .err()
        .unwrap();
        assert!(err.contains("identity_wire"), "{err}");
    }

    #[test]
    fn verify_remote_proof_rejects_oversized_sig_hex() {
        let payload = serde_json::json!({
            "identity_wire": "aa".repeat(33),
            "sig_hex": "ab".repeat(300),
        });
        let err = verify_remote_proof(
            &serde_json::to_vec(&payload).unwrap(),
            &[0u8; 32],
            &[0u8; 32],
        )
        .err()
        .unwrap();
        assert!(err.contains("sig_hex"), "{err}");
    }

    #[tokio::test]
    async fn read_message_rejects_oversized_length_prefix() {
        use tokio::io::AsyncWriteExt;

        let oversize = (MAX_NOISE_MSG as u32).saturating_add(1);
        let (mut client, mut server) = tokio::io::duplex(256);
        client
            .write_all(&oversize.to_be_bytes())
            .await
            .expect("write len");
        let err = read_message(&mut server).await.unwrap_err();
        assert!(err.contains("too large"), "err={err}");
    }

    #[tokio::test]
    async fn seal_rejects_plaintext_larger_than_max_noise_msg() {
        let a = test_identity("pw-seal-a");
        let b = test_identity("pw-seal-b");
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (c_read, c_write) = tokio::io::split(client);
        let (s_read, s_write) = tokio::io::split(server);
        let init = tokio::spawn(async move {
            ConnectNoiseSession::initiator(&a, &[1u8; 32], "", None, c_read, c_write).await
        });
        let resp = tokio::spawn(async move {
            ConnectNoiseSession::responder(&b, &[2u8; 32], None, s_read, s_write).await
        });
        let (mut sess, _, _, _) = tokio::join!(init, resp).0.unwrap().expect("initiator");
        let big = vec![0u8; MAX_NOISE_MSG + 1];
        assert!(sess.seal(&big).unwrap_err().contains("too large"));
    }

    #[tokio::test]
    async fn read_message_rejects_truncated_payload_after_length_prefix() {
        use tokio::io::AsyncWriteExt;

        let (mut client, mut server) = tokio::io::duplex(256);
        let declared = 64u32;
        client
            .write_all(&declared.to_be_bytes())
            .await
            .expect("write len");
        client
            .write_all(&[0u8; 32])
            .await
            .expect("short payload");
        drop(client);
        let err = read_message(&mut server).await.unwrap_err();
        assert!(
            !err.contains("too large"),
            "truncation must not be mistaken for oversize: {err}"
        );
    }

    #[tokio::test]
    async fn read_message_accepts_max_sized_frame() {
        use tokio::io::AsyncWriteExt;

        let (mut client, mut server) = tokio::io::duplex(128 * 1024);
        client
            .write_all(&(MAX_NOISE_MSG as u32).to_be_bytes())
            .await
            .expect("write max len");
        client
            .write_all(&vec![0u8; MAX_NOISE_MSG])
            .await
            .expect("write payload");
        let msg = read_message(&mut server).await.expect("max sized frame ok");
        assert_eq!(msg.len(), MAX_NOISE_MSG);
    }
}
