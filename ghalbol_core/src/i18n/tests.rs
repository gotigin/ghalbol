//! Every catalogue language ships every key: these tests fail on a missing
//! or extra key, a broken `{placeholder}`, a pack left in English, or an
//! engine error that has neither a key of its own nor a kind.

use super::*;
use std::collections::BTreeSet;

fn holes(text: &str) -> BTreeSet<String> {
    parts_of(text)
        .into_iter()
        .filter_map(|p| match p {
            Part::Hole(h) => Some(h),
            Part::Text(_) => None,
        })
        .collect()
}

fn english() -> &'static Table {
    table("en").expect("translations/en.tsv")
}

#[test]
fn every_catalogue_language_reads_a_pack() {
    let codes: BTreeSet<&str> = pack_codes().collect();
    for lang in LANGUAGES {
        let code = table_language(lang.code);
        assert!(codes.contains(code), "{} ({}) has no pack: add translations/{code}.tsv", lang.code, lang.name_en);
    }
    for code in &codes {
        assert!(language_by_code(code).is_some(), "translations/{code}.tsv is not a catalogue language");
    }
}

#[test]
fn every_pack_has_exactly_the_english_keys_and_placeholders() {
    let en = english();
    let mut problems = Vec::new();
    for code in pack_codes().filter(|c| *c != "en") {
        let tab = table(code).unwrap();
        for (key, text) in en {
            match tab.get(key) {
                None => problems.push(format!("{code}: missing {key}")),
                Some(v) if v.trim().is_empty() => problems.push(format!("{code}: empty {key}")),
                Some(v) if holes(v) != holes(text) => {
                    problems.push(format!("{code}: {key} placeholders {:?} != {:?}", holes(v), holes(text)))
                }
                Some(v) if v.matches('\n').count() != text.matches('\n').count() => {
                    problems.push(format!("{code}: {key} has a different number of line breaks"))
                }
                _ => {}
            }
        }
        for key in tab.keys() {
            if !en.contains_key(key) {
                problems.push(format!("{code}: extra key {key}"));
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems[..problems.len().min(60)].join("\n"));
}

/// Words that stay as written in every language.
const KEEP: &[&str] = &[
    "GhalBol", "ghalbol://", "https://ghalbol.com/connect/", "https://ghalbol.com", "ghalbol.com",
    "ghalbol-keystore.json", "secp256k1", "ed25519", "ecdsa-p256", "Android Keystore", "Android",
    "QR", "URI", "URL", "JSON", "PNG", "JPEG", "TTL", "MB", "KB", "Tor", "DNS", "Wi‑Fi", "1:1",
];

fn has_words_to_translate(text: &str) -> bool {
    let mut rest = text.to_string();
    for keep in KEEP {
        rest = rest.replace(keep, " ");
    }
    let rest: String = parts_of(&rest)
        .into_iter()
        .filter_map(|p| match p {
            Part::Text(t) => Some(t),
            Part::Hole(_) => None,
        })
        .collect();
    rest.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2
}

fn latin_script(code: &str) -> bool {
    let probe = table(code).and_then(|t| t.get("settings")).copied().unwrap_or("");
    probe.chars().filter(|c| c.is_alphabetic()).all(|c| (c as u32) < 0x0250 || ('\u{1E00}'..='\u{1EFF}').contains(&c))
}

#[test]
fn no_pack_is_left_in_english() {
    let en = english();
    let mut problems = Vec::new();
    for code in pack_codes().filter(|c| *c != "en") {
        let tab = table(code).unwrap();
        let same: Vec<&str> = en
            .iter()
            .filter(|(k, v)| has_words_to_translate(v) && tab.get(*k) == Some(*v))
            .map(|(k, _)| *k)
            .collect();
        let total = en.values().filter(|v| has_words_to_translate(v)).count();
        // A Latin-script language may share a word with English ("Contacts",
        // "Chats", "Video"); a whole sentence left in English is a gap.
        let sentences: Vec<&&str> = same.iter().filter(|k| en[**k].split_whitespace().count() > 3).collect();
        if !latin_script(code) {
            if !same.is_empty() {
                problems.push(format!("{code}: still English: {:?}", &same[..same.len().min(12)]));
            }
        } else if !sentences.is_empty() || same.len() * 100 > total * 12 {
            problems.push(format!("{code}: {} of {total} still English: {:?}", same.len(), &same[..same.len().min(12)]));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn lookup_fills_placeholders_and_falls_back_to_english() {
    assert_eq!(t("en", "settings"), "Settings");
    assert_eq!(t("zz", "settings"), "Settings");
    assert_eq!(t("en", "no_such_key"), "no_such_key");
    assert_eq!(tf("en", "msg_joined", &[("key", "ab12…")]), "Joined ab12…");
    assert_eq!(fill("{a} and {b}", &[("a", "x")]), "x and {b}");
    assert_eq!(table_language("yue"), "zh-Hant");
    assert_eq!(table_language("es-MX"), "es");
    assert_eq!(table_language("gom"), "kok");
    assert_eq!(table_language("nope"), "en");
}

#[test]
fn messages_match_their_keys_and_carry_values() {
    let (key, values) = message_key("Saved to Downloads as notes.pdf").unwrap();
    assert_eq!(key, "msg_saved_to_downloads_as");
    assert_eq!(values, vec![("name".to_string(), "notes.pdf".to_string())]);
    assert_eq!(message_key("Voice call · Alice · End-to-end encrypted").unwrap().0, "msg_banner_voice");
    assert_eq!(message_key("Voice call · 1:05").unwrap().0, "msg_call_duration");
    assert_eq!(message_key("Missed video call").unwrap().0, "msg_call_missed_video");
    assert_eq!(message_key("Video call · no answer").unwrap().0, "msg_call_no_answer");
    assert_eq!(message_key("Voice call · declined").unwrap().0, "msg_call_declined");
    assert!(message_key("hello there").is_none());
}

#[test]
fn english_messages_are_shown_as_they_came() {
    for msg in ["Contact added", "hello"] {
        assert_eq!(shown("en", msg), msg);
        assert_eq!(shown_error("en", msg), msg);
    }
}

#[test]
fn other_languages_read_messages_and_errors() {
    let hi = |k: &str| t("hi", k);
    assert_eq!(shown("hi", "Contact added"), hi("msg_contact_added"));
    assert_eq!(
        shown("hi", "Joined ab12…"),
        tf("hi", "msg_joined", &[("key", "ab12…")])
    );
    // A value that is itself a message is translated too.
    assert_eq!(
        shown("hi", "Voice call · 1:05"),
        tf("hi", "msg_call_duration", &[("kind", &hi("msg_call_voice")), ("time", "1:05")])
    );
    // A technical error reads as its kind only, also inside another message.
    assert_eq!(shown_error("hi", "mediacodec decoder dequeue in: -1"), hi("err_video"));
    assert_eq!(shown_error("en", "ws read: boom"), t("en", "err_network"));
    for lang in ["en", "hi"] {
        let network = t(lang, "err_network");
        assert_eq!(shown_error(lang, &t("en", "err_network")), network);
        // Read twice, it stays the same.
        assert_eq!(shown_error(lang, &network), network);
    }
    for kind in ["err_security", "err_storage", "err_other", "err_file"] {
        assert_eq!(shown_error("en", &t("en", kind)), t("en", kind));
    }
    // A status line with no key, and text already translated, stay as they are.
    assert_eq!(shown("hi", "Alice"), "Alice");
    assert_eq!(shown_error("hi", &hi("msg_select_chat_first")), hi("msg_select_chat_first"));
    assert_eq!(shown_error("es", &tf("es", "msg_message_too_long", &[("kb", "64")])), tf("es", "msg_message_too_long", &[("kb", "64")]));
    // Previews only read engine-written lines.
    assert_eq!(shown_preview("hi", "Missed voice call"), hi("msg_call_missed_voice"));
    assert_eq!(shown_preview("hi", "Missed Video call"), hi("msg_call_missed_video"), "from an older version");
    assert_eq!(shown_preview("en", "Missed Video call"), "Missed video call");
    assert_eq!(shown_preview("hi", "Contact added"), "Contact added");
}

/// Every error literal the engine can return (`Err("…")`, `Err(format!("…"))`,
/// `map_err(… format!("…"))`) has a `msg_*` key or a kind other than "not an
/// error", so no engine error reaches the screen untranslated.
#[test]
fn every_engine_error_has_a_key_or_a_kind() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                files.push(path);
            }
        }
    }
    let mut problems = Vec::new();
    let mut seen = 0usize;
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        for lead in ["Err(\"", "Err(format!(\""] {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(lead) {
                rest = &rest[at + lead.len()..];
                let Some(end) = rest.find('"') else { break };
                let literal = &rest[..end];
                // `{e}`-only and test literals carry no words of their own.
                let words: String = parts_of(literal)
                    .into_iter()
                    .filter_map(|p| match p {
                        Part::Text(t) => Some(t),
                        Part::Hole(_) => None,
                    })
                    .collect();
                if words.chars().filter(|c| c.is_alphabetic()).count() < 3 {
                    continue;
                }
                seen += 1;
                if message_key(literal).is_none() && error_kind(literal) == ErrorKind::NotAnError {
                    problems.push(format!("{}: {literal}", path.display()));
                }
            }
        }
    }
    assert!(seen > 150, "only {seen} error literals found");
    assert!(problems.is_empty(), "errors with no key or kind:\n{}", problems.join("\n"));
}

