//! Getting a chat back from the other person after a reinstall or on a new device.
//!
//! The question is an ordinary signed message, so both people see it and older versions show its
//! text. Nothing goes out until the other person agrees. The answer is the chat as that device has
//! it, in parts, each sealed for the one who asked. Every message in it that was signed is checked
//! against the signature its writer once made; one that has none is marked.
//! `docs/GHALBOL_DM_MSG_V1.md` § Old messages again.

use serde_json::Value;

use crate::chat_about::{About, AboutKind};
use crate::delivery_msg_v1::validate_delivery_message_id;
use crate::dm_transcript_store::{self as store, StoredChatLine};
use crate::message_proof::row_is_proven;

/// Row that stands for one part of an answer, on both devices. The chat does not show it. On the
/// device that answers its text says which time it covers, and the outbox sends it like a message.
pub(crate) const PART: &str = "chat_history";
/// Messages of one part, as JSON. Sealed and in hex it stays far below what the mailbox takes.
const PART_BYTES: usize = 1024 * 1024;

/// The messages of a chat that can be sent again, oldest first. Calls are each device's own notes,
/// and what was deleted stays deleted.
fn rows_to_send(rows: Vec<StoredChatLine>) -> Vec<StoredChatLine> {
    rows.into_iter()
        .filter(|row| {
            let sent = matches!(row.msg_kind.as_str(), "" | "text" | "voice" | "attachment_offer");
            let arrived = !row.outgoing || !matches!(row.delivery.as_str(), "pending" | "failed");
            let question = row.about.as_ref().is_some_and(|a| a.kind == AboutKind::AskHistory);
            sent && arrived && !question && row.message_id.is_some() && row.created_at_ms.is_some()
        })
        .collect()
}

/// A message without what only means something on this device.
fn to_wire(row: &StoredChatLine) -> Value {
    let mut out = row.to_json();
    if let Some(fields) = out.as_object_mut() {
        for name in [
            "from", "delivery", "received_at_ms", "receipt", "read_ack_sent", "played_ack_sent", "audio_path",
            "local_path",
        ] {
            fields.remove(name);
        }
    }
    out
}

fn time(row: &StoredChatLine) -> i64 {
    row.created_at_ms.unwrap_or(0)
}

/// Times that split a chat into parts, as `after..until`.
fn split(rows: &[StoredChatLine], part_bytes: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut after, mut bytes) = (i64::MIN, 0);
    for (n, row) in rows.iter().enumerate() {
        bytes += to_wire(row).to_string().len();
        let last = n + 1 == rows.len();
        if last || (bytes >= part_bytes && time(&rows[n + 1]) > time(row)) {
            parts.push(format!("{after}..{}", time(row)));
            (after, bytes) = (time(row), 0);
        }
    }
    parts
}

/// What the part `range` holds now: something deleted since the person agreed is not in it.
pub(crate) fn part(app_namespace: &str, peer: &str, range: &str) -> Result<Vec<Value>, String> {
    let (after, until) = range
        .split_once("..")
        .and_then(|(a, u)| Some((a.parse::<i64>().ok()?, u.parse::<i64>().ok()?)))
        .ok_or("part of a chat invalid")?;
    let rows = store::load_merged(app_namespace, &[peer.to_string()], None).map_err(|e| e.to_string())?;
    Ok(rows_to_send(rows).iter().filter(|r| time(r) > after && time(r) <= until).map(to_wire).collect())
}

/// True while a question of ours from the last day has no answer. After that it may be asked again.
pub(crate) fn is_waiting(app_namespace: &str, peer: &str, now_ms: i64) -> Result<bool, String> {
    const DAY_MS: i64 = 24 * 60 * 60 * 1000;
    let rows = store::load_merged(app_namespace, &[peer.to_string()], None).map_err(|e| e.to_string())?;
    let asked = rows.iter().rfind(|r| {
        r.outgoing
            && r.msg_kind != PART
            && r.delivery != "failed"
            && r.about.as_ref().is_some_and(|a| a.kind == AboutKind::AskHistory)
    });
    let Some(asked) = asked else {
        return Ok(false);
    };
    let answered = rows
        .iter()
        .any(|r| r.msg_kind == PART && r.about.as_ref().map(|a| a.id.as_str()) == asked.message_id.as_deref());
    Ok(!answered && now_ms - time(asked) < DAY_MS)
}

