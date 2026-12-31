//! Signed delivery envelope + identity-sealed inner text.

use serde_json::{Value, json};

use crate::call_history::MissedCall;
use crate::chat_about::About;
use crate::message_proof::{Content, Proof, sha256_hex};
use crate::delivery_auth::{sign_delivery_challenge, verify_delivery_signature};
use crate::identity::Identity;
use crate::keystore_v1::DecryptedIdentity;
use crate::offline_seal_v1::{open_sealed_for_identity, seal_to_identity_public};
use crate::public_key_util::normalize_contact_identity_wire;

pub const DELIVERY_MSG_SHARE: &str = "ghalbol_delivery_msg_v1";
pub const DELIVERY_MSG_FORMAT_VERSION: u64 = 1;

/// Sealed mailbox blob after hex decode (voice/attachment inner caps apply).
const MAX_DELIVERY_CIPHERTEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_DELIVERY_SIGNATURE_BYTES: usize = 256;
/// Match `ghalbol_delivery::envelope::MAX_MESSAGE_ID_BYTES`.
const MAX_DELIVERY_MESSAGE_ID_BYTES: usize = 128;

pub(crate) fn validate_delivery_message_id(message_id: &str) -> Result<(), String> {
    let t = message_id.trim();
    if t.is_empty() || t.len() > MAX_DELIVERY_MESSAGE_ID_BYTES || t.chars().any(|c| c.is_control()) {
        return Err("message_id invalid".into());
    }
    Ok(())
}

pub fn envelope_sign_bytes(
    message_id: &str,
    sender_wire: &str,
    recipient_wire: &str,
    created_at_ms: i64,
    ciphertext_hex: &str,
) -> Result<Vec<u8>, String> {
    let body = json!({
        "ciphertext_hex": ciphertext_hex,
        "created_at_ms": created_at_ms,
        "message_id": message_id,
        "recipient_wire": recipient_wire.trim().to_ascii_lowercase(),
        "sender_wire": sender_wire.trim().to_ascii_lowercase(),
    });
    serde_json::to_vec(&body).map_err(|e| format!("envelope sign json: {e}"))
}

pub fn build_text_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    text: &str,
    about: Option<&About>,
    written_at_ms: i64,
    created_at_ms: i64,
) -> Result<Value, String> {
    validate_delivery_message_id(message_id)?;
    let sender_wire = ident.identity_wire();
    let recipient_norm = normalize_contact_identity_wire(recipient_wire)?;
    let recipient_id = Identity::parse(&recipient_norm)?;
    let proof = Proof::sign(ident, &recipient_norm, message_id, written_at_ms, &Content::text(text, about))?;
    let inner = proof.add_to(crate::chat_about::text_inner(text, about).to_string().into_bytes())?;
    let sealed = seal_to_identity_public(
        recipient_id.algorithm,
        &recipient_id.public_key,
        &inner,
    )?;
    let ciphertext_hex = hex::encode(&sealed);
    let sign_bytes = envelope_sign_bytes(
        message_id,
        &sender_wire,
        &recipient_norm,
        created_at_ms,
        &ciphertext_hex,
    )?;
    let signature = sign_delivery_challenge(ident, &sign_bytes)?;
    Ok(json!({
        "ghalbol.share": DELIVERY_MSG_SHARE,
        "format_version": DELIVERY_MSG_FORMAT_VERSION,
        "message_id": message_id,
        "sender_wire": sender_wire,
        "recipient_wire": recipient_norm,
        "created_at_ms": created_at_ms,
        "ciphertext_hex": ciphertext_hex,
        "signature_hex": hex::encode(signature),
    }))
}