#[test]
fn the_first_letter_decides_where_a_message_starts() {
    for text in ["سلام", "12 😀 שלום Sam", "ދިވެހި", "\u{200F}Sam"] {
        assert!(reads_right_to_left(text), "{text}");
    }
    for text in ["Sam سلام", "नमस्ते", "", "12 😀"] {
        assert!(!reads_right_to_left(text), "{text}");
    }
}

#[test]
fn right_to_left_text_starts_every_line_with_a_mark() {
    let text = format!("{}\n{}", t("ar", "about_body"), t("ar", "hint_unlock"));
    assert!(text.lines().filter(|l| !l.trim().is_empty()).all(|l| l.starts_with(RLM)));
    assert!(t("ur", "settings").starts_with(RLM));
    assert!(!t("hi", "settings").starts_with(RLM));
    // A marked message is still recognised, and not taken for an error.
    let shown_ar = shown("ar", "Contact added");
    assert!(shown_ar.starts_with(RLM));
    assert_eq!(shown_error("ar", &shown_ar), shown_ar);
    assert_eq!(message_key(&format!("{RLM}Contact added")).unwrap().0, "msg_contact_added");
}

/// These go to another person: the question for old messages, and what is sent with an invitation.
const SENT_AS_A_MESSAGE: &[&str] = &["old_ask_text", "invite_hello", "invite_hello_name", "invite_words"];