/// Old messages go only to a contact who is not blocked. Somebody can be blocked after an answer was
/// queued, so this is asked again for every part.
pub(crate) fn may_have(app_namespace: &str, peer: &str) -> Result<bool, String> {
    let contact = crate::contacts_v1::find_by_public_key(app_namespace, peer).map_err(|e| e.to_string())?;
    Ok(contact.is_some() && !crate::contacts_v1::is_shut_out(app_namespace, peer))
}

/// Queue the chat for the person who asked with message `question`.
pub(crate) fn answer(app_namespace: &str, peer: &str, question: &str, now_ms: i64) -> Result<(), String> {
    if !may_have(app_namespace, peer)? {
        return Err("contact not found".into());
    }
    let rows = store::load_merged(app_namespace, &[peer.to_string()], None).map_err(|e| e.to_string())?;
    let about = About::new(AboutKind::AskHistory, question).ok_or("message id invalid")?;
    let me = crate::session_runtime::unlocked_identity_clone()?.identity_wire();
    let asked = |r: &StoredChatLine| {
        !r.outgoing
            && r.message_id.as_deref() == Some(question)
            && r.about.as_ref().is_some_and(|a| a.kind == about.kind)
            && row_is_proven(r, peer, &me)
    };
    if !rows.iter().any(asked) {
        return Err("That message is no longer here".into());
    }
    if rows.iter().any(|r| r.outgoing && r.msg_kind == PART && r.delivery != "failed" && r.about.as_ref() == Some(&about)) {
        return Ok(());
    }
    let mut ranges = split(&rows_to_send(rows), PART_BYTES);
    if ranges.is_empty() {
        // An empty part still tells the other side that there was nothing.
        ranges.push("0..0".into());
    }
    let parts = ranges
        .into_iter()
        .map(|range| part_row(&crate::connect::new_msg_id_for_ffi(), true, &range, &about, now_ms))
        .collect();
    store::add_history(app_namespace, peer, parts).map_err(|e| e.to_string())
}

fn part_row(id: &str, outgoing: bool, text: &str, about: &About, at_ms: i64) -> StoredChatLine {
    StoredChatLine {
        local_id: id.to_string(),
        text: text.to_string(),
        outgoing,
        from: None,
        message_id: Some(id.to_string()),
        delivery: "pending".into(),
        created_at_ms: Some(at_ms),
        received_at_ms: None,
        read_ack_sent: !outgoing,
        played_ack_sent: !outgoing,
        about: Some(about.clone()),
        proof: None,
        receipt: None,
        no_proof: false,
        msg_kind: PART.into(),
        duration_ms: None,
        audio_path: None,
        file_name: None,
        caption: None,
        mime_type: None,
        size_bytes: None,
        local_path: None,
    }
}

/// Take in one part that `peer` sent. Counts only as an answer to a question of ours.
pub(crate) fn receive(
    app_namespace: &str,
    me: &str,
    peer: &str,
    message_id: &str,
    question: &str,
    rows: &[Value],
    now_ms: i64,
) -> Result<bool, String> {
    let have = store::load_merged(app_namespace, &[peer.to_string()], None).map_err(|e| e.to_string())?;
    let about = About::new(AboutKind::AskHistory, question).ok_or("message id invalid")?;
    let asked_at = have
        .iter()
        .find(|r| {
            r.outgoing
                && r.message_id.as_deref() == Some(question)
                && r.about.as_ref().is_some_and(|a| a.kind == AboutKind::AskHistory)
        })
        .map(time);
    let Some(asked_at) = asked_at else {
        return Ok(false);
    };
    let mut lines: Vec<StoredChatLine> =
        rows.iter().filter_map(|raw| from_wire(raw, me, peer, asked_at)).collect();
    let (sent, kept) = (rows.len(), lines.len());
    if kept < sent {
        crate::flow_log::warn("DM/store", format!("old messages: {} of {sent} refused", sent - kept));
    }
    lines.push(part_row(message_id, false, "", &about, now_ms));
    store::add_history(app_namespace, peer, lines).map_err(|e| e.to_string())?;
    Ok(true)
}

