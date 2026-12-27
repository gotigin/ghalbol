//! Search in the messages of every chat. It runs on this device over the decrypted chats; no
//! index of the words is written anywhere.

use crate::contacts_v1;
use crate::dm_transcript_store::{merged_lines, read_chats};

/// Shortest text to look for: a single letter is in nearly every message.
const SHORTEST: usize = 2;
/// Letters shown before the first word that was found, and altogether.
const LEAD: usize = 24;
const SNIPPET: usize = 160;

/// A message that holds every word looked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundMessage {
    pub public_key_hex: String,
    pub message_id: String,
    /// The part of the message around the first word.
    pub text: String,
    pub outgoing: bool,
    pub at_ms: i64,
}

/// Lowercase words of a search; empty when there is too little to look for.
fn words_of(query: &str) -> Vec<String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.iter().map(|w| w.chars().count()).sum::<usize>() < SHORTEST { Vec::new() } else { words }
}

/// The newest messages that hold all words of `query`, at most `limit`. Blocked people's are left
/// out, like their chats. Reads and decrypts all chats: not for the window's thread.
pub fn search_messages(app_namespace: &str, query: &str, limit: usize) -> Result<Vec<FoundMessage>, String> {
    let words = words_of(query);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let contacts = contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?;
    let chats = read_chats(app_namespace).map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for contact in contacts.iter().filter(|c| c.has_public_key() && !c.is_blocked) {
        let rows = merged_lines(&chats, app_namespace, std::slice::from_ref(&contact.public_key_hex), None);
        let lines = crate::chat_about::shown(rows).lines;
        for shown in lines.iter().rev() {
            let line = &shown.line;
            let Some(message_id) = line.message_id.as_ref().filter(|_| has_own_words(&line.msg_kind)) else {
                continue;
            };
            // A photo's caption, or else the name of its file.
            let texts = [line.caption.as_deref().unwrap_or_default(), line.text.as_str()];
            if let Some((text, at)) = texts.into_iter().find_map(|t| Some((t, place_of(t, &words)?))) {
                found.push(FoundMessage {
                    public_key_hex: contact.public_key_hex.clone(),
                    message_id: message_id.clone(),
                    text: snippet(text, at),
                    outgoing: line.outgoing,
                    at_ms: line.created_at_ms.unwrap_or(0),
                });
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.at_ms));
    found.truncate(limit);
    Ok(found)
}

/// Text that a person wrote, or a file with its caption.
fn has_own_words(kind: &str) -> bool {
    matches!(kind, "" | "text" | "attachment_offer")
}

/// Letter of `text` where the first word begins, if all of them are in it.
fn place_of(text: &str, words: &[String]) -> Option<usize> {
    let mut lower = String::with_capacity(text.len());
    // For each byte of `lower`, the letter of `text` it came from: some letters change their length.
    let mut letters = Vec::with_capacity(text.len());
    for (i, c) in text.chars().enumerate() {
        for small in c.to_lowercase() {
            lower.push(small);
            letters.resize(lower.len(), i);
        }
    }
    let mut first = usize::MAX;
    for word in words {
        first = first.min(letters[lower.find(word.as_str())?]);
    }
    Some(first)
}

fn snippet(text: &str, at: usize) -> String {
    let letters: Vec<char> = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let mut from = 0;
    if at > LEAD {
        // From the beginning of a word, if one begins there.
        from = (at - LEAD..at).find(|&i| letters[i - 1] == ' ').unwrap_or(at - LEAD);
    }
    let to = (from + SNIPPET).min(letters.len());
    let part: String = letters[from..to].iter().collect();
    format!(
        "{}{}{}",
        if from > 0 { "…" } else { "" },
        part.trim(),
        if to < letters.len() { "…" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(text: &str, query: &str) -> Option<usize> {
        place_of(text, &words_of(query))
    }

    #[test]
    fn all_words_have_to_be_there_in_any_order() {
        assert_eq!(place("Meet me at the Lake", "lake meet"), Some(0));
        assert_eq!(place("Meet me at the Lake", "LAKE"), Some(15));
        assert_eq!(place("Meet me at the Lake", "lake boat"), None);
        assert_eq!(place("कल झील पर मिलते हैं", "झील"), Some(3));
        // İ is one letter that becomes two.
        assert_eq!(place("İİ Straße", "straße"), Some(3));
    }

    #[test]
    fn a_single_letter_is_not_looked_for() {
        assert!(words_of(" a ").is_empty());
        assert!(words_of("").is_empty());
        assert_eq!(words_of("湖 船").len(), 2);
    }

    #[test]
    fn the_part_shown_holds_the_word() {
        assert_eq!(snippet("short one", 6), "short one");
        let long = format!("{} needle {}", "word ".repeat(40).trim(), "after ".repeat(60).trim());
        let shown = snippet(&long, long.find("needle").unwrap());
        assert!(shown.starts_with("…word ") && shown.contains("needle") && shown.ends_with('…'), "{shown}");
        assert!(shown.chars().count() <= SNIPPET + 2);
        assert_eq!(snippet("one\ntwo", 0), "one two");
    }
}