/// Thai, Lao, Khmer and Burmese have no spaces between words: a line breaks at spaces and at
/// zero-width spaces (U+200B). A phrase wider than a line would break inside a word.
fn assert_long_phrases_say_where_they_may_break(code: &str, script: std::ops::RangeInclusive<char>) {
    const MOST: usize = 30;
    let mut phrases = 0;
    let mut too_long = Vec::new();
    for (key, text) in table(code).unwrap() {
        for phrase in text.split(|c| !script.contains(&c)).filter(|p| !p.is_empty()) {
            phrases += 1;
            if phrase.chars().count() > MOST && !SENT_AS_A_MESSAGE.contains(key) {
                too_long.push(format!("{code}: {key}: {phrase}"));
            }
        }
    }
    assert!(phrases > 100, "{code}: only {phrases} phrases in its own script");
    assert!(too_long.is_empty(), "put zero-width spaces between words:\n{}", too_long.join("\n"));
}

#[test]
fn long_thai_phrases_say_where_they_may_break() {
    assert_long_phrases_say_where_they_may_break("th", '\u{0E00}'..='\u{0E7F}');
}

#[test]
fn long_lao_phrases_say_where_they_may_break() {
    assert_long_phrases_say_where_they_may_break("lo", '\u{0E80}'..='\u{0EFF}');
}

#[test]
fn long_khmer_phrases_say_where_they_may_break() {
    assert_long_phrases_say_where_they_may_break("km", '\u{1780}'..='\u{17FF}');
}

#[test]
fn long_burmese_phrases_say_where_they_may_break() {
    assert_long_phrases_say_where_they_may_break("my", '\u{1000}'..='\u{109F}');
}

/// Zero-width spaces are for our own screens, not for what a person sends.
#[test]
fn a_sent_message_has_no_zero_width_spaces() {
    for code in pack_codes() {
        for key in SENT_AS_A_MESSAGE {
            assert!(!t(code, key).contains('\u{200B}'), "{code}: {key}");
        }
    }
}

#[test]
fn every_invitation_names_the_app() {
    for code in pack_codes() {
        assert!(t(code, "invite_words").contains("GhalBol"), "{code}");
    }
}

#[test]
fn a_language_is_found_by_both_names_and_its_code() {
    let codes = |search: &str| find_languages(search).iter().map(|l| l.code).collect::<Vec<_>>();
    assert_eq!(codes(" ").len(), LANGUAGES.len());
    assert_eq!(codes("हिन्दी"), ["hi"]);
    assert_eq!(codes("TAMIL"), ["ta"]);
    assert!(codes("de").contains(&"de"));
    assert!(codes("no such language").is_empty());
}

#[test]
fn a_computer_without_a_camera_is_not_a_missing_file() {
    let said = "Could not open device 0: V4L2 Error: No such file or directory (os error 2)";
    assert_eq!(error_kind(said).key(), "err_camera");
}

#[test]
fn every_region_of_the_language_page_has_a_name() {
    for lang in LANGUAGES {
        assert!(english().contains_key(lang.region), "{}: {}", lang.code, lang.region);
    }
}

#[test]
fn the_app_starts_in_a_language_of_the_device() {
    for (tags, code) in [
        ("hi-IN,en-IN", "hi"),
        ("hi_IN.UTF-8", "hi"),
        ("ta-IN", "ta"),
        // One we don't have: the next of the person's languages.
        ("tlh-US,de-DE,en-US", "de"),
        ("zh-Hant-TW", "zh-Hant"),
        ("zh-HK", "zh-Hant"),
        ("zh-Hans-HK", "zh"),
        ("zh_CN.UTF-8", "zh"),
        ("pt-BR", "pt-BR"),
        ("pt-PT", "pt"),
        ("es-419", "es-MX"),
        ("nb-NO", "no"),
        ("in-ID", "id"),
        ("C.UTF-8", "en"),
        ("", "en"),
    ] {
        assert_eq!(first_known(tags), code, "{tags}");
    }
}