pub fn build_voice_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    duration_ms: u32,
    opus_blob: &[u8],
    written_at_ms: i64,
    created_at_ms: i64,
) -> Result<Value, String> {
    validate_delivery_message_id(message_id)?;
    let sender_wire = ident.identity_wire();
    let recipient_norm = normalize_contact_identity_wire(recipient_wire)?;
    let recipient_id = Identity::parse(&recipient_norm)?;
    let inner = crate::voice_msg_v1::build_voice_inner(duration_ms, opus_blob)?;
    let sound = Content::Voice { sha256: &sha256_hex(opus_blob), duration_ms };
    let proof = Proof::sign(ident, &recipient_norm, message_id, written_at_ms, &sound)?;
    let inner_bytes = proof.add_to(inner.to_json_bytes()?)?;
    let sealed = seal_to_identity_public(
        recipient_id.algorithm,
        &recipient_id.public_key,
        &inner_bytes,
    )?;
    let ciphertext_hex = hex::encode(&sealed);
    let sign_bytes = envelope_sign_bytes(
        message_id,
        &sender_wire,
        &recipient_norm,
        created_at_ms,
        &ciphertext_hex,
    )?;
    let signature = sign_delivery_challenge(ident, &sign_bytes)?;
    Ok(json!({
        "ghalbol.share": DELIVERY_MSG_SHARE,
        "format_version": DELIVERY_MSG_FORMAT_VERSION,
        "message_id": message_id,
        "sender_wire": sender_wire,
        "recipient_wire": recipient_norm,
        "created_at_ms": created_at_ms,
        "ciphertext_hex": ciphertext_hex,
        "signature_hex": hex::encode(signature),
    }))
}

pub fn build_attachment_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    inner: &crate::attach_v1::AttachmentInner,
    written_at_ms: i64,
    created_at_ms: i64,
) -> Result<Value, String> {
    validate_delivery_message_id(message_id)?;
    let sender_wire = ident.identity_wire();
    let recipient_norm = normalize_contact_identity_wire(recipient_wire)?;
    let recipient_id = Identity::parse(&recipient_norm)?;
    let proof = Proof::sign(ident, &recipient_norm, message_id, written_at_ms, &inner.content())?;
    let inner_bytes = proof.add_to(inner.to_json_bytes()?)?;
    let sealed = seal_to_identity_public(
        recipient_id.algorithm,
        &recipient_id.public_key,
        &inner_bytes,
    )?;
    let ciphertext_hex = hex::encode(&sealed);
    let sign_bytes = envelope_sign_bytes(
        message_id,
        &sender_wire,
        &recipient_norm,
        created_at_ms,
        &ciphertext_hex,
    )?;
    let signature = sign_delivery_challenge(ident, &sign_bytes)?;
    Ok(json!({
        "ghalbol.share": DELIVERY_MSG_SHARE,
        "format_version": DELIVERY_MSG_FORMAT_VERSION,
        "message_id": message_id,
        "sender_wire": sender_wire,
        "recipient_wire": recipient_norm,
        "created_at_ms": created_at_ms,
        "ciphertext_hex": ciphertext_hex,
        "signature_hex": hex::encode(signature),
    }))
}

/// One part of a chat for the person who asked for it with message `question`.
pub fn build_history_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    question: &str,
    rows: &[Value],
    created_at_ms: i64,
) -> Result<Value, String> {
    let inner = json!({ "kind": crate::chat_resync::PART, "question": question, "rows": rows });
    seal_inner(ident, message_id, recipient_wire, &inner, created_at_ms)
}

/// Tells of a call that did not reach the other device. To versions up to 1.3.0 it is an empty part
/// of a chat they never asked for: they take it off the mailbox and show nothing. An unknown kind
/// would come again with each of their connections.
pub fn build_missed_call_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    call: &MissedCall,
    created_at_ms: i64,
) -> Result<Value, String> {
    let inner = json!({
        "kind": crate::chat_resync::PART,
        "question": message_id,
        "rows": [],
        "missed_call": call.to_json(),
    });
    seal_inner(ident, message_id, recipient_wire, &inner, created_at_ms)
}

/// A message without a proof of its own: only the envelope is signed.
fn seal_inner(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    inner: &Value,
    created_at_ms: i64,
) -> Result<Value, String> {
    validate_delivery_message_id(message_id)?;
    let sender_wire = ident.identity_wire();
    let recipient_norm = normalize_contact_identity_wire(recipient_wire)?;
    let recipient_id = Identity::parse(&recipient_norm)?;
    let sealed =
        seal_to_identity_public(recipient_id.algorithm, &recipient_id.public_key, inner.to_string().as_bytes())?;
    let ciphertext_hex = hex::encode(&sealed);
    let sign_bytes = envelope_sign_bytes(message_id, &sender_wire, &recipient_norm, created_at_ms, &ciphertext_hex)?;
    let signature = sign_delivery_challenge(ident, &sign_bytes)?;
    Ok(json!({
        "ghalbol.share": DELIVERY_MSG_SHARE,
        "format_version": DELIVERY_MSG_FORMAT_VERSION,
        "message_id": message_id,
        "sender_wire": sender_wire,
        "recipient_wire": recipient_norm,
        "created_at_ms": created_at_ms,
        "ciphertext_hex": ciphertext_hex,
        "signature_hex": hex::encode(signature),
    }))
}

