//! The lasting signature of a message.
//!
//! The envelope signature only covers a sealed package, which nobody can check once it was
//! opened. This one covers what the message says, who wrote it, to whom, when and under which id.
//! It travels inside the sealed part, so no server sees it, and both devices keep it with the
//! message. Public keys alone are enough to check it.
//! `docs/GHALBOL_DM_MSG_V1.md` § Lasting signature.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::chat_about::About;
use crate::dm_transcript_store::StoredChatLine;
use crate::identity_sign::verify_identity_signature;
use crate::keystore_v1::DecryptedIdentity;
use crate::public_key_util::normalize_contact_identity_wire;

/// First field of what is signed, so that nothing else this key ever signs can pass as a message.
const LABEL: &str = "ghalbol:message:v1";
const FIELD: &str = "proof";
/// Room a sealed part keeps free for the proof.
pub(crate) const MAX_JSON_BYTES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    /// When the sender wrote the message, by the sender's clock.
    pub at_ms: i64,
    pub signature_hex: String,
    /// SHA-256 of the sound or file, so that the proof can be checked without it.
    pub content_sha256: Option<String>,
}

/// What a message says.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Content<'a> {
    /// `about` is the kind and message id as they are on the wire, also of a kind we don't know.
    Text { text: &'a str, about: Option<(&'a str, &'a str)> },
    Voice { sha256: &'a str, duration_ms: u32 },
    /// `caption` is empty when there is none.
    File { sha256: &'a str, name: &'a str, mime: &'a str, size: u64, caption: &'a str },
}

impl<'a> Content<'a> {
    pub(crate) fn text(text: &'a str, about: Option<&'a About>) -> Self {
        Content::Text { text, about: about.map(|a| (a.kind_name(), a.id.as_str())) }
    }

    /// The text of a sealed part.
    pub(crate) fn text_of(inner: &'a Value, text: &'a str) -> Self {
        let about = inner.get("about").and_then(|a| Some((a.get("kind")?.as_str()?, a.get("id")?.as_str()?)));
        Content::Text { text, about }
    }

    /// The file of a sealed part, whether it holds the bytes or only offers them.
    pub(crate) fn file_of(inner: &'a Value) -> Self {
        let field = |name| inner.get(name).and_then(Value::as_str);
        Content::File {
            sha256: field("sha256_plaintext").unwrap_or_default(),
            name: field("file_name").unwrap_or("file"),
            mime: field("mime_type").unwrap_or("application/octet-stream"),
            size: inner.get("size_plaintext").and_then(Value::as_u64).unwrap_or(0),
            caption: field("caption").unwrap_or_default(),
        }
    }

    fn sha256(&self) -> Option<String> {
        match self {
            Content::Text { .. } => None,
            Content::Voice { sha256, .. } | Content::File { sha256, .. } => Some(sha256.trim().to_string()),
        }
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn signed_bytes(
    sender: &str,
    recipient: &str,
    id: &str,
    at_ms: i64,
    content: &Content<'_>,
) -> Result<Vec<u8>, String> {
    let (sender, recipient) = (normalize_contact_identity_wire(sender)?, normalize_contact_identity_wire(recipient)?);
    let at = at_ms.to_string();
    let mut fields = vec![LABEL, &sender, &recipient, id, &at];
    let number;
    match *content {
        Content::Text { text, about } => {
            let (kind, of) = about.unwrap_or_default();
            fields.extend(["text", kind, of, text]);
        }
        Content::Voice { sha256, duration_ms } => {
            number = duration_ms.to_string();
            fields.extend(["voice", sha256.trim(), &number]);
        }
        Content::File { sha256, name, mime, size, caption } => {
            number = size.to_string();
            fields.extend(["file", sha256.trim(), name.trim(), mime.trim(), &number]);
            // Without one the signature is that of versions that know no captions.
            if !caption.is_empty() {
                fields.extend(["caption", caption]);
            }
        }
    }
    Ok(length_prefixed(&fields))
}

/// Every field is preceded by its length, so no two lists of fields have the same bytes.
pub(crate) fn length_prefixed(fields: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        out.extend((field.len() as u64).to_be_bytes());
        out.extend(field.as_bytes());
    }
    out
}

impl Proof {
    /// Signing the same message again gives the same proof: all three algorithms are deterministic.
    pub(crate) fn sign(
        sender: &DecryptedIdentity,
        recipient: &str,
        id: &str,
        at_ms: i64,
        content: &Content<'_>,
    ) -> Result<Self, String> {
        let bytes = signed_bytes(&sender.identity_wire(), recipient, id, at_ms, content)?;
        let signature_hex = hex::encode(sender.sign_message(&bytes)?);
        Ok(Self { at_ms, signature_hex, content_sha256: content.sha256() })
    }

    /// The proof for a row of ours that is about to be stored.
    pub(crate) fn for_own_row(recipient: &str, id: &str, at_ms: i64, content: &Content<'_>) -> Option<Self> {
        crate::session_runtime::unlocked_identity_clone()
            .map_err(|e| e.to_string())
            .and_then(|me| Self::sign(&me, recipient, id, at_ms, content))
            .inspect_err(|e| crate::flow_log::warn("DM/store", format!("message {id} kept without signature: {e}")))
            .ok()
    }

    pub(crate) fn verify(
        &self,
        sender: &str,
        recipient: &str,
        id: &str,
        content: &Content<'_>,
    ) -> Result<(), String> {
        let bytes = signed_bytes(sender, recipient, id, self.at_ms, content)?;
        let signature = hex::decode(&self.signature_hex).map_err(|_| "message signature invalid")?;
        verify_identity_signature(sender, &bytes, &signature).map_err(|e| format!("message signature invalid: {e}"))
    }

    /// The checked proof of a sealed part that was sent to us. Versions before this one send none;
    /// one that does not fit the message is an error.
    pub(crate) fn of_inbound(
        inner: &Value,
        sender: &str,
        me: &str,
        id: &str,
        content: &Content<'_>,
    ) -> Result<Option<Self>, String> {
        let Some(raw) = inner.get(FIELD) else {
            return Ok(None);
        };
        let mut proof = Self::from_json(raw).ok_or("message signature invalid")?;
        proof.content_sha256 = content.sha256();
        proof.verify(sender, me, id, content)?;
        Ok(Some(proof))
    }

    /// The JSON object `inner` with this proof as its last field.
    pub(crate) fn add_to(&self, mut inner: Vec<u8>) -> Result<Vec<u8>, String> {
        if inner.pop() != Some(b'}') || inner.len() < 2 {
            return Err("sealed part is not a JSON object".into());
        }
        let proof = json!({ "at_ms": self.at_ms, "sig": self.signature_hex });
        inner.extend(format!(",\"{FIELD}\":{proof}}}").as_bytes());
        Ok(inner)
    }

    pub(crate) fn from_json(raw: &Value) -> Option<Self> {
        Some(Self {
            at_ms: raw.get("at_ms")?.as_i64()?,
            signature_hex: raw.get("sig")?.as_str()?.to_string(),
            content_sha256: raw.get("sha256").and_then(Value::as_str).map(str::to_string),
        })
    }

    /// As it is stored with the message.
    pub(crate) fn to_json(&self) -> Value {
        let mut out = json!({ "at_ms": self.at_ms, "sig": self.signature_hex });
        if let Some(hash) = &self.content_sha256 {
            out["sha256"] = json!(hash);
        }
        out
    }
}

/// True when the kept signature shows that `sender` wrote exactly this row to `recipient`.
pub fn row_is_proven(row: &StoredChatLine, sender: &str, recipient: &str) -> bool {
    let (Some(proof), Some(id)) = (&row.proof, row.message_id.as_deref()) else {
        return false;
    };
    let content = match (&proof.content_sha256, row.duration_ms) {
        (None, _) => Content::text(&row.text, row.about.as_ref()),
        (Some(sha256), Some(duration_ms)) => Content::Voice { sha256, duration_ms },
        (Some(sha256), None) => Content::File {
            sha256,
            name: row.file_name.as_deref().unwrap_or_default(),
            mime: row.mime_type.as_deref().unwrap_or_default(),
            size: row.size_bytes.unwrap_or_default(),
            caption: row.caption.as_deref().unwrap_or_default(),
        },
    };
    proof.verify(sender, recipient, id, &content).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_about::AboutKind;
    use crate::create_keystore_v1_with_algorithm;
    use crate::identity::IdentityAlgorithm::{self, *};

    fn person(algorithm: IdentityAlgorithm) -> DecryptedIdentity {
        create_keystore_v1_with_algorithm("pw", algorithm, None).unwrap().1
    }

    #[test]
    fn a_signature_fits_one_message_only() {
        let (a, b, c) = (person(Secp256k1).identity_wire(), person(Ed25519).identity_wire(), person(EcdsaP256));
        let c_wire = c.identity_wire();
        let reply = About::new(AboutKind::Reply, "m0").unwrap();
        let edit = About::new(AboutKind::Edit, "m0").unwrap();
        let other = About::new(AboutKind::Reply, "m9").unwrap();
        let said = Content::text("yes", Some(&reply));
        let proof = Proof::sign(&c, &a, "m1", 5, &said).unwrap();
        proof.verify(&c_wire, &a, "m1", &said).unwrap();
        let fails = |p: &Proof, from: &str, to: &str, id: &str, content: Content<'_>| {
            assert!(p.verify(from, to, id, &content).unwrap_err().contains("invalid"));
        };
        fails(&proof, &c_wire, &b, "m1", said);
        fails(&proof, &b, &a, "m1", said);
        fails(&proof, &c_wire, &a, "m2", said);
        fails(&proof, &c_wire, &a, "m1", Content::text("no", Some(&reply)));
        for about in [None, Some(&edit), Some(&other)] {
            fails(&proof, &c_wire, &a, "m1", Content::text("yes", about));
        }
        fails(&Proof { at_ms: 6, ..proof.clone() }, &c_wire, &a, "m1", said);
    }

    #[test]
    fn a_signature_covers_what_is_written_below_a_photo() {
        let (a, b) = (person(Ed25519), person(Secp256k1).identity_wire());
        let photo = |caption| Content::File { sha256: "00ff", name: "sea.jpg", mime: "image/jpeg", size: 9, caption };
        let proof = Proof::sign(&a, &b, "m1", 5, &photo("our sea")).unwrap();
        let checked = |caption| proof.verify(&a.identity_wire(), &b, "m1", &photo(caption));
        checked("our sea").unwrap();
        assert!(checked("").is_err() && checked("your sea").is_err());
    }

    #[test]
    fn fields_cannot_run_into_each_other() {
        let a = person(Ed25519).identity_wire();
        let bytes = |text, kind, of| signed_bytes(&a, &a, "m", 1, &Content::Text { text, about: Some((kind, of)) }).unwrap();
        assert_ne!(bytes("c", "a", "b"), bytes("bc", "a", ""));
        assert_ne!(bytes("c", "ab", ""), bytes("c", "a", "b"));
    }

    #[test]
    fn every_algorithm_gives_the_same_signature_again() {
        for algorithm in [Secp256k1, Ed25519, EcdsaP256] {
            let (a, b) = (person(algorithm), person(Ed25519).identity_wire());
            let sound = sha256_hex(b"opus");
            let content = Content::Voice { sha256: &sound, duration_ms: 900 };
            let proof = Proof::sign(&a, &b, "v1", 7, &content).unwrap();
            assert_eq!(proof, Proof::sign(&a, &b, "v1", 7, &content).unwrap());
            assert_eq!(Proof::from_json(&proof.to_json()).as_ref(), Some(&proof));
            let longer = Content::Voice { sha256: &sound, duration_ms: 901 };
            assert!(proof.verify(&a.identity_wire(), &b, "v1", &longer).is_err());
        }
    }

    #[test]
    fn it_fits_in_the_room_kept_for_it() {
        let a = person(Secp256k1);
        let content = Content::text("x", None);
        let proof = Proof::sign(&a, &a.identity_wire(), "m", i64::MIN, &content).unwrap();
        assert!(proof.add_to(b"{\"a\":1}".to_vec()).unwrap().len() - 7 <= MAX_JSON_BYTES);
        assert!(proof.add_to(b"[]".to_vec()).is_err());
    }

    #[test]
    fn a_proof_that_is_not_one_is_refused_and_none_is_accepted() {
        let a = person(Secp256k1).identity_wire();
        let content = Content::text("x", None);
        let read = |inner: Value| Proof::of_inbound(&inner, &a, &a, "m", &content);
        assert_eq!(read(json!({ "text": "x" })), Ok(None));
        for bad in [json!(null), json!({}), json!({ "at_ms": 1, "sig": "zz" }), json!({ "at_ms": 1, "sig": "" })] {
            assert!(read(json!({ "text": "x", "proof": bad })).unwrap_err().contains("invalid"));
        }
    }
}
