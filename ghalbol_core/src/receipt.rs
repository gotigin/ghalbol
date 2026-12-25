//! Receipts the recipient signs: this message reached me, I read it, I heard it.
//!
//! The delivery server passes them on, so the sender's app checks the signature instead of taking
//! the server's word. `docs/GHALBOL_DM_MSG_V1.md` § Signed receipts.

use serde_json::{Value, json};

use crate::identity_sign::verify_identity_signature;
use crate::keystore_v1::DecryptedIdentity;
use crate::message_proof::length_prefixed;
use crate::public_key_util::normalize_contact_identity_wire;

/// First field of what is signed, so that nothing else this key ever signs can pass as a receipt.
const LABEL: &str = "ghalbol:receipt:v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// `delivered`, `read` or `played`.
    pub state: String,
    /// When it happened, by the recipient's clock.
    pub at_ms: i64,
    pub signature_hex: String,
}

fn signed_bytes(recipient: &str, sender: &str, message_id: &str, state: &str, at_ms: i64) -> Result<Vec<u8>, String> {
    let (recipient, sender) = (normalize_contact_identity_wire(recipient)?, normalize_contact_identity_wire(sender)?);
    Ok(length_prefixed(&[LABEL, &recipient, &sender, message_id, state, &at_ms.to_string()]))
}

impl Receipt {
    /// `me` got a message from `sender`.
    pub(crate) fn sign(
        me: &DecryptedIdentity,
        sender: &str,
        message_id: &str,
        state: &str,
        at_ms: i64,
    ) -> Result<Self, String> {
        let bytes = signed_bytes(&me.identity_wire(), sender, message_id, state, at_ms)?;
        let signature_hex = hex::encode(me.sign_message(&bytes)?);
        Ok(Self { state: state.into(), at_ms, signature_hex })
    }

    /// Whether `recipient` signed this for the message `message_id` of `sender`.
    pub fn verify(&self, recipient: &str, sender: &str, message_id: &str) -> Result<(), String> {
        let bytes = signed_bytes(recipient, sender, message_id, &self.state, self.at_ms)?;
        let signature = hex::decode(&self.signature_hex).map_err(|_| "receipt signature invalid")?;
        verify_identity_signature(recipient, &bytes, &signature).map_err(|e| format!("receipt signature invalid: {e}"))
    }

    pub(crate) fn from_json(raw: &Value) -> Option<Self> {
        let state = raw.get("state")?.as_str()?;
        matches!(state, "delivered" | "read" | "played").then_some(())?;
        Some(Self {
            state: state.into(),
            at_ms: raw.get("at_ms")?.as_i64()?,
            signature_hex: raw.get("sig")?.as_str()?.into(),
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "state": self.state, "at_ms": self.at_ms, "sig": self.signature_hex })
    }
}

/// What the delivery server says about one message of ours.
#[derive(Clone, Debug)]
pub struct MailboxClaim {
    pub message_id: String,
    pub recipient_wire: String,
    /// `delivered`, `read`, `played`, `expired`, …
    pub state: String,
    /// When it was delivered, by the server's clock.
    pub delivered_at_ms: Option<i64>,
    pub receipt: Option<Value>,
}

impl MailboxClaim {
    /// From a row of `mailbox.outbox.snapshot`, which names the state, or from a
    /// `message.*_to_sender` push, whose type does.
    pub(crate) fn from_frame(frame: &Value) -> Option<Self> {
        let field = |name| frame.get(name).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let state = match field("type") {
            Some("message.ack_to_sender") => "delivered",
            Some("message.read_to_sender") => "read",
            Some("message.played_to_sender") => "played",
            _ => field("state")?,
        };
        Some(Self {
            message_id: field("message_id")?.into(),
            recipient_wire: field("recipient_wire")?.into(),
            state: state.into(),
            delivered_at_ms: frame.get("delivered_at_ms").and_then(Value::as_i64).filter(|t| *t > 0),
            receipt: frame.get("receipt").cloned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_keystore_v1_with_algorithm;
    use crate::identity::IdentityAlgorithm::*;

    #[test]
    fn a_receipt_fits_one_message_one_state_and_one_time() {
        for algorithm in [Secp256k1, Ed25519, EcdsaP256] {
            let me = create_keystore_v1_with_algorithm("pw", algorithm, None).unwrap().1;
            let sender = create_keystore_v1_with_algorithm("pw", Ed25519, None).unwrap().1.identity_wire();
            let wire = me.identity_wire();
            let receipt = Receipt::sign(&me, &sender, "m1", "read", 5).unwrap();
            receipt.verify(&wire, &sender, "m1").unwrap();
            assert_eq!(Receipt::from_json(&receipt.to_json()).as_ref(), Some(&receipt));
            assert!(receipt.verify(&sender, &sender, "m1").is_err());
            assert!(receipt.verify(&wire, &wire, "m1").is_err());
            assert!(receipt.verify(&wire, &sender, "m2").is_err());
            assert!(Receipt { state: "played".into(), ..receipt.clone() }.verify(&wire, &sender, "m1").is_err());
            assert!(Receipt { at_ms: 6, ..receipt }.verify(&wire, &sender, "m1").is_err());
        }
    }

    #[test]
    fn only_receipt_states_are_receipts() {
        for state in ["delivered", "read", "played"] {
            assert!(Receipt::from_json(&json!({ "state": state, "at_ms": 1, "sig": "00" })).is_some());
        }
        assert!(Receipt::from_json(&json!({ "state": "expired", "at_ms": 1, "sig": "00" })).is_none());
    }
}