/// Control upload: availability status (no chat bubble; short TTL on the mailbox).
pub fn build_availability_envelope(
    ident: &DecryptedIdentity,
    message_id: &str,
    recipient_wire: &str,
    status: &str,
    updated_at_ms: i64,
    created_at_ms: i64,
) -> Result<Value, String> {
    validate_delivery_message_id(message_id)?;
    let sender_wire = ident.identity_wire();
    let recipient_norm = normalize_contact_identity_wire(recipient_wire)?;
    let recipient_id = Identity::parse(&recipient_norm)?;
    let inner = json!({
        "kind": "availability_status",
        "status": status,
        "updated_at_ms": updated_at_ms,
    })
    .to_string();
    let sealed = seal_to_identity_public(
        recipient_id.algorithm,
        &recipient_id.public_key,
        inner.as_bytes(),
    )?;
    let ciphertext_hex = hex::encode(&sealed);
    let sign_bytes = envelope_sign_bytes(
        message_id,
        &sender_wire,
        &recipient_norm,
        created_at_ms,
        &ciphertext_hex,
    )?;
    let signature = sign_delivery_challenge(ident, &sign_bytes)?;
    Ok(json!({
        "ghalbol.share": DELIVERY_MSG_SHARE,
        "format_version": DELIVERY_MSG_FORMAT_VERSION,
        "message_id": message_id,
        "sender_wire": sender_wire,
        "recipient_wire": recipient_norm,
        "created_at_ms": created_at_ms,
        "ciphertext_hex": ciphertext_hex,
        "signature_hex": hex::encode(signature),
    }))
}

pub fn open_text_from_envelope(
    ident: &DecryptedIdentity,
    envelope: &Value,
) -> Result<(String, String, String), String> {
    verify_delivery_envelope(envelope)?;
    let sender_wire = envelope
        .get("sender_wire")
        .and_then(|v| v.as_str())
        .ok_or("missing sender_wire")?
        .to_string();
    let message_id = envelope
        .get("message_id")
        .and_then(|v| v.as_str())
        .ok_or("missing message_id")?
        .to_string();
    let ciphertext_hex = envelope
        .get("ciphertext_hex")
        .and_then(|v| v.as_str())
        .ok_or("missing ciphertext_hex")?;
    let sealed = decode_delivery_ciphertext_hex(ciphertext_hex)?;
    let plain = open_sealed_for_identity(ident, &sealed)?;
    let inner: Value = serde_json::from_slice(&plain).map_err(|e| format!("inner json: {e}"))?;
    let text = inner
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or("inner text missing")?
        .to_string();
    Ok((message_id, sender_wire, text))
}

pub fn open_voice_from_envelope(
    ident: &DecryptedIdentity,
    envelope: &Value,
) -> Result<(String, String, u32, Vec<u8>), String> {
    let (message_id, sender_wire, plain) = open_plain_from_envelope(ident, envelope)?;
    let inner = crate::voice_msg_v1::VoiceInner::from_json_bytes(&plain)?;
    Ok((
        message_id,
        sender_wire,
        inner.duration_ms,
        inner.opus_bytes()?,
    ))
}

