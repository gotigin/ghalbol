//! Messages about another message: replies, reactions, edits, pins and deletion.
//!
//! Each one is a normal text message whose sealed part also names the message it is about, so it
//! is encrypted, resent until it arrives and acknowledged like any text. Versions that do not
//! know the extra field show a reply, a reaction or an edit as plain text and ignore the rest.
//! `docs/GHALBOL_DM_MSG_V1.md` § Messages about a message.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::dm_transcript_store::StoredChatLine;

/// Row whose content its sender removed; the chat shows that there was a message.
pub(crate) const DELETED: &str = "deleted";
/// Row removed only on this device; kept without content so that a resend does not bring it back.
pub(crate) const HIDDEN: &str = "hidden";
/// Row taken back before the other device had it, while the mailbox still holds the message.
pub(crate) const HELD: &str = "held";
/// Shown for a deleted message; the `msg_preview_deleted` key translates it.
pub(crate) const DELETED_TEXT: &str = "This message was deleted";

const MAX_ID_BYTES: usize = 128;
const MAX_REACTION_BYTES: usize = 32;
const QUOTE_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutKind {
    Reply,
    /// The text is the emoji; empty takes the reaction back.
    React,
    /// The text is the new version of a text of the same sender; the earlier ones stay.
    Edit,
    /// Removes a message of the same sender for both people.
    Delete,
    Pin,
    Unpin,
    /// Asks for the messages of this chat, which the sender lost. An answer names the question.
    AskHistory,
    /// The sender's account is blocked for good; the id is the proof ([`crate::account_block`]).
    AccountBlocked,
}

const KINDS: [(AboutKind, &str); 8] = [
    (AboutKind::Reply, "reply"),
    (AboutKind::React, "react"),
    (AboutKind::Edit, "edit"),
    (AboutKind::Delete, "delete"),
    (AboutKind::Pin, "pin"),
    (AboutKind::Unpin, "unpin"),
    (AboutKind::AskHistory, "ask_history"),
    (AboutKind::AccountBlocked, "account_blocked"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub kind: AboutKind,
    /// Message id this is about.
    pub id: String,
}

impl About {
    pub(crate) fn new(kind: AboutKind, id: &str) -> Option<Self> {
        let id = id.trim();
        let valid = !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control);
        valid.then(|| Self { kind, id: id.to_string() })
    }

    pub(crate) fn from_json(raw: &Value) -> Option<Self> {
        let name = raw.get("kind")?.as_str()?;
        let (kind, _) = KINDS.iter().find(|(_, n)| *n == name)?;
        Self::new(*kind, raw.get("id")?.as_str()?)
    }

    pub(crate) fn kind_name(&self) -> &'static str {
        KINDS.iter().find(|(k, _)| *k == self.kind).map_or("", |(_, n)| *n)
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "kind": self.kind_name(), "id": self.id })
    }
}

/// True for a row that is itself a message to show, not a change to another one.
pub(crate) fn is_message(about: Option<&About>) -> bool {
    about.is_none_or(|a| matches!(a.kind, AboutKind::Reply | AboutKind::AskHistory | AboutKind::AccountBlocked))
}

/// What stands in the place of a message taken back before it arrived: a text that changes nothing,
/// under the id of the message. The mailbox puts it in the place of the message it holds, and an
/// app that receives it shows nothing.
pub(crate) fn nothing_for(message_id: &str) -> Option<About> {
    About::new(AboutKind::Unpin, message_id)
}

/// Whether what is sent or stored under `message_id` is only [`nothing_for`] it.
pub(crate) fn is_taken_back(message_id: &str, about: Option<&About>) -> bool {
    about.is_some_and(|a| a.kind == AboutKind::Unpin && a.id == message_id.trim())
}

/// The part of a text message that is sealed.
pub(crate) fn text_inner(text: &str, about: Option<&About>) -> Value {
    let mut inner = json!({ "text": text });
    if let Some(about) = about {
        inner["about"] = about.to_json();
    }
    inner
}

