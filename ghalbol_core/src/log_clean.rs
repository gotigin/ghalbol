//! What a person may hand on from the app's log: when, where and what the app did, never who or what.
//!
//! The log lines are written without texts, names and keys. This is the second lock on that door: it
//! also takes out whatever an error message of the system or of a library could carry along. In doubt
//! it takes out too much.

use std::collections::HashMap;

/// Marks what belongs together: the same message or person has the same number in one report, and
/// another one in the next.
#[derive(Default)]
pub struct Cleaner {
    numbers: HashMap<String, usize>,
}

impl Cleaner {
    pub fn line(&mut self, line: &str) -> String {
        let text = without_quotes(line);
        let text = cut_at_path(&text);
        let mut out = String::with_capacity(text.len());
        for (i, word) in text.split(' ').enumerate() {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(&self.word(word));
        }
        out
    }

    fn word(&mut self, word: &str) -> String {
        if let Some(clean) = without_address(word) {
            return clean;
        }
        if word.contains('@') {
            return "<mail>".into();
        }
        let word = crate::p2p::native_log::hide_addresses(word);
        let mut out = String::with_capacity(word.len());
        let mut rest = word.as_str();
        let in_token = |c: char| c.is_alphanumeric() || !c.is_ascii() || matches!(c, '-' | '_' | '.');
        while let Some(start) = rest.find(in_token) {
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            let end = rest.find(|c| !in_token(c)).unwrap_or(rest.len());
            // How long a text was is nobody's business either.
            if out.ends_with("len=") {
                out.push('#');
            } else {
                self.token(&rest[..end], &mut out);
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    }

    fn token(&mut self, token: &str, out: &mut String) {
        if token.chars().any(|c| !c.is_ascii() && !is_sign(c)) {
            out.push_str("<text>");
        } else if is_device_name(token) {
            out.push_str("<device>");
        } else if is_id(token) {
            // A shortened key and its longer form begin alike.
            let start: String = token.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
            let next = self.numbers.len() + 1;
            let number = *self.numbers.entry(start.to_ascii_lowercase()).or_insert(next);
            out.push_str(&format!("#{number}"));
        } else {
            out.push_str(token);
        }
    }
}

/// Signs that our own lines use. The log is English: any other letter came from somewhere else.
fn is_sign(c: char) -> bool {
    matches!(c, '…' | '→' | '←' | '—' | '–' | '·' | '×' | '≤' | '≥')
}

/// Error messages quote what they could not read.
fn without_quotes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut open: Option<char> = None;
    let mut escaped = false;
    for c in line.chars() {
        match open {
            Some(quote) => {
                if c == quote && !escaped {
                    out.push('…');
                    out.push(c);
                    open = None;
                }
                escaped = c == '\\' && !escaped;
            }
            None => {
                out.push(c);
                if matches!(c, '"' | '`') {
                    open = Some(c);
                    escaped = false;
                }
            }
        }
    }
    if open.is_some() {
        out.push('…');
    }
    out
}

/// A path names the user of a computer and their files, and can have spaces: nothing after it stays.
fn cut_at_path(line: &str) -> String {
    let bytes = line.as_bytes();
    for (i, c) in line.char_indices() {
        let before = line[..i].chars().next_back();
        let next = line[i + c.len_utf8()..].chars().next();
        let starts = before.is_none_or(|b| !b.is_ascii_alphanumeric() && !matches!(b, '/' | '\\' | '.' | '>' | '%'));
        let is_path = match c {
            // Not the two in `https://`.
            '/' if before == Some(':') && next == Some('/') => false,
            '/' | '~' => starts && next.is_some_and(|n| n.is_alphanumeric() || matches!(n, '.' | '/' | '_')),
            '\\' => next.is_some_and(|n| n == '\\' || n.is_alphanumeric()),
            _ => {
                starts
                    && c.is_ascii_alphabetic()
                    && next == Some(':')
                    && bytes.get(i + 2).is_some_and(|b| matches!(b, b'\\' | b'/'))
                    || starts && ["file:", "content:"].iter().any(|s| line[i..].starts_with(s))
            }
        };
        if is_path {
            return format!("{}<path>", &line[..i]);
        }
    }
    line.to_string()
}

/// A web address or an invitation. Of our own servers only the server stays.
fn without_address(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let at = lower.find("://").map(|i| {
        let scheme = lower[..i].rfind(|c: char| !c.is_ascii_alphanumeric()).map_or(0, |j| j + 1);
        (scheme, i + 3)
    });
    let (start, host_at) = match at {
        Some(found) => found,
        None => {
            let i = lower.find("ghalbol.com/")?;
            (i, i)
        }
    };
    let host: &str = lower[host_at..].split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))).next()?;
    let ours = host == "ghalbol.com" || host.ends_with(".ghalbol.com") || host == "127.0.0.1" || host == "localhost";
    // An invitation can begin like a host: `ghalbol://connect/…`.
    Some(if ours {
        format!("{}{}", clean_start(&word[..start]), &word[start..host_at + host.len()])
    } else {
        format!("{}<link>", clean_start(&word[..start]))
    })
}