#[derive(Debug)]
pub enum DeliveryOpenedMessage {
    Text {
        message_id: String,
        sender_wire: String,
        text: String,
        about: Option<About>,
        proof: Option<Proof>,
    },
    Voice {
        message_id: String,
        sender_wire: String,
        duration_ms: u32,
        opus_blob: Vec<u8>,
        proof: Option<Proof>,
    },
    /// A file, or the offer of a large one.
    Attachment {
        message_id: String,
        sender_wire: String,
        inner: crate::attach_v1::AttachmentInner,
        proof: Option<Proof>,
    },
    /// One part of a chat that the other person sends again, see `chat_resync.rs`.
    History {
        message_id: String,
        sender_wire: String,
        question: String,
        rows: Vec<Value>,
    },
    /// They called, and this device did not hear of it.
    MissedCall {
        message_id: String,
        sender_wire: String,
        call: MissedCall,
    },
    /// Control: peer availability text — not a chat bubble.
    AvailabilityStatus {
        message_id: String,
        sender_wire: String,
        status: String,
        updated_at_ms: i64,
    },
}

impl DeliveryOpenedMessage {
    /// Message id and sender.
    pub(crate) fn ids(&self) -> (&str, &str) {
        match self {
            Self::Text { message_id, sender_wire, .. }
            | Self::Voice { message_id, sender_wire, .. }
            | Self::Attachment { message_id, sender_wire, .. }
            | Self::History { message_id, sender_wire, .. }
            | Self::MissedCall { message_id, sender_wire, .. }
            | Self::AvailabilityStatus { message_id, sender_wire, .. } => (message_id, sender_wire),
        }
    }
}

pub fn open_message_from_envelope(
    ident: &DecryptedIdentity,
    envelope: &Value,
) -> Result<DeliveryOpenedMessage, String> {
    let (message_id, sender_wire, plain) = open_plain_from_envelope(ident, envelope)?;
    let me = ident.identity_wire();
    let inner: Value = serde_json::from_slice(&plain).map_err(|e| format!("inner json: {e}"))?;
    if inner.get("voice_msg_version").is_some() || inner.get("audio_b64").is_some() {
        let voice = crate::voice_msg_v1::VoiceInner::from_json_bytes(&plain)?;
        let opus_blob = voice.opus_bytes()?;
        let sound = Content::Voice { sha256: &sha256_hex(&opus_blob), duration_ms: voice.duration_ms };
        let proof = Proof::of_inbound(&inner, &sender_wire, &me, &message_id, &sound)?;
        return Ok(DeliveryOpenedMessage::Voice {
            message_id,
            sender_wire,
            duration_ms: voice.duration_ms,
            opus_blob,
            proof,
        });
    }
    if crate::attach_v1::AttachmentInner::is_mailbox_payload(&inner)
        || (inner.get("attachment_version").is_some()
            && (inner.get("file_b64").is_some() || inner.get("direct").is_some()))
    {
        let attach = crate::attach_v1::AttachmentInner::from_json_bytes(&plain)?;
        let proof = Proof::of_inbound(&inner, &sender_wire, &me, &message_id, &attach.content())?;
        return Ok(DeliveryOpenedMessage::Attachment {
            message_id,
            sender_wire,
            inner: attach,
            proof,
        });
    }
    let kind = inner
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if let Some(raw) = inner.get("missed_call").filter(|_| kind == crate::chat_resync::PART) {
        let call = MissedCall::from_json(raw).ok_or("missed_call invalid")?;
        return Ok(DeliveryOpenedMessage::MissedCall { message_id, sender_wire, call });
    }
    if kind == crate::chat_resync::PART {
        let rows = inner.get("rows").and_then(Value::as_array).ok_or("missing rows")?.clone();
        let question = inner.get("question").and_then(Value::as_str).ok_or("missing question")?.to_string();
        return Ok(DeliveryOpenedMessage::History { message_id, sender_wire, question, rows });
    }
    if kind == "availability_status"
        || (inner.get("status").is_some()
            && inner.get("updated_at_ms").is_some()
            && inner.get("text").is_none())
    {
        let status = inner
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let updated_at_ms = inner
            .get("updated_at_ms")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        return Ok(DeliveryOpenedMessage::AvailabilityStatus {
            message_id,
            sender_wire,
            status,
            updated_at_ms,
        });
    }
    let text = inner
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or("inner text missing")?
        .to_string();
    let said = Content::text_of(&inner, &text);
    let proof = Proof::of_inbound(&inner, &sender_wire, &me, &message_id, &said)?;
    Ok(DeliveryOpenedMessage::Text {
        message_id,
        sender_wire,
        text,
        about: crate::chat_about::about_of(&inner),
        proof,
    })
}

