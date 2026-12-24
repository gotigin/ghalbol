//! Messages about another message: replies, reactions, pins and deletion.
//!
//! Each one is a normal text message whose sealed part also names the message it is about, so it
//! is encrypted, resent until it arrives and acknowledged like any text. Versions that do not
//! know the extra field show a reply or a reaction as plain text and ignore the rest.
//! `docs/GHALBOL_DM_MSG_V1.md` § Messages about a message.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::dm_transcript_store::StoredChatLine;

/// Row whose content its sender removed; the chat shows that there was a message.
pub(crate) const DELETED: &str = "deleted";
/// Row removed only on this device; kept without content so that a resend does not bring it back.
pub(crate) const HIDDEN: &str = "hidden";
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
    /// Removes a message of the same sender for both people.
    Delete,
    Pin,
    Unpin,
}

const KINDS: [(AboutKind, &str); 5] = [
    (AboutKind::Reply, "reply"),
    (AboutKind::React, "react"),
    (AboutKind::Delete, "delete"),
    (AboutKind::Pin, "pin"),
    (AboutKind::Unpin, "unpin"),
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

    pub(crate) fn to_json(&self) -> Value {
        let name = KINDS.iter().find(|(k, _)| *k == self.kind).map_or("", |(_, n)| *n);
        json!({ "kind": name, "id": self.id })
    }
}

/// True for a row that is itself a message to show, not a change to another one.
pub(crate) fn is_message(about: Option<&About>) -> bool {
    about.is_none_or(|a| a.kind == AboutKind::Reply)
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
    out.duration_ms = None;
    out.audio_path = None;
    out.file_name = None;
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

/// A message as the chat shows it, with everything that was said about it.
#[derive(Clone, Debug)]
pub(crate) struct ShownLine {
    pub line: StoredChatLine,
    pub reply_to: Option<Quote>,
    pub my_reaction: String,
    pub their_reaction: String,
}

pub(crate) struct Shown {
    pub lines: Vec<ShownLine>,
    /// Message pinned last and not unpinned since.
    pub pinned: Option<Quote>,
}

fn quote(line: &StoredChatLine) -> Quote {
    let text = if line.msg_kind == DELETED { DELETED_TEXT } else { line.text.trim() };
    let mut short: String = text.chars().take(QUOTE_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    let id = line.message_id.clone().unwrap_or_default();
    Quote { id, text: short.replace('\n', " "), outgoing: line.outgoing }
}

/// Merge the rows of one chat, oldest first, into what is shown.
pub(crate) fn shown(rows: Vec<StoredChatLine>) -> Shown {
    let mut reactions: HashMap<(String, bool), String> = HashMap::new();
    let mut pinned_id: Option<String> = None;
    let mut messages = Vec::new();
    for row in rows {
        match row.about.as_ref() {
            Some(a) if a.kind == AboutKind::React => {
                if row.text.len() <= MAX_REACTION_BYTES {
                    reactions.insert((a.id.clone(), row.outgoing), row.text.trim().to_string());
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
    let quotes: HashMap<String, Quote> = {
        let wanted: HashSet<&str> = messages
            .iter()
            .filter_map(|m| m.about.as_ref().map(|a| a.id.as_str()))
            .chain(pinned_id.as_deref())
            .collect();
        messages
            .iter()
            .filter_map(|m| m.message_id.as_ref().map(|id| (id, m)))
            .filter(|(id, _)| wanted.contains(id.as_str()))
            .map(|(id, m)| (id.clone(), quote(m)))
            .collect()
    };
    let pinned = pinned_id.and_then(|id| {
        let gone = messages
            .iter()
            .any(|m| m.message_id.as_deref() == Some(id.as_str()) && m.msg_kind == DELETED);
        quotes.get(&id).filter(|_| !gone).cloned()
    });
    let lines = messages
        .into_iter()
        .map(|line| {
            let id = line.message_id.clone().unwrap_or_default();
            let mut reaction = |outgoing| {
                reactions
                    .remove(&(id.clone(), outgoing))
                    .filter(|_| line.msg_kind != DELETED)
                    .unwrap_or_default()
            };
            ShownLine {
                my_reaction: reaction(true),
                their_reaction: reaction(false),
                reply_to: line.about.as_ref().and_then(|a| quotes.get(&a.id).cloned()),
                line,
            }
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

    #[test]
    fn overlong_reaction_from_a_peer_is_not_shown() {
        let all = shown(vec![
            row("m1", true, "hi", None),
            row("r1", false, &"👍".repeat(9), Some((AboutKind::React, "m1"))),
        ]);
        assert_eq!(all.lines[0].their_reaction, "");
    }
}