/// What a sealed text says it is about. An unknown kind reads as a plain message.
pub(crate) fn about_of(inner: &Value) -> Option<About> {
    inner.get("about").and_then(About::from_json)
}

/// Content of a row removed; its id and state stay, so acks and resends still match it.
pub(crate) fn erase(line: &StoredChatLine, kind: &str) -> StoredChatLine {
    let mut out = line.clone();
    out.text = String::new();
    out.msg_kind = kind.to_string();
    out.about = None;
    // Either half of the proof would let someone test what the text was.
    out.proof = None;
    out.no_proof = false;
    out.duration_ms = None;
    out.audio_path = None;
    out.file_name = None;
    out.caption = None;
    out.mime_type = None;
    out.size_bytes = None;
    out.local_path = None;
    if out.outgoing && matches!(out.delivery.as_str(), "pending" | "failed") {
        // Nothing left to send.
        out.delivery = "sent".to_string();
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quote {
    pub id: String,
    pub text: String,
    pub outgoing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub text: String,
    pub at_ms: i64,
}

/// A message as the chat shows it, with everything that was said about it.
#[derive(Clone, Debug)]
pub(crate) struct ShownLine {
    /// With the newest text, and with how far that text got.
    pub line: StoredChatLine,
    /// Earlier versions, oldest first.
    pub earlier: Vec<Version>,
    /// When the text shown was written, 0 when it was never edited.
    pub edited_ms: i64,
    /// The row whose delivery is shown: the message itself or its last edit.
    pub resend_id: String,
    pub reply_to: Option<Quote>,
    pub my_reaction: String,
    pub their_reaction: String,
    /// The text shown came without a signature from someone whose app already signs.
    pub unsigned: bool,
    pub question: Option<Question>,
}

/// A question for the old messages of this chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    Open,
    /// The messages were sent, or came.
    Answered,
}

pub(crate) struct Shown {
    pub lines: Vec<ShownLine>,
    /// Message pinned last and not unpinned since.
    pub pinned: Option<Quote>,
}

fn quote(line: &StoredChatLine) -> Quote {
    let text = match line.caption.as_deref() {
        _ if line.msg_kind == DELETED => DELETED_TEXT,
        Some(caption) => caption.trim(),
        None => line.text.trim(),
    };
    let mut short: String = text.chars().take(QUOTE_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    let id = line.message_id.clone().unwrap_or_default();
    Quote { id, text: short.replace('\n', " "), outgoing: line.outgoing }
}

pub(crate) fn is_text(line: &StoredChatLine) -> bool {
    line.msg_kind.is_empty() || line.msg_kind == "text"
}

/// When the sender wrote a row; the row's own time can be that of a later upload.
fn written_ms(line: &StoredChatLine) -> i64 {
    line.proof.as_ref().map(|p| p.at_ms).or(line.created_at_ms).unwrap_or(0)
}

/// Put the newest of `edits` on their message and keep what it said before.
fn with_edits(
    mut line: StoredChatLine,
    mut edits: Vec<StoredChatLine>,
    unsigned: &HashSet<String>,
) -> ShownLine {
    if !is_text(&line) {
        edits.clear();
    }
    let mut earlier = Vec::new();
    let mut at_ms = written_ms(&line);
    let mut edited_ms = 0;
    let mut resend_id = line.message_id.clone().unwrap_or_default();
    let mut shown_id = resend_id.clone();
    // Without the message itself its edits say nothing to the other side.
    let lost = line.delivery == "failed";
    // The sender's clock: a mailbox may hand them over in another order.
    edits.sort_by_key(written_ms);
    for edit in edits {
        let written = written_ms(&edit);
        // The same text again is an edit that was resent.
        if edit.text != line.text {
            let text = std::mem::replace(&mut line.text, edit.text);
            earlier.push(Version { text, at_ms });
            (at_ms, edited_ms) = (written, written);
            shown_id = edit.message_id.clone().unwrap_or_default();
        }
        if line.outgoing && !lost {
            line.delivery = edit.delivery;
            resend_id = edit.message_id.unwrap_or_default();
        }
    }
    // The proof of a blocked account is its own.
    let proven = !line.outgoing && line.about.as_ref().is_some_and(|a| a.kind == AboutKind::AccountBlocked);
    let unsigned = line.msg_kind != DELETED && !proven && unsigned.contains(&shown_id);
    ShownLine {
        line,
        earlier,
        edited_ms,
        resend_id,
        reply_to: None,
        my_reaction: String::new(),
        their_reaction: String::new(),
        unsigned,
        question: None,
    }
}

/// Merge the rows of one chat, oldest first, into what is shown.
pub(crate) fn shown(rows: Vec<StoredChatLine>) -> Shown {
    let mut reactions: HashMap<(String, bool), String> = HashMap::new();
    let mut edits: HashMap<(String, bool), Vec<StoredChatLine>> = HashMap::new();
    let mut pinned_id: Option<String> = None;
    let mut messages = Vec::new();
    // Older apps send no signature. Once somebody's app has sent one, a message without is marked.
    let mut they_sign = false;
    let mut unsigned: HashSet<String> = HashSet::new();
    let mut answered: HashSet<String> = HashSet::new();
    for row in rows {
        if row.no_proof {
            unsigned.extend(row.message_id.clone());
        }
        if row.msg_kind == crate::chat_resync::PART {
            answered.extend(row.about.filter(|_| row.delivery != "failed").map(|a| a.id));
            continue;
        }
        if !row.outgoing {
            they_sign |= row.proof.is_some();
            let sent = is_text(&row) || matches!(row.msg_kind.as_str(), "voice" | "attachment_offer");
            if they_sign && row.proof.is_none() && sent {
                unsigned.extend(row.message_id.clone());
            }
        }
        match row.about.as_ref() {
            Some(a) if a.kind == AboutKind::React => {
                if row.text.len() <= MAX_REACTION_BYTES {
                    reactions.insert((a.id.clone(), row.outgoing), row.text.trim().to_string());
                }
            }
            Some(a) if a.kind == AboutKind::Edit => {
                if !row.text.trim().is_empty() {
                    edits.entry((a.id.clone(), row.outgoing)).or_default().push(row);
                }
            }
            Some(a) if a.kind == AboutKind::Pin => pinned_id = Some(a.id.clone()),
            Some(a) if a.kind == AboutKind::Unpin => {
                if pinned_id.as_ref() == Some(&a.id) {
                    pinned_id = None;
                }
            }
            Some(a) if a.kind == AboutKind::Delete => {}
            _ if row.msg_kind == HIDDEN => {}
            _ => messages.push(row),
        }
    }
    // Only the edits of a message's own sender count.
    let messages: Vec<ShownLine> = messages
        .into_iter()
        .map(|line| {
            let key = (line.message_id.clone().unwrap_or_default(), line.outgoing);
            with_edits(line, edits.remove(&key).unwrap_or_default(), &unsigned)
        })
        .collect();
    let quotes: HashMap<String, Quote> = {
        let wanted: HashSet<&str> = messages
            .iter()
            .filter_map(|m| m.line.about.as_ref().map(|a| a.id.as_str()))
            .chain(pinned_id.as_deref())
            .collect();
        messages
            .iter()
            .map(|m| &m.line)
            .filter_map(|m| m.message_id.as_ref().map(|id| (id, m)))
            .filter(|(id, _)| wanted.contains(id.as_str()))
            .map(|(id, m)| (id.clone(), quote(m)))
            .collect()
    };
    let pinned = pinned_id.and_then(|id| {
        let gone = messages
            .iter()
            .map(|m| &m.line)
            .any(|m| m.message_id.as_deref() == Some(id.as_str()) && m.msg_kind == DELETED);
        quotes.get(&id).filter(|_| !gone).cloned()
    });
    let lines = messages
        .into_iter()
        .map(|mut shown| {
            let line = &shown.line;
            let id = line.message_id.clone().unwrap_or_default();
            let mut reaction = |outgoing| {
                reactions
                    .remove(&(id.clone(), outgoing))
                    .filter(|_| line.msg_kind != DELETED)
                    .unwrap_or_default()
            };
            let (mine, theirs) = (reaction(true), reaction(false));
            shown.question = match &line.about {
                Some(a) if a.kind == AboutKind::AskHistory && line.msg_kind != DELETED => {
                    Some(if answered.contains(&id) { Question::Answered } else { Question::Open })
                }
                _ => None,
            };
            shown.reply_to = line.about.as_ref().and_then(|a| quotes.get(&a.id).cloned());
            shown.my_reaction = mine;
            shown.their_reaction = theirs;
            shown
        })
        .collect();
    Shown { lines, pinned }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, outgoing: bool, text: &str, about: Option<(AboutKind, &str)>) -> StoredChatLine {
        let raw = json!({ "local_id": id, "message_id": id, "text": text, "outgoing": outgoing });
        let mut line = StoredChatLine::from_json(&raw).unwrap();
        line.about = about.and_then(|(kind, id)| About::new(kind, id));
        line
    }

    #[test]
    fn sealed_part_names_the_message_and_older_versions_still_find_the_text() {
        let about = About::new(AboutKind::Reply, "m1").unwrap();
        let inner = text_inner("yes", Some(&about));
        assert_eq!(inner["text"], "yes");
        assert_eq!(about_of(&inner), Some(about));
        assert_eq!(text_inner("yes", None), json!({ "text": "yes" }));
    }

    #[test]
    fn unknown_kind_or_bad_id_is_a_plain_message() {
        for about in [
            json!({ "kind": "sing", "id": "m1" }),
            json!({ "kind": "react", "id": "" }),
            json!({ "kind": "react", "id": "a\nb" }),
            json!({ "kind": "react", "id": "x".repeat(129) }),
            json!("react"),
        ] {
            assert_eq!(about_of(&json!({ "text": "t", "about": about })), None);
        }
    }

    #[test]
    fn reactions_replies_and_pins_are_shown_on_their_message() {
        let all = shown(vec![
            row("m1", false, "lunch?", None),
            row("r1", true, "👍", Some((AboutKind::React, "m1"))),
            row("r2", false, "🎉", Some((AboutKind::React, "m1"))),
            row("r3", true, "❤", Some((AboutKind::React, "m1"))),
            row("m2", true, "at noon", Some((AboutKind::Reply, "m1"))),
            row("p1", true, "📌", Some((AboutKind::Pin, "m1"))),
        ]);
        assert_eq!(all.lines.len(), 2);
        assert_eq!((all.lines[0].my_reaction.as_str(), all.lines[0].their_reaction.as_str()), ("❤", "🎉"));
        let quoted = Quote { id: "m1".into(), text: "lunch?".into(), outgoing: false };
        assert_eq!(all.lines[1].reply_to, Some(quoted.clone()));
        assert_eq!(all.pinned, Some(quoted));
    }

    #[test]
    fn reaction_and_pin_can_be_taken_back() {
        let all = shown(vec![
            row("m1", false, "lunch?", None),
            row("r1", true, "👍", Some((AboutKind::React, "m1"))),
            row("r2", true, "", Some((AboutKind::React, "m1"))),
            row("p1", true, "📌", Some((AboutKind::Pin, "m1"))),
            row("p2", false, "", Some((AboutKind::Unpin, "m1"))),
        ]);
        assert_eq!(all.lines[0].my_reaction, "");
        assert_eq!(all.pinned, None);
    }

    fn edit(id: &str, outgoing: bool, text: &str, of: &str, at: i64, delivery: &str) -> StoredChatLine {
        let mut line = row(id, outgoing, text, Some((AboutKind::Edit, of)));
        line.created_at_ms = Some(at);
        line.delivery = delivery.into();
        line
    }

    #[test]
    fn newest_version_is_shown_and_the_earlier_ones_stay() {
        let mut first = row("m1", true, "at noon", None);
        first.created_at_ms = Some(10);
        first.delivery = "read".into();
        // The second edit arrived first.
        let all = shown(vec![
            first,
            edit("e2", true, "at two", "m1", 30, "delivered"),
            edit("e1", true, "at one", "m1", 20, "read"),
            row("m2", false, "ok", Some((AboutKind::Reply, "m1"))),
        ]);
        assert_eq!(all.lines.len(), 2);
        let m = &all.lines[0];
        let version = |text: &str, at_ms| Version { text: text.into(), at_ms };
        assert_eq!((m.line.text.as_str(), m.edited_ms), ("at two", 30));
        assert_eq!(m.earlier, [version("at noon", 10), version("at one", 20)]);
        // The tick tells how far the text that is shown got.
        assert_eq!((m.line.delivery.as_str(), m.resend_id.as_str()), ("delivered", "e2"));
        assert_eq!(all.lines[1].reply_to.as_ref().unwrap().text, "at two");
    }

    #[test]
    fn an_edit_that_was_sent_again_is_one_version() {
        let all = shown(vec![
            row("m1", true, "a", None),
            edit("e1", true, "b", "m1", 20, "failed"),
            edit("e2", true, "b", "m1", 30, "sent"),
        ]);
        let m = &all.lines[0];
        assert_eq!((m.earlier.len(), m.line.delivery.as_str(), m.resend_id.as_str()), (1, "sent", "e2"));
    }

    #[test]
    fn nobody_edits_the_other_persons_message_or_a_voice_note() {
        let mut voice = row("v1", false, "Voice", None);
        voice.msg_kind = "voice".into();
        let all = shown(vec![
            row("m1", true, "mine", None),
            voice,
            edit("e1", false, "not mine", "m1", 20, "pending"),
            edit("e2", false, "x", "v1", 20, "pending"),
            edit("e3", true, " ", "m1", 30, "sent"),
        ]);
        let texts: Vec<&str> = all.lines.iter().map(|l| l.line.text.as_str()).collect();
        assert_eq!(texts, ["mine", "Voice"]);
        assert!(all.lines.iter().all(|l| l.earlier.is_empty()));
    }

    fn signed(mut line: StoredChatLine) -> StoredChatLine {
        let at_ms = line.created_at_ms.unwrap_or(0);
        line.proof = Some(crate::message_proof::Proof { at_ms, signature_hex: "00".into(), content_sha256: None });
        line
    }

    #[test]
    fn unsigned_message_is_marked_once_their_app_signs() {
        let all = shown(vec![
            row("m1", false, "from an old version", None),
            signed(row("m2", false, "signed", None)),
            row("m3", false, "unsigned", None),
            row("m4", true, "ours", None),
            signed(edit("e1", false, "signed now", "m3", 20, "pending")),
            row("m5", false, "first", None),
        ]);
        let marks = |all: &Shown| all.lines.iter().map(|l| l.unsigned).collect::<Vec<_>>();
        assert_eq!(marks(&all), [false, false, false, false, true]);
        let all = shown(vec![
            signed(row("m1", false, "signed", None)),
            edit("e1", false, "unsigned", "m1", 20, "pending"),
            erase(&row("m2", false, "gone", None), DELETED),
        ]);
        assert_eq!(marks(&all), [true, false]);
    }

    #[test]
    fn edits_go_by_the_time_that_is_signed() {
        // Sent again much later than it was written.
        let mut late = signed(edit("e1", false, "at one", "m1", 20, "pending"));
        late.created_at_ms = Some(500);
        let all = shown(vec![
            row("m1", false, "at noon", None),
            signed(edit("e2", false, "at two", "m1", 30, "pending")),
            late,
        ]);
        assert_eq!((all.lines[0].line.text.as_str(), all.lines[0].edited_ms), ("at two", 30));
    }

    #[test]
    fn overlong_reaction_from_a_peer_is_not_shown() {
        let all = shown(vec![
            row("m1", true, "hi", None),
            row("r1", false, &"👍".repeat(9), Some((AboutKind::React, "m1"))),
        ]);
        assert_eq!(all.lines[0].their_reaction, "");
    }
}