pub(crate) fn open_plain_from_envelope(
    ident: &DecryptedIdentity,
    envelope: &Value,
) -> Result<(String, String, Vec<u8>), String> {
    verify_delivery_envelope(envelope)?;
    let recipient = envelope.get("recipient_wire").and_then(|v| v.as_str()).unwrap_or_default();
    if normalize_contact_identity_wire(recipient)? != normalize_contact_identity_wire(&ident.identity_wire())? {
        return Err("recipient invalid: envelope is for another identity".into());
    }
    let sender_wire = envelope
        .get("sender_wire")
        .and_then(|v| v.as_str())
        .ok_or("missing sender_wire")?
        .to_string();
    let message_id = envelope
        .get("message_id")
        .and_then(|v| v.as_str())
        .ok_or("missing message_id")?
        .to_string();
    let ciphertext_hex = envelope
        .get("ciphertext_hex")
        .and_then(|v| v.as_str())
        .ok_or("missing ciphertext_hex")?;
    let sealed = decode_delivery_ciphertext_hex(ciphertext_hex)?;
    let plain = open_sealed_for_identity(ident, &sealed)?;
    Ok((message_id, sender_wire, plain))
}

pub fn verify_delivery_envelope(envelope: &Value) -> Result<(), String> {
    let share = envelope
        .get("ghalbol.share")
        .and_then(|v| v.as_str())
        .ok_or("missing ghalbol.share")?;
    if share.len() > 128 {
        return Err("ghalbol.share too long".into());
    }
    if share != DELIVERY_MSG_SHARE {
        return Err(format!("unknown share: {share}"));
    }
    let format_version = envelope
        .get("format_version")
        .and_then(|v| v.as_u64())
        .ok_or("missing format_version")?;
    if format_version != DELIVERY_MSG_FORMAT_VERSION {
        return Err(format!("unsupported format_version {format_version}"));
    }
    let message_id = envelope
        .get("message_id")
        .and_then(|v| v.as_str())
        .ok_or("missing message_id")?;
    validate_delivery_message_id(message_id)?;
    let sender_wire = envelope
        .get("sender_wire")
        .and_then(|v| v.as_str())
        .ok_or("missing sender_wire")?;
    let recipient_wire = envelope
        .get("recipient_wire")
        .and_then(|v| v.as_str())
        .ok_or("missing recipient_wire")?;
    let created_at_ms = envelope
        .get("created_at_ms")
        .and_then(|v| v.as_i64())
        .ok_or("missing created_at_ms")?;
    let ciphertext_hex = envelope
        .get("ciphertext_hex")
        .and_then(|v| v.as_str())
        .ok_or("missing ciphertext_hex")?;
    let signature_hex = envelope
        .get("signature_hex")
        .and_then(|v| v.as_str())
        .ok_or("missing signature_hex")?;
    let sig = hex::decode(signature_hex.trim()).map_err(|e| format!("signature hex: {e}"))?;
    if sig.is_empty() || sig.len() > MAX_DELIVERY_SIGNATURE_BYTES {
        return Err("signature length out of range".to_string());
    }
    decode_delivery_ciphertext_hex(ciphertext_hex)?;
    let sign_bytes = envelope_sign_bytes(
        message_id,
        sender_wire,
        recipient_wire,
        created_at_ms,
        ciphertext_hex,
    )?;
    verify_delivery_signature(sender_wire, &sign_bytes, &sig)
}