/// `url=` and the like may stay in front of an address, anything else not.
fn clean_start(start: &str) -> &str {
    if start.len() <= 12 && start.chars().all(|c| c.is_ascii_lowercase() || matches!(c, '=' | '(' | '_' | '[')) {
        start
    } else {
        ""
    }
}

fn is_device_name(token: &str) -> bool {
    let lower = token.trim_end_matches('.').to_ascii_lowercase();
    [".local", ".lan", ".home", ".internal", ".localdomain", ".fritz.box", ".onion"].iter().any(|end| lower.ends_with(end))
}

fn is_id(token: &str) -> bool {
    let bare = token.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let digits = bare.bytes().filter(u8::is_ascii_digit).count();
    let hex = bare.bytes().filter(u8::is_ascii_hexdigit).count();
    let upper = bare.bytes().any(|b| b.is_ascii_uppercase());
    let lower = bare.bytes().any(|b| b.is_ascii_lowercase());
    // The start of a key, cut off by a sign.
    let cut = token.contains('…') && token.split('…').any(|part| part.len() >= 6 && part.bytes().all(|b| b.is_ascii_hexdigit()));
    cut || digits >= 9
        || (bare.len() >= 20 && digits >= 2)
        // Any eight hex digits, with or without letters.
        || (bare.len() >= 8 && hex == bare.len())
        || (bare.len() >= 12 && digits > 0 && upper && lower && !bare.contains(['.', '_', '-']))
        || (bare.len() >= 32 && !bare.contains(['.', '_', '-']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(line: &str) -> String {
        Cleaner::default().line(line)
    }

    #[test]
    fn nothing_that_names_anybody_stays() {
        let key = "02f229f167ac2337144dbeba4392a6300c8fe97fb061efdb4f81ec9f29dec769";
        for (line, wanted) in [
            (format!("dial ed25519:{key} failed"), "dial ed25519:#1 failed".to_string()),
            ("upload ok message_id=550e8400-e29b-41d4-a716-446655440000".into(), "upload ok message_id=#1".into()),
            ("to 203.0.113.7:4433 and [2001:db8::7]:4433".into(), "to <address> and [<address>]:4433".into()),
            ("not read: /home/mearaj/My letter to Anna.pdf: gone".into(), "not read: <path>".into()),
            ("not read: C:\\Users\\Anna B\\x.txt".into(), "not read: <path>".into()),
            ("path=~/x y".into(), "path=<path>".into()),
            ("open content://media/7 z".into(), "open <path>".into()),
            ("join ghalbol://connect/02ff?name=Anna now".into(), "join <link> now".into()),
            ("join https://ghalbol.com/connect/02ff?name=Anna now".into(), "join https://ghalbol.com now".into()),
            ("join ghalbol.com/connect/02ff?name=Anna".into(), "join ghalbol.com".into()),
            ("ws connecting url=wss://delivery.ghalbol.com:55003/v1/ws".into(), "ws connecting url=wss://delivery.ghalbol.com".into()),
            ("get https://example.org/a?b=c".into(), "get <link>".into()),
            ("get https://ghalbol.com.example.org/a".into(), "get <link>".into()),
            ("mail from anna@example.org".into(), "mail from <mail>".into()),
            ("invalid type: string \"meet me \\\"there\\\" at 5\", expected u8".into(), "invalid type: string \"…\", expected u8".into()),
            ("unknown field `secret words`".into(), "unknown field `…`".into()),
            ("cut \"in the mid".into(), "cut \"…".into()),
            ("from मेराज भगद done".into(), "from <text> <text> done".into()),
            ("host annas-phone.local.:55".into(), "host <device>:55".into()),
            ("call +919967717702".into(), "call +#1".into()),
            ("poll for 03663634: 404".into(), "poll for #1: 404".into()),
            ("poll for deadbeef: 404".into(), "poll for #1: 404".into()),
            ("dial 2001:db8:1:2:3:4:5:6:4433".into(), "dial <address>".into()),
            ("append text_len=25 ok".into(), "append text_len=# ok".into()),
        ] {
            assert_eq!(clean(&line), wanted, "{line}");
        }
    }

    #[test]
    fn what_explains_a_fault_stays() {
        for line in [
            "[warn] delivery: connecting again: ws connect: Connection refused (os error 111)",
            "[info] call_direct: path Direct call_id=7 rtt_ms=41 sent=1200 lost=3/5 ipv6=true",
            "[info] network: OS default route changed cell→wifi",
            "[info] DM/notify: 1920x1080 h264 at 12:30:45 v1.4.0",
            "[info] coord: heartbeat failed on 127.0.0.1:18865 — recovering",
        ] {
            assert_eq!(clean(line), line);
        }
    }

    #[test]
    fn one_message_keeps_its_number_through_a_report() {
        let mut c = Cleaner::default();
        assert_eq!(c.line("enqueue msg_id=0a1b2c3d4e5f6071 recipient_pk=02f229f1…dec76936"), "enqueue msg_id=#1 recipient_pk=#2");
        assert_eq!(c.line("upload failed message_id=0a1b2c3d4e5f6071"), "upload failed message_id=#1");
        assert_eq!(c.line("dial 02f229f1…"), "dial #2");
    }
}