/// One message as this device keeps it, or `None` if it is not what its writer signed, or says
/// more than an unsigned one may.
fn from_wire(raw: &Value, me: &str, peer: &str, asked_at: i64) -> Option<StoredChatLine> {
    let mut row = StoredChatLine::from_json(raw)?;
    validate_delivery_message_id(row.message_id.as_deref()?).ok()?;
    if row.text.len() > crate::host::MAX_TEXT_DM_BYTES {
        return None;
    }
    // The other side of the same chat.
    row.outgoing = !row.outgoing;
    let (writer, reader) = if row.outgoing { (me, peer) } else { (peer, me) };
    match &row.proof {
        Some(proof) => {
            if !row_is_proven(&row, writer, reader) {
                return None;
            }
            // Only what the signature covers is taken over.
            row.no_proof = false;
            row.created_at_ms = Some(proof.at_ms);
            row.msg_kind = match (&proof.content_sha256, row.duration_ms) {
                (None, _) => "text",
                (Some(_), Some(_)) => "voice",
                (Some(_), None) => "attachment_offer",
            }
            .into();
        }
        None => {
            // Without a signature it may be shown, marked, but not change what somebody signed.
            let shown = row.about.as_ref().is_none_or(|a| matches!(a.kind, AboutKind::Reply | AboutKind::React));
            let known = matches!(row.msg_kind.as_str(), "text" | "voice" | "attachment_offer");
            if !shown || !known || time(&row) <= 0 || time(&row) > asked_at {
                return None;
            }
            row.no_proof = true;
        }
    }
    match row.msg_kind.as_str() {
        "voice" => {
            row.text = crate::voice_msg_v1::voice_preview(row.duration_ms?);
            row.mime_type = Some("audio/opus".into());
            row.file_name = None;
            row.caption = None;
            row.about = None;
        }
        "attachment_offer" => {
            row.text = crate::attach_v1::attachment_preview(row.file_name.as_deref()?);
            row.caption = row.caption.filter(|c| c.len() <= crate::attach_v1::MAX_CAPTION_BYTES);
            row.about = None;
        }
        _ => {
            row.duration_ms = None;
            row.file_name = None;
            row.caption = None;
            row.mime_type = None;
            row.size_bytes = None;
        }
    }
    row.from = (!row.outgoing).then(|| peer.to_string());
    let file = row.msg_kind != "text";
    row.delivery = match (row.outgoing, file) {
        (true, _) => "delivered",
        // Its file did not come along, and the sender no longer holds it ready.
        (false, true) => "not_here",
        (false, false) => "pending",
    }
    .into();
    // The other device was told long ago.
    row.read_ack_sent = true;
    row.played_ack_sent = true;
    row.received_at_ms = None;
    row.receipt = None;
    row.audio_path = None;
    row.local_path = None;
    Some(row)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::DecryptedIdentity;
    use crate::delivery_msg_v1::{DeliveryOpenedMessage, build_history_envelope, open_message_from_envelope};
    use crate::message_proof::{Content, Proof};
    use serde_json::json;

    const NS: &str = "test.resync";

    fn person() -> DecryptedIdentity {
        crate::create_keystore_v1("pw", None).unwrap().1
    }

    /// A message from `writer` to `reader` as the device of `keeper` has it.
    pub(crate) fn row(
        writer: &DecryptedIdentity,
        reader: &DecryptedIdentity,
        keeper: &DecryptedIdentity,
        id: &str,
        text: &str,
        about: Option<About>,
        at: i64,
    ) -> StoredChatLine {
        let mine = writer.identity_wire() == keeper.identity_wire();
        let raw = json!({ "local_id": id, "message_id": id, "text": text, "outgoing": mine,
            "delivery": if mine { "read" } else { "pending" }, "created_at_ms": at });
        let mut row = StoredChatLine::from_json(&raw).unwrap();
        row.proof = Some(
            Proof::sign(writer, &reader.identity_wire(), id, at, &Content::text(text, about.as_ref())).unwrap(),
        );
        row.about = about;
        row
    }

    fn about(kind: AboutKind, id: &str) -> Option<About> {
        About::new(kind, id)
    }

    #[test]
    fn a_chat_comes_back_from_the_other_person() {
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let (a, b) = (person(), person());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let shown = |peer: &str| store::thread_view_limited(NS, &[peer.to_string()], None, None).unwrap().lines;

        // B's device: it has the chat and gets the question.
        crate::session_runtime::install_unlocked_identity(b.clone()).unwrap();
        let said = |writer, reader, id: &str, text: &str, of, at| row(writer, reader, &b, id, text, of, at);
        let mut unsigned = said(&b, &a, "m4", "from an older app", None, 40);
        unsigned.proof = None;
        let mut unsent = said(&b, &a, "m5", "never arrived", None, 50);
        unsent.delivery = "failed".into();
        let mut call = said(&b, &a, "c1", "Missed call", None, 55);
        call.msg_kind = "call_event".into();
        let mut voice = said(&a, &b, "v1", "", None, 45);
        let sound = Content::Voice { sha256: "00ff", duration_ms: 2_000 };
        voice.proof = Some(Proof::sign(&a, &b_wire, "v1", 45, &sound).unwrap());
        (voice.msg_kind, voice.duration_ms, voice.audio_path) = ("voice".into(), Some(2_000), Some("/b/v1.opus".into()));
        // Large files, as their offers were signed. The one from A is still on its way to B.
        let file = |writer: &DecryptedIdentity, reader: &DecryptedIdentity, id: &str, at| {
            let mut row = row(writer, reader, &b, id, "film.mov", None, at);
            let content = Content::File { sha256: "11ee", name: "film.mov", mime: "video/quicktime", size: 3_000_000_000, caption: "" };
            row.proof = Some(Proof::sign(writer, &reader.identity_wire(), id, at, &content).unwrap());
            (row.msg_kind, row.size_bytes) = ("attachment_offer".into(), Some(3_000_000_000));
            (row.file_name, row.mime_type) = (Some("film.mov".into()), Some("video/quicktime".into()));
            row
        };
        let mut sent_file = file(&b, &a, "f1", 46);
        sent_file.local_path = Some("/b/film.mov".into());
        let chat = vec![
            sent_file,
            file(&a, &b, "f2", 47),
            said(&a, &b, "m1", "hello", None, 10),
            said(&b, &a, "m2", "helo back", about(AboutKind::Reply, "m1"), 20),
            said(&b, &a, "e2", "hello back", about(AboutKind::Edit, "m2"), 25),
            said(&a, &b, "m3", "a secret", None, 30),
            said(&a, &b, "d3", "", about(AboutKind::Delete, "m3"), 35),
            unsigned,
            voice,
            unsent,
            call,
            said(&a, &b, "q1", "Please send them", about(AboutKind::AskHistory, "chat"), 100),
        ];
        store::add_history(NS, &a_wire, chat).unwrap();
        crate::host::add_contact(NS, &a_wire, None).unwrap();
        crate::host::set_blocked(NS, &a_wire, true).unwrap();
        assert!(answer(NS, &a_wire, "q1", 200).is_err(), "nothing for somebody who is blocked");
        crate::host::set_blocked(NS, &a_wire, false).unwrap();
        assert_eq!(shown(&a_wire).last().unwrap().question, Some(crate::chat_about::Question::Open));
        assert!(answer(NS, &a_wire, "m1", 200).is_err(), "nobody asked with that message");
        answer(NS, &a_wire, "q1", 200).unwrap();
        answer(NS, &a_wire, "q1", 201).unwrap();
        assert_eq!(shown(&a_wire).last().unwrap().question, Some(crate::chat_about::Question::Answered));
        let queued: Vec<StoredChatLine> = store::load_merged(NS, &[a_wire.clone()], None).unwrap();
        let queued: Vec<_> = queued.into_iter().filter(|r| r.msg_kind == PART).collect();
        assert_eq!(queued.len(), 1, "agreeing twice sends once");
        let rows = part(NS, &a_wire, &queued[0].text).unwrap();
        let all = json!(rows).to_string();
        assert!(!all.contains("a secret") && !all.contains("/b/") && !all.contains("never arrived"), "{all}");
        let envelope = build_history_envelope(&b, "p1", &a_wire, "q1", &rows, 300).unwrap();

        // A's new device: only the question is there.
        crate::session_runtime::install_unlocked_identity(a.clone()).unwrap();
        let DeliveryOpenedMessage::History { question, rows, .. } = open_message_from_envelope(&a, &envelope).unwrap()
        else {
            panic!("not an answer");
        };
        assert!(!receive(NS, &a_wire, &b_wire, "p1", &question, &rows, 400).unwrap(), "A did not ask");
        assert!(shown(&b_wire).is_empty());
        let asked = row(&a, &b, &a, "q1", "Please send them", about(AboutKind::AskHistory, "chat"), 100);
        store::add_history(NS, &b_wire, vec![asked]).unwrap();
        assert!(is_waiting(NS, &b_wire, 200).unwrap());
        assert!(!is_waiting(NS, &b_wire, 200 + 24 * 60 * 60 * 1000).unwrap(), "may ask again a day later");
        for _ in 0..2 {
            assert!(receive(NS, &a_wire, &b_wire, "p1", &question, &rows, 400).unwrap());
        }
        assert!(!is_waiting(NS, &b_wire, 401).unwrap());
        let back = shown(&b_wire);
        let film = crate::attach_v1::attachment_preview("film.mov");
        let told: Vec<(&str, bool, bool)> =
            back.iter().map(|s| (s.line.text.as_str(), s.line.outgoing, s.unsigned)).collect();
        assert_eq!(told, [
            ("hello", true, false),
            ("hello back", false, false),
            ("from an older app", false, true),
            ("Voice message 0:02", true, false),
            (film.as_str(), false, false),
            (film.as_str(), true, false),
            ("Please send them", true, false),
        ]);
        assert_eq!(back[1].earlier[0].text, "helo back");
        assert_eq!(back[1].reply_to.as_ref().unwrap().text, "hello");
        assert_eq!(back[6].question, Some(crate::chat_about::Question::Answered));
        let kept = store::load_merged(NS, &[b_wire], None).unwrap();
        let files: Vec<_> = kept.iter().filter(|r| r.msg_kind == "attachment_offer").collect();
        assert!(files.iter().all(|f| f.size_bytes == Some(3_000_000_000) && f.local_path.is_none()));
        assert_eq!([files[0].delivery.as_str(), files[1].delivery.as_str()], ["not_here", "delivered"]);
        assert!(crate::file_transfer::standings(NS).is_empty(), "nothing waits for a file that is only named");
        assert!(kept.iter().all(|r| r.outgoing || r.read_ack_sent), "no late \"read\" for old messages");
    }

    #[test]
    fn what_was_changed_is_refused_and_nothing_unsigned_changes_a_message() {
        let (a, b) = (person(), person());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let take = |raw: Value| from_wire(&raw, &a_wire, &b_wire, 100);
        let a_said = to_wire(&row(&a, &b, &b, "m1", "yes", None, 10));
        assert_eq!(take(a_said.clone()).unwrap().created_at_ms, Some(10));
        let changed = |name: &str, value: Value| {
            let mut raw = a_said.clone();
            raw[name] = value;
            take(raw)
        };
        assert!(changed("text", json!("no")).is_none());
        assert!(changed("message_id", json!("m2")).is_none());
        assert!(changed("outgoing", json!(true)).is_none(), "A's words are not B's");
        assert!(changed("about", json!({ "kind": "delete", "id": "m9" })).is_none());
        // What the signature does not cover is not believed.
        assert_eq!(changed("created_at_ms", json!(77)).unwrap().created_at_ms, Some(10));
        assert_eq!(changed("msg_kind", json!("deleted")).unwrap().msg_kind, "text");
        assert!(!changed("no_proof", json!(true)).unwrap().no_proof);
        let receipt = json!({ "state": "read", "at_ms": 11, "sig": "00" });
        assert!(changed("receipt", receipt.clone()).unwrap().receipt.is_none());
        let mut read = row(&b, &a, &b, "m7", "hi", None, 12);
        read.receipt = crate::receipt::Receipt::from_json(&receipt);
        assert!(read.receipt.is_some() && to_wire(&read).get("receipt").is_none());

        let mut bare = a_said.clone();
        bare.as_object_mut().unwrap().remove("proof");
        assert!(take(bare.clone()).unwrap().no_proof);
        for (name, value) in [
            ("about", json!({ "kind": "edit", "id": "m0" })),
            ("about", json!({ "kind": "delete", "id": "m0" })),
            ("about", json!({ "kind": "ask_history", "id": "chat" })),
            ("msg_kind", json!("call_event")),
            ("msg_kind", json!(PART)),
            ("created_at_ms", json!(101)),
            ("text", json!("x".repeat(crate::host::MAX_TEXT_DM_BYTES + 1))),
        ] {
            let mut raw = bare.clone();
            raw[name] = value;
            assert!(take(raw).is_none(), "{name}");
        }
    }

    /// Only what is known about it comes back: neither the file nor the sound is sent.
    #[test]
    fn a_file_and_a_voice_note_come_back_as_entries_without_content() {
        let (a, b) = (person(), person());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let photo = Content::File { sha256: "00ff", name: "tea.jpg", mime: "image/jpeg", size: 9, caption: "our tea" };
        let sound = Content::Voice { sha256: "00ff", duration_ms: 2_000 };
        for (writer, reader) in [(&a, &b), (&b, &a)] {
            for (kind, content) in [("attachment_offer", &photo), ("voice", &sound)] {
                // As B's device has it.
                let mut kept = row(writer, reader, &b, "f1", "", None, 10);
                kept.proof = Some(Proof::sign(writer, &reader.identity_wire(), "f1", 10, content).unwrap());
                kept.msg_kind = kind.into();
                if kind == "voice" {
                    (kept.duration_ms, kept.audio_path) = (Some(2_000), Some("/b/f1.opus".into()));
                } else {
                    (kept.file_name, kept.mime_type) = (Some("tea.jpg".into()), Some("image/jpeg".into()));
                    kept.caption = Some("our tea".into());
                    (kept.size_bytes, kept.local_path) = (Some(9), Some("/b/tea.jpg".into()));
                }
                let sent = to_wire(&kept);
                assert!(!sent.to_string().contains("/b/"), "{sent}");
                let back = from_wire(&sent, &a_wire, &b_wire, 100).unwrap();
                let mine = writer.identity_wire() == a_wire;
                assert_eq!((back.outgoing, back.msg_kind.as_str(), back.no_proof), (mine, kind, false));
                assert_eq!(back.delivery, if mine { "delivered" } else { "not_here" });
                assert!(back.audio_path.is_none() && back.local_path.is_none());
                let mut other = sent.clone();
                other[if kind == "voice" { "duration_ms" } else { "file_name" }] =
                    if kind == "voice" { json!(9_000) } else { json!("other.jpg") };
                assert!(from_wire(&other, &a_wire, &b_wire, 100).is_none(), "{kind} is not what was signed");
            }
        }
    }

    /// Versions before this one look only for `text`, and take `status` or another `kind` for
    /// something else.
    #[test]
    fn an_older_app_shows_the_question_as_a_message() {
        let (a, b) = (person(), person());
        let ask = about(AboutKind::AskHistory, "chat");
        let question = "Can you send me our chat again?";
        let envelope = crate::delivery_msg_v1::build_text_envelope(
            &a, "q1", &b.identity_wire(), question, ask.as_ref(), 100, 100,
        )
        .unwrap();
        let (.., plain) = crate::delivery_msg_v1::open_plain_from_envelope(&b, &envelope).unwrap();
        let inner: Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(inner["text"], question);
        let mut names: Vec<&str> = inner.as_object().unwrap().keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["about", "proof", "text"]);
    }

    #[test]
    fn a_long_chat_is_split_without_losing_or_doubling_a_message() {
        let raw = |n: i64| json!({ "local_id": n.to_string(), "message_id": n.to_string(), "text": "x".repeat(50), "created_at_ms": n / 3 });
        let rows: Vec<StoredChatLine> = (0..300).map(|n| StoredChatLine::from_json(&raw(n)).unwrap()).collect();
        let parts = split(&rows, 2_000);
        assert!(parts.len() > 5, "{parts:?}");
        let mut count = 0;
        let mut before = i64::MIN;
        for part in parts {
            let (after, until) = part.split_once("..").unwrap();
            let (after, until): (i64, i64) = (after.parse().unwrap(), until.parse().unwrap());
            assert_eq!(after, before);
            count += rows.iter().filter(|r| time(r) > after && time(r) <= until).count();
            before = until;
        }
        assert_eq!(count, 300);
        assert!(split(&[], 2_000).is_empty());
    }
}