fn decode_delivery_ciphertext_hex(ciphertext_hex: &str) -> Result<Vec<u8>, String> {
    if ciphertext_hex.trim().is_empty() {
        return Err("empty ciphertext".to_string());
    }
    let sealed = hex::decode(ciphertext_hex.trim()).map_err(|e| format!("ciphertext hex: {e}"))?;
    if sealed.len() > MAX_DELIVERY_CIPHERTEXT_BYTES {
        return Err("ciphertext too large".to_string());
    }
    Ok(sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_secp256k1() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let env = build_text_envelope(&a, "msg-1", &b.identity_wire(), "hello", None, 1_000, 1_000).unwrap();
        verify_delivery_envelope(&env).unwrap();
        let (_id, _from, text) = open_text_from_envelope(&b, &env).unwrap();
        assert_eq!(text, "hello");
    }

    #[test]
    fn mailbox_text_keeps_what_it_is_about_and_hides_it_from_the_server() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let sent = About::new(crate::chat_about::AboutKind::React, "msg-target");
        let env =
            build_text_envelope(&a, "msg-2", &b.identity_wire(), "👍", sent.as_ref(), 1_000, 1_000).unwrap();
        assert!(!env.to_string().contains("msg-target"));
        match open_message_from_envelope(&b, &env).unwrap() {
            DeliveryOpenedMessage::Text { text, about, .. } => {
                assert_eq!((text.as_str(), about), ("👍", sent));
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    /// An envelope of `a` for `to` around any sealed part, as another app could build it.
    fn envelope_of(a: &DecryptedIdentity, to: &str, id: &str, inner: &[u8]) -> Value {
        let peer = Identity::parse(to).unwrap();
        let sealed = hex::encode(seal_to_identity_public(peer.algorithm, &peer.public_key, inner).unwrap());
        let bytes = envelope_sign_bytes(id, &a.identity_wire(), to, 1_000, &sealed).unwrap();
        json!({
            "ghalbol.share": DELIVERY_MSG_SHARE,
            "format_version": DELIVERY_MSG_FORMAT_VERSION,
            "message_id": id,
            "sender_wire": a.identity_wire(),
            "recipient_wire": to,
            "created_at_ms": 1_000,
            "ciphertext_hex": sealed,
            "signature_hex": hex::encode(sign_delivery_challenge(a, &bytes).unwrap()),
        })
    }

    fn proof_of(opened: Result<DeliveryOpenedMessage, String>) -> Result<Option<Proof>, String> {
        opened.map(|m| match m {
            DeliveryOpenedMessage::Text { proof, .. }
            | DeliveryOpenedMessage::Voice { proof, .. }
            | DeliveryOpenedMessage::Attachment { proof, .. } => proof,
            other => panic!("not a chat message: {other:?}"),
        })
    }

    #[test]
    fn every_kind_of_message_arrives_with_a_signature_the_server_does_not_see() {
        let (_, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let to = b.identity_wire();
        let file = crate::attach_v1::AttachmentInner {
            attachment_version: crate::attach_v1::ATTACH_MSG_VERSION,
            file_name: "a.txt".into(),
            mime_type: "text/plain".into(),
            size_plaintext: 3,
            sha256_plaintext: sha256_hex(b"abc"),
            file_b64: "YWJj".into(),
            direct: false,
            small_b64: String::new(),
            text: String::new(),
            caption: "three letters".into(),
        };
        for env in [
            build_text_envelope(&a, "m1", &to, "hi", None, 900, 1_000).unwrap(),
            build_voice_envelope(&a, "m1", &to, 500, b"opus", 900, 1_000).unwrap(),
            build_attachment_envelope(&a, "m1", &to, &file, 900, 1_000).unwrap(),
        ] {
            let proof = proof_of(open_message_from_envelope(&b, &env)).unwrap().expect("signed");
            assert_eq!(proof.at_ms, 900);
            assert!(!env.to_string().contains(&proof.signature_hex));
        }
    }

    #[test]
    fn older_app_is_accepted_and_a_signature_of_another_message_is_not() {
        let (_, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let (_, c) = crate::create_keystore_v1("pw3", None).unwrap();
        let to = b.identity_wire();
        let plain = br#"{"text":"yes"}"#;
        assert_eq!(proof_of(open_message_from_envelope(&b, &envelope_of(&a, &to, "m1", plain))), Ok(None));

        let said = Content::text("yes", None);
        let open = |signer: &DecryptedIdentity, wrote_to: &str, signed_id: &str| {
            let proof = Proof::sign(signer, wrote_to, signed_id, 5, &said).unwrap();
            let env = envelope_of(&a, &to, "m1", &proof.add_to(plain.to_vec()).unwrap());
            proof_of(open_message_from_envelope(&b, &env))
        };
        assert!(open(&a, &to, "m1").unwrap().is_some());
        for refused in [open(&a, &to, "m2"), open(&a, &c.identity_wire(), "m1"), open(&c, &to, "m1")] {
            let e = refused.unwrap_err();
            assert!(e.contains("signature invalid"), "{e}");
        }
    }

    #[test]
    fn envelope_for_someone_else_is_refused() {
        let (_, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let (_, c) = crate::create_keystore_v1("pw3", None).unwrap();
        let env = build_text_envelope(&a, "m1", &c.identity_wire(), "hi", None, 1, 1).unwrap();
        assert!(open_message_from_envelope(&b, &env).unwrap_err().contains("recipient invalid"));
    }

    #[test]
    fn roundtrip_availability_status() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let env = build_availability_envelope(
            &a,
            "avail-1",
            &b.identity_wire(),
            "Busy",
            2_000,
            1_000,
        )
        .unwrap();
        match open_message_from_envelope(&b, &env).unwrap() {
            DeliveryOpenedMessage::AvailabilityStatus {
                status,
                updated_at_ms,
                ..
            } => {
                assert_eq!(status, "Busy");
                assert_eq!(updated_at_ms, 2_000);
            }
            other => panic!("expected AvailabilityStatus, got {other:?}"),
        }
    }

    #[test]
    fn roundtrip_ed25519_mailbox_text() {
        let (_ks_a, a) = crate::create_keystore_v1_with_algorithm(
            "pw",
            crate::IdentityAlgorithm::Ed25519,
            None,
        )
        .unwrap();
        let (_ks_b, b) = crate::create_keystore_v1_with_algorithm(
            "pw2",
            crate::IdentityAlgorithm::Ed25519,
            None,
        )
        .unwrap();
        let env = build_text_envelope(&a, "msg-ed", &b.identity_wire(), "ed hello", None, 1_000, 1_000).unwrap();
        let (_id, _from, text) = open_text_from_envelope(&b, &env).unwrap();
        assert_eq!(text, "ed hello");
    }

    #[test]
    fn roundtrip_ecdsa_p256_mailbox_text() {
        let (_ks_a, a) = crate::create_keystore_v1_with_algorithm(
            "pw",
            crate::IdentityAlgorithm::EcdsaP256,
            None,
        )
        .unwrap();
        let (_ks_b, b) = crate::create_keystore_v1_with_algorithm(
            "pw2",
            crate::IdentityAlgorithm::EcdsaP256,
            None,
        )
        .unwrap();
        let env =
            build_text_envelope(&a, "msg-p256", &b.identity_wire(), "p256 hello", None, 1_000, 1_000).unwrap();
        let (_id, _from, text) = open_text_from_envelope(&b, &env).unwrap();
        assert_eq!(text, "p256 hello");
    }

    #[test]
    fn cross_algo_secp_sender_to_ed_recipient() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1_with_algorithm(
            "pw2",
            crate::IdentityAlgorithm::Ed25519,
            None,
        )
        .unwrap();
        let env = build_text_envelope(&a, "msg-x", &b.identity_wire(), "cross", None, 1_000, 1_000).unwrap();
        let (_id, _from, text) = open_text_from_envelope(&b, &env).unwrap();
        assert_eq!(text, "cross");
    }

    #[test]
    fn verify_rejects_wrong_format_version() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let mut env = build_text_envelope(&a, "msg-bad-fv", &b.identity_wire(), "x", None, 1, 1).unwrap();
        env.as_object_mut()
            .unwrap()
            .insert("format_version".to_string(), json!(99_u64));
        assert!(verify_delivery_envelope(&env).is_err());
    }

    #[test]
    fn verify_rejects_oversized_ciphertext_hex() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let mut env =
            build_text_envelope(&a, "msg-big", &b.identity_wire(), "x", None, 1, 1).unwrap();
        let huge = hex::encode(vec![0u8; MAX_DELIVERY_CIPHERTEXT_BYTES + 1]);
        env.as_object_mut()
            .unwrap()
            .insert("ciphertext_hex".to_string(), json!(huge));
        assert!(verify_delivery_envelope(&env).is_err());
    }

    #[test]
    fn verify_rejects_empty_ciphertext_and_bad_signature_hex() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let mut env = build_text_envelope(&a, "msg-empty-ct", &b.identity_wire(), "x", None, 1, 1).unwrap();
        env.as_object_mut()
            .unwrap()
            .insert("ciphertext_hex".to_string(), json!(""));
        assert!(verify_delivery_envelope(&env).is_err());

        let mut env2 =
            build_text_envelope(&a, "msg-bad-sig", &b.identity_wire(), "x", None, 1, 1).unwrap();
        env2.as_object_mut()
            .unwrap()
            .insert("signature_hex".to_string(), json!("zz"));
        assert!(verify_delivery_envelope(&env2).is_err());
    }

    #[test]
    fn verify_rejects_tampered_message_id_after_sign() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let mut env =
            build_text_envelope(&a, "msg-tamper", &b.identity_wire(), "hi", None, 1, 1).unwrap();
        env.as_object_mut()
            .unwrap()
            .insert("message_id".to_string(), json!("msg-other"));
        assert!(verify_delivery_envelope(&env).is_err());
    }

    #[test]
    fn build_and_verify_reject_oversized_or_control_message_id() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let huge = "m".repeat(MAX_DELIVERY_MESSAGE_ID_BYTES + 1);
        assert!(build_text_envelope(&a, &huge, &b.identity_wire(), "x", None, 1, 1).is_err());
        assert!(build_text_envelope(&a, "bad\nid", &b.identity_wire(), "x", None, 1, 1).is_err());
        let mut env = build_text_envelope(&a, "msg-ok", &b.identity_wire(), "x", None, 1, 1).unwrap();
        env.as_object_mut()
            .unwrap()
            .insert("message_id".to_string(), json!(huge));
        assert!(verify_delivery_envelope(&env).is_err());
    }

    #[test]
    fn verify_rejects_unknown_ghalbol_share() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let mut env = build_text_envelope(&a, "msg-share", &b.identity_wire(), "x", None, 1, 1).unwrap();
        env.as_object_mut()
            .unwrap()
            .insert("ghalbol.share".to_string(), json!("legacy_share_v0"));
        assert!(verify_delivery_envelope(&env).is_err());
    }

    /// Soft latency guard — catches accidental regressions on build → verify → open.
    /// Bound is deliberately loose for slow CI hosts.
    #[test]
    fn text_envelope_seal_verify_open_stays_under_soft_latency_budget() {
        let (_ks_a, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks_b, b) = crate::create_keystore_v1("pw2", None).unwrap();
        let start = std::time::Instant::now();
        for i in 0..40 {
            let env = build_text_envelope(
                &a,
                &format!("msg-perf-{i}"),
                &b.identity_wire(),
                "perf",
                None,
                1_000 + i,
                1_000 + i,
            )
            .unwrap();
            verify_delivery_envelope(&env).unwrap();
            let (_id, _from, text) = open_text_from_envelope(&b, &env).unwrap();
            assert_eq!(text, "perf");
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(8),
            "40× delivery text build/verify/open took {elapsed:?} (budget 8s)"
        );
    }

    #[test]
    fn a_large_file_is_offered_without_its_content_and_older_versions_show_its_name() {
        let (_ks, a) = crate::create_keystore_v1("pw", None).unwrap();
        let (_ks2, b) = crate::create_keystore_v1("pw", None).unwrap();
        let size = 5_000_000_000;
        let offer = crate::attach_v1::AttachmentInner::offer("holiday.mov", "video/quicktime", size, &"ab".repeat(32));
        let env = build_attachment_envelope(&a, "m1", &b.identity_wire(), &offer, 900, 1_000).unwrap();
        let Ok(DeliveryOpenedMessage::Attachment { inner, proof, .. }) = open_message_from_envelope(&b, &env) else {
            panic!("not a file");
        };
        assert!(inner.direct && inner.file_b64.is_empty() && proof.is_some());
        assert_eq!((inner.size_plaintext, inner.file_name.as_str()), (size, "holiday.mov"));
        let (_, _, plain) = open_plain_from_envelope(&b, &env).unwrap();
        let sealed: Value = serde_json::from_slice(&plain).unwrap();
        assert!(sealed.get("file_b64").is_none());
        assert_eq!(sealed["text"], crate::attach_v1::attachment_preview("holiday.mov"));
        let both = crate::attach_v1::AttachmentInner { file_b64: "QQ==".into(), ..offer };
        assert!(both.validate().is_err(), "an offer has no content");
    }
}
