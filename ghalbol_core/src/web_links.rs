//! Web addresses inside messages: where they are, and opening one in the person's browser.
//!
//! The words come from other people. Only `http` and `https` pages with nothing hidden in them are
//! links, and the screen shows [`WebLink::url`], the address the browser gets, before it opens.

use std::ops::Range;

use reqwest::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLink {
    /// Bytes of the text that show the address.
    pub at: Range<usize>,
    /// The complete address, letters of other scripts in the name of the site spelled out (`xn--`).
    pub url: String,
}

const MOST_LINKS: usize = 100;
const LONGEST: usize = 4096;

/// Endings that make a link of a name written without `https://` or `www.`. A short list: file names
/// and a missing space after a full stop look the same.
const ENDINGS: &[&str] = &["com", "org", "net", "edu", "gov", "info", "io", "app", "dev"];
/// The first part of endings such as `co.in` and `gov.uk`.
const SECOND_LEVEL: &[&str] = &["co", "com", "org", "net", "ac", "edu", "gov", "nic", "res"];

pub fn find(text: &str) -> Vec<WebLink> {
    let mut out = Vec::new();
    let mut from = 0;
    while from < text.len() && out.len() < MOST_LINKS {
        let word_start = match text[from..].find(|c| !ends_address(c)) {
            Some(i) => from + i,
            None => break,
        };
        let end = text[word_start..].find(ends_address).map_or(text.len(), |i| word_start + i);
        out.extend(link_in(text, word_start..end));
        from = end;
    }
    out
}

/// Open an address that [`find`] returned.
pub fn open(url: &str) -> Result<(), String> {
    let url = checked(url).ok_or("This link can't be opened.")?;
    crate::links::open(&url)
}

/// Characters no address contains: spaces, quotation marks, the punctuation of Chinese and Japanese,
/// and invisible marks, which could make an address look like another one.
fn ends_address(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '«' | '»' | '“' | '”' | '„' | '‘' | '’')
        || matches!(c, '\u{3001}' | '\u{3002}' | '\u{3008}'..='\u{3011}')
        || matches!(c, '\u{FF01}' | '\u{FF08}' | '\u{FF09}' | '\u{FF0C}' | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}')
        || matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}')
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}')
}

fn link_in(text: &str, word: Range<usize>) -> Option<WebLink> {
    let lower = text[word.clone()].to_ascii_lowercase();
    let starts_word = |i: usize| !lower[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
    let written = ["https://", "http://", "www."]
        .iter()
        .filter_map(|p| lower.match_indices(p).map(|(i, _)| i).find(|&i| starts_word(i)))
        .min();
    let start = match written {
        Some(i) => i,
        None => lower.find(|c: char| c.is_alphanumeric())?,
    };
    let start = word.start + start;
    let end = start + without_closing(&text[start..word.end]).len();
    let shown = &text[start..end];
    let address = if shown.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("http")) && shown.contains("://") {
        shown.to_string()
    } else if (written.is_some() && shown.len() > "www.".len()) || is_known_site(shown) {
        format!("https://{shown}")
    } else {
        return None;
    };
    Some(WebLink { at: start..end, url: checked(&address)? })
}

/// Without the full stop, comma or bracket of the sentence around it.
fn without_closing(mut s: &str) -> &str {
    while let Some(last) = s.chars().next_back() {
        let opening = match last {
            ')' => Some('('),
            ']' => Some('['),
            _ => None,
        };
        let belongs = match opening {
            Some(open) => s.matches(open).count() >= s.matches(last).count(),
            None => !matches!(
                last,
                '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' | '…' | '।' | '॥' | '،' | '؛' | '؟' | '۔'
            ),
        };
        if belongs {
            break;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
    s
}

fn is_known_site(shown: &str) -> bool {
    let host = shown.split(['/', '?', '#', ':']).next().unwrap_or_default().to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let named = |l: &&str| {
        !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !l.starts_with('-') && !l.ends_with('-')
    };
    if !labels.iter().all(|l| named(&l)) {
        return false;
    }
    match labels.as_slice() {
        [.., _, last] if ENDINGS.contains(last) => true,
        [.., _, second, last] => {
            SECOND_LEVEL.contains(second) && last.len() == 2 && last.bytes().all(|b| b.is_ascii_alphabetic())
        }
        _ => false,
    }
}

fn checked(address: &str) -> Option<String> {
    if address.len() > LONGEST {
        return None;
    }
    let url = Url::parse(address).ok()?;
    let host = url.host_str()?;
    // `https://bank.com@other.com` goes to other.com.
    let plain = url.username().is_empty() && url.password().is_none();
    (matches!(url.scheme(), "http" | "https") && !host.is_empty() && plain && url.as_str().is_ascii())
        .then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(String, String)> {
        find(text).into_iter().map(|l| (text[l.at].to_string(), l.url)).collect()
    }

    fn one(text: &str, shown: &str, url: &str) {
        assert_eq!(found(text), [(shown.to_string(), url.to_string())], "{text}");
    }

    #[test]
    fn addresses_are_found_in_sentences() {
        one("https://ghalbol.com", "https://ghalbol.com", "https://ghalbol.com/");
        one("See https://a.org/x?y=1&z=2#w, please.", "https://a.org/x?y=1&z=2#w", "https://a.org/x?y=1&z=2#w");
        one("(HTTP://A.org/b)", "HTTP://A.org/b", "http://a.org/b");
        one("https://en.wikipedia.org/wiki/Rust_(film)", "https://en.wikipedia.org/wiki/Rust_(film)", "https://en.wikipedia.org/wiki/Rust_(film)");
        one("यहाँ देखें: www.example.in।", "www.example.in", "https://www.example.in/");
        one("看https://a.com/b。好", "https://a.com/b", "https://a.com/b");
        one("ghalbol.com/invite?k=1", "ghalbol.com/invite?k=1", "https://ghalbol.com/invite?k=1");
        one("open bank.co.in now", "bank.co.in", "https://bank.co.in/");
        assert_eq!(found("a.com b.org\nhttps://c.net").len(), 3);
    }

    #[test]
    fn ordinary_words_are_not_links() {
        for text in [
            "", "...", "Hello.How are you", "file.rs and notes.txt", "me@example.com", "3.14", "and/or",
            "http://", "https://", "www.", "javascript:alert(1)", "file:///etc/passwd", "ghalbol://x", "a..com",
            "ftp://a.com", "smb://a.com/x",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn an_address_cannot_pretend_to_be_another() {
        // The name before @ is not the site.
        assert_eq!(found("https://bank.com@evil.org/"), []);
        assert_eq!(found("https://bank.com:pw@evil.org/"), []);
        // Cyrillic letters are spelled out.
        one("https://bаnk.com", "https://bаnk.com", "https://xn--bnk-6cd.com/");
        // A mark that turns the direction of the text ends the address.
        one("https://a.com/\u{202E}moc.knab", "https://a.com/", "https://a.com/");
    }

    #[test]
    fn only_web_pages_are_opened() {
        for address in ["file:///etc/passwd", "ghalbol://x", "--help", "", "calc.exe", "https://a@b.com"] {
            assert!(open(address).is_err(), "{address}");
        }
    }

    #[test]
    fn a_long_text_with_many_addresses_is_cut_short() {
        assert_eq!(find(&"https://a.com ".repeat(500)).len(), MOST_LINKS);
        assert_eq!(find(&format!("https://a.com/{}", "x".repeat(LONGEST))), []);
    }
}
