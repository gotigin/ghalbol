//! UI text for every catalogue language: the app's screens, its status lines
//! and errors, and the phone notifications the engine posts.
//!
//! English is `translations/en.tsv` in this crate; every other catalogue
//! language with its own words is `translations/<code>.tsv` (one
//! `key<TAB>text` line per English key, `{placeholders}` kept exactly, `\n`
//! for a line break). `build.rs` deflates the packs into the binary and a
//! pack is inflated the first time its language is shown. Tests fail on any
//! missing key, broken placeholder or leftover English.
//!
//! **New UI string:** add the key to `en.tsv` (and to every pack), then run
//! `cargo test -p ghalbol_core i18n`. Never ship a label only in English.
//!
//! **Errors and status lines** are written in English where they happen,
//! deep in code that knows no language. [`shown`] turns such a message into
//! the person's language at the screen: a `msg_*` key holds a message's exact
//! English words (`{name}` where a value goes), so the text the code wrote is
//! matched back to its key and the values carried over. A technical error with
//! no key of its own is shown as its translated kind (`err_*`, see
//! [`error_kind`]), in English too; the English detail goes to the app log.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};

#[derive(Clone, Copy, Debug)]
pub struct LanguageInfo {
    pub code: &'static str,
    pub name_en: &'static str,
    pub native_name: &'static str,
    /// Key of the region's name, the title above its languages.
    pub region: &'static str,
}

/// Worldwide language catalogue (the picker). Every entry is fully
/// translated: its own pack, or its parent's ([`table_language`]).
pub const LANGUAGES: &[LanguageInfo] = &[
    LanguageInfo { code: "en", name_en: "English", native_name: "English", region: "region_world" },
    LanguageInfo { code: "hi", name_en: "Hindi", native_name: "हिन्दी", region: "region_india" },
    LanguageInfo { code: "bn", name_en: "Bengali", native_name: "বাংলা", region: "region_india" },
    LanguageInfo { code: "te", name_en: "Telugu", native_name: "తెలుగు", region: "region_india" },
    LanguageInfo { code: "mr", name_en: "Marathi", native_name: "मराठी", region: "region_india" },
    LanguageInfo { code: "ta", name_en: "Tamil", native_name: "தமிழ்", region: "region_india" },
    LanguageInfo { code: "ur", name_en: "Urdu", native_name: "اردو", region: "region_india" },
    LanguageInfo { code: "gu", name_en: "Gujarati", native_name: "ગુજરાતી", region: "region_india" },
    LanguageInfo { code: "kn", name_en: "Kannada", native_name: "ಕನ್ನಡ", region: "region_india" },
    LanguageInfo { code: "ml", name_en: "Malayalam", native_name: "മലയാളം", region: "region_india" },
    LanguageInfo { code: "or", name_en: "Odia", native_name: "ଓଡ଼ିଆ", region: "region_india" },
    LanguageInfo { code: "pa", name_en: "Punjabi", native_name: "ਪੰਜਾਬੀ", region: "region_india" },
    LanguageInfo { code: "as", name_en: "Assamese", native_name: "অসমীয়া", region: "region_india" },
    LanguageInfo { code: "mai", name_en: "Maithili", native_name: "मैथिली", region: "region_india" },
    LanguageInfo { code: "sa", name_en: "Sanskrit", native_name: "संस्कृतम्", region: "region_india" },
    LanguageInfo { code: "ks", name_en: "Kashmiri", native_name: "كٲشُر", region: "region_india" },
    LanguageInfo { code: "ne", name_en: "Nepali", native_name: "नेपाली", region: "region_india" },
    LanguageInfo { code: "sd", name_en: "Sindhi", native_name: "سنڌي", region: "region_india" },
    LanguageInfo { code: "kok", name_en: "Konkani", native_name: "कोंकणी", region: "region_india" },
    LanguageInfo { code: "doi", name_en: "Dogri", native_name: "डोगरी", region: "region_india" },
    LanguageInfo { code: "mni", name_en: "Manipuri", native_name: "ꯃꯤꯇꯩꯂꯣꯟ", region: "region_india" },
    LanguageInfo { code: "sat", name_en: "Santali", native_name: "ᱥᱟᱱᱛᱟᱲᱤ", region: "region_india" },
    LanguageInfo { code: "brx", name_en: "Bodo", native_name: "बर'", region: "region_india" },
    LanguageInfo { code: "bho", name_en: "Bhojpuri", native_name: "भोजपुरी", region: "region_india" },
    LanguageInfo { code: "awa", name_en: "Awadhi", native_name: "अवधी", region: "region_india" },
    LanguageInfo { code: "mag", name_en: "Magahi", native_name: "मगही", region: "region_india" },
    LanguageInfo { code: "hne", name_en: "Chhattisgarhi", native_name: "छत्तीसगढ़ी", region: "region_india" },
    LanguageInfo { code: "raj", name_en: "Rajasthani", native_name: "राजस्थानी", region: "region_india" },
    LanguageInfo { code: "tcy", name_en: "Tulu", native_name: "ತುಳು", region: "region_india" },
    LanguageInfo { code: "trp", name_en: "Kokborok", native_name: "ককবরক", region: "region_india" },
    LanguageInfo { code: "lus", name_en: "Mizo", native_name: "Mizo ṭawng", region: "region_india" },
    LanguageInfo { code: "kha", name_en: "Khasi", native_name: "Khasi", region: "region_india" },
    LanguageInfo { code: "grt", name_en: "Garo", native_name: "A·chik", region: "region_india" },
    LanguageInfo { code: "lep", name_en: "Lepcha", native_name: "Lepcha", region: "region_india" },
    LanguageInfo { code: "gom", name_en: "Goan Konkani", native_name: "गोंयची कोंकणी", region: "region_india" },
    LanguageInfo { code: "bo", name_en: "Tibetan", native_name: "བོད་སྐད་", region: "region_india" },
    LanguageInfo { code: "si", name_en: "Sinhala", native_name: "සිංහල", region: "region_south_asia" },
    LanguageInfo { code: "dv", name_en: "Dhivehi", native_name: "ދިވެހި", region: "region_south_asia" },
    LanguageInfo { code: "ps", name_en: "Pashto", native_name: "پښتو", region: "region_south_asia" },
    LanguageInfo { code: "fa", name_en: "Persian", native_name: "فارسی", region: "region_middle_east" },
    LanguageInfo { code: "zh", name_en: "Chinese (Simplified)", native_name: "中文", region: "region_east_asia" },
    LanguageInfo { code: "zh-Hant", name_en: "Chinese (Traditional)", native_name: "繁體中文", region: "region_east_asia" },
    LanguageInfo { code: "yue", name_en: "Cantonese", native_name: "粵語", region: "region_east_asia" },
    LanguageInfo { code: "ja", name_en: "Japanese", native_name: "日本語", region: "region_east_asia" },
    LanguageInfo { code: "ko", name_en: "Korean", native_name: "한국어", region: "region_east_asia" },
    LanguageInfo { code: "vi", name_en: "Vietnamese", native_name: "Tiếng Việt", region: "region_southeast_asia" },
    LanguageInfo { code: "th", name_en: "Thai", native_name: "ไทย", region: "region_southeast_asia" },
    LanguageInfo { code: "id", name_en: "Indonesian", native_name: "Bahasa Indonesia", region: "region_southeast_asia" },
    LanguageInfo { code: "ms", name_en: "Malay", native_name: "Bahasa Melayu", region: "region_southeast_asia" },
    LanguageInfo { code: "fil", name_en: "Filipino", native_name: "Filipino", region: "region_southeast_asia" },
    LanguageInfo { code: "my", name_en: "Burmese", native_name: "မြန်မာ", region: "region_southeast_asia" },
    LanguageInfo { code: "km", name_en: "Khmer", native_name: "ខ្មែរ", region: "region_southeast_asia" },
    LanguageInfo { code: "lo", name_en: "Lao", native_name: "ລາວ", region: "region_southeast_asia" },
    LanguageInfo { code: "ar", name_en: "Arabic", native_name: "العربية", region: "region_middle_east" },
    LanguageInfo { code: "he", name_en: "Hebrew", native_name: "עברית", region: "region_middle_east" },
    LanguageInfo { code: "tr", name_en: "Turkish", native_name: "Türkçe", region: "region_middle_east" },
    LanguageInfo { code: "az", name_en: "Azerbaijani", native_name: "Azərbaycan", region: "region_central_asia" },
    LanguageInfo { code: "kk", name_en: "Kazakh", native_name: "Қазақша", region: "region_central_asia" },
    LanguageInfo { code: "uz", name_en: "Uzbek", native_name: "Oʻzbekcha", region: "region_central_asia" },
    LanguageInfo { code: "ky", name_en: "Kyrgyz", native_name: "Кыргызча", region: "region_central_asia" },
    LanguageInfo { code: "tg", name_en: "Tajik", native_name: "Тоҷикӣ", region: "region_central_asia" },
    LanguageInfo { code: "tk", name_en: "Turkmen", native_name: "Türkmençe", region: "region_central_asia" },
    LanguageInfo { code: "mn", name_en: "Mongolian", native_name: "Монгол", region: "region_east_asia" },
    LanguageInfo { code: "es", name_en: "Spanish", native_name: "Español", region: "region_europe" },
    LanguageInfo { code: "fr", name_en: "French", native_name: "Français", region: "region_europe" },
    LanguageInfo { code: "pt", name_en: "Portuguese", native_name: "Português", region: "region_europe" },
    LanguageInfo { code: "de", name_en: "German", native_name: "Deutsch", region: "region_europe" },
    LanguageInfo { code: "it", name_en: "Italian", native_name: "Italiano", region: "region_europe" },
    LanguageInfo { code: "ru", name_en: "Russian", native_name: "Русский", region: "region_europe" },
    LanguageInfo { code: "uk", name_en: "Ukrainian", native_name: "Українська", region: "region_europe" },
    LanguageInfo { code: "pl", name_en: "Polish", native_name: "Polski", region: "region_europe" },
    LanguageInfo { code: "nl", name_en: "Dutch", native_name: "Nederlands", region: "region_europe" },
    LanguageInfo { code: "ro", name_en: "Romanian", native_name: "Română", region: "region_europe" },
    LanguageInfo { code: "hu", name_en: "Hungarian", native_name: "Magyar", region: "region_europe" },
    LanguageInfo { code: "cs", name_en: "Czech", native_name: "Čeština", region: "region_europe" },
    LanguageInfo { code: "sk", name_en: "Slovak", native_name: "Slovenčina", region: "region_europe" },
    LanguageInfo { code: "bg", name_en: "Bulgarian", native_name: "Български", region: "region_europe" },
    LanguageInfo { code: "sr", name_en: "Serbian", native_name: "Српски", region: "region_europe" },
    LanguageInfo { code: "hr", name_en: "Croatian", native_name: "Hrvatski", region: "region_europe" },
    LanguageInfo { code: "bs", name_en: "Bosnian", native_name: "Bosanski", region: "region_europe" },
    LanguageInfo { code: "sl", name_en: "Slovenian", native_name: "Slovenščina", region: "region_europe" },
    LanguageInfo { code: "el", name_en: "Greek", native_name: "Ελληνικά", region: "region_europe" },
    LanguageInfo { code: "sv", name_en: "Swedish", native_name: "Svenska", region: "region_europe" },
    LanguageInfo { code: "no", name_en: "Norwegian", native_name: "Norsk", region: "region_europe" },
    LanguageInfo { code: "da", name_en: "Danish", native_name: "Dansk", region: "region_europe" },
    LanguageInfo { code: "fi", name_en: "Finnish", native_name: "Suomi", region: "region_europe" },
    LanguageInfo { code: "is", name_en: "Icelandic", native_name: "Íslenska", region: "region_europe" },
    LanguageInfo { code: "ga", name_en: "Irish", native_name: "Gaeilge", region: "region_europe" },
    LanguageInfo { code: "cy", name_en: "Welsh", native_name: "Cymraeg", region: "region_europe" },
    LanguageInfo { code: "ca", name_en: "Catalan", native_name: "Català", region: "region_europe" },
    LanguageInfo { code: "eu", name_en: "Basque", native_name: "Euskara", region: "region_europe" },
    LanguageInfo { code: "gl", name_en: "Galician", native_name: "Galego", region: "region_europe" },
    LanguageInfo { code: "lt", name_en: "Lithuanian", native_name: "Lietuvių", region: "region_europe" },
    LanguageInfo { code: "lv", name_en: "Latvian", native_name: "Latviešu", region: "region_europe" },
    LanguageInfo { code: "et", name_en: "Estonian", native_name: "Eesti", region: "region_europe" },
    LanguageInfo { code: "mt", name_en: "Maltese", native_name: "Malti", region: "region_europe" },
    LanguageInfo { code: "sq", name_en: "Albanian", native_name: "Shqip", region: "region_europe" },
    LanguageInfo { code: "mk", name_en: "Macedonian", native_name: "Македонски", region: "region_europe" },
    LanguageInfo { code: "be", name_en: "Belarusian", native_name: "Беларуская", region: "region_europe" },
    LanguageInfo { code: "ka", name_en: "Georgian", native_name: "ქართული", region: "region_europe" },
    LanguageInfo { code: "hy", name_en: "Armenian", native_name: "Հայերեն", region: "region_europe" },
    LanguageInfo { code: "sw", name_en: "Swahili", native_name: "Kiswahili", region: "region_africa" },
    LanguageInfo { code: "am", name_en: "Amharic", native_name: "አማርኛ", region: "region_africa" },
    LanguageInfo { code: "ha", name_en: "Hausa", native_name: "Hausa", region: "region_africa" },
    LanguageInfo { code: "yo", name_en: "Yoruba", native_name: "Yorùbá", region: "region_africa" },
    LanguageInfo { code: "ig", name_en: "Igbo", native_name: "Igbo", region: "region_africa" },
    LanguageInfo { code: "zu", name_en: "Zulu", native_name: "isiZulu", region: "region_africa" },
    LanguageInfo { code: "xh", name_en: "Xhosa", native_name: "isiXhosa", region: "region_africa" },
    LanguageInfo { code: "af", name_en: "Afrikaans", native_name: "Afrikaans", region: "region_africa" },
    LanguageInfo { code: "so", name_en: "Somali", native_name: "Soomaali", region: "region_africa" },
    LanguageInfo { code: "rw", name_en: "Kinyarwanda", native_name: "Ikinyarwanda", region: "region_africa" },
    LanguageInfo { code: "mg", name_en: "Malagasy", native_name: "Malagasy", region: "region_africa" },
    LanguageInfo { code: "pt-BR", name_en: "Portuguese (Brazil)", native_name: "Português (Brasil)", region: "region_americas" },
    LanguageInfo { code: "es-MX", name_en: "Spanish (Mexico)", native_name: "Español (México)", region: "region_americas" },
    LanguageInfo { code: "ht", name_en: "Haitian Creole", native_name: "Kreyòl ayisyen", region: "region_americas" },
    LanguageInfo { code: "qu", name_en: "Quechua", native_name: "Runa Simi", region: "region_americas" },
    LanguageInfo { code: "gn", name_en: "Guarani", native_name: "Avañe'ẽ", region: "region_americas" },
];

/// The languages whose own name, English name or code contains `search`; all of them for none.
pub fn find_languages(search: &str) -> Vec<&'static LanguageInfo> {
    let search = search.trim().to_lowercase();
    LANGUAGES
        .iter()
        .filter(|lang| {
            lang.native_name.to_lowercase().contains(&search)
                || lang.name_en.to_lowercase().contains(&search)
                || lang.code.eq_ignore_ascii_case(&search)
        })
        .collect()
}

/// The language of the device as a catalogue code.
pub fn system_code() -> String {
    first_known(&crate::device_look::languages()).into()
}

/// People name several languages on their phone, the preferred one first. English if there is none we have.
fn first_known(tags: &str) -> &'static str {
    tags.split(',').find_map(known_code).unwrap_or("en")
}

/// Map OS / preference tags onto a catalogue code (`zh_TW` → `zh-Hant`, etc.).
pub fn resolve_code(raw: &str) -> &'static str {
    known_code(raw).unwrap_or("en")
}

fn known_code(raw: &str) -> Option<&'static str> {
    let lower = raw.split(['.', '@']).next()?.trim().replace('_', "-").to_ascii_lowercase();
    if let Some(info) = language_by_code(&lower) {
        return Some(info.code);
    }
    let primary = lower.split('-').next()?;
    // With the script and the country, as Android says it: `zh-Hant-TW`, `pt-Latn-BR`.
    let has = |wanted: &[&str]| lower.split('-').skip(1).any(|part| wanted.contains(&part));
    let code = match primary {
        "zh" if has(&["hant"]) || (has(&["tw", "hk", "mo"]) && !has(&["hans"])) => "zh-Hant",
        "pt" if has(&["br"]) => "pt-BR",
        "es" if has(&["mx", "419"]) => "es-MX",
        "nb" | "nn" => "no",
        "tl" => "fil",
        "iw" => "he",
        "in" => "id",
        other => other,
    };
    language_by_code(code).map(|info| info.code)
}

pub fn language_by_code(code: &str) -> Option<&'static LanguageInfo> {
    LANGUAGES.iter().find(|l| l.code.eq_ignore_ascii_case(code))
}

/// Catalogue languages that read another language's pack: a regional
/// variant that shares its parent's words, Cantonese (Traditional Chinese
/// script) and Goan Konkani (Konkani in Devanagari). Unknown codes read
/// English.
pub fn table_language(lang: &str) -> &'static str {
    match lang {
        "" => "en",
        "es-MX" => "es",
        "yue" => "zh-Hant",
        "gom" => "kok",
        other => language_by_code(other).map(|l| l.code).unwrap_or("en"),
    }
}

/// Right-to-left catalogue languages.
pub fn is_rtl(lang: &str) -> bool {
    matches!(
        table_language(lang),
        "ar" | "fa" | "ur" | "he" | "ps" | "sd" | "ks" | "dv"
    )
}

static CURRENT: RwLock<String> = RwLock::new(String::new());

/// The language the person chose (the app sets it at start and on every
/// change). The engine reads it for text it shows itself: notifications.
pub fn set_current(lang: &str) {
    let code = if lang.trim().is_empty() {
        "en".to_string()
    } else {
        resolve_code(lang).to_string()
    };
    if let Ok(mut cur) = CURRENT.write() {
        *cur = code;
    }
    #[cfg(target_os = "android")]
    crate::incoming_call_android::write_notice_texts();
}

pub fn current() -> String {
    match CURRENT.read() {
        Ok(cur) if !cur.is_empty() => cur.clone(),
        _ => "en".into(),
    }
}

/// `key` in `lang`; English when the pack lacks it (tests forbid that), the
/// key itself when English lacks it too.
pub fn t(lang: &str, key: &str) -> String {
    rtl_marks(lang, lookup(lang, key).unwrap_or(key).to_string())
}

/// RIGHT-TO-LEFT MARK. Makepad lays out a paragraph that starts with it
/// right to left (Makepad patch `rtl_paragraph_direction`), so a sentence
/// ends on the left and "label: value" reads in Arabic order.
pub const RLM: char = '\u{200F}';

/// `text` with an RLM at the start of every non-empty line when `lang` is
/// right to left; other languages unchanged.
pub fn rtl_marks(lang: &str, text: String) -> String {
    if !is_rtl(lang) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 3 * (1 + text.matches('\n').count()));
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if !line.trim().is_empty() && !line.starts_with(RLM) {
            out.push(RLM);
        }
        out.push_str(line);
    }
    out
}

/// Whether what a person wrote starts right to left: its first letter decides.
pub fn reads_right_to_left(text: &str) -> bool {
    let first = text.chars().find(|c| *c == RLM || c.is_alphabetic());
    first.is_some_and(|c| {
        let hebrew_to_arabic = matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}');
        c == RLM || hebrew_to_arabic || matches!(c, '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
    })
}

fn strip_rlm(text: &str) -> String {
    text.chars().filter(|c| *c != RLM).collect()
}

/// `key` in the current language ([`set_current`]).
pub fn tc(key: &str) -> String {
    t(&current(), key)
}

/// `key` in `lang` with `{name}` holes filled from `args`.
pub fn tf(lang: &str, key: &str, args: &[(&str, &str)]) -> String {
    rtl_marks(lang, fill(lookup(lang, key).unwrap_or(key), args))
}

/// [`tf`] in the current language.
pub fn tfc(key: &str, args: &[(&str, &str)]) -> String {
    tf(&current(), key, args)
}

fn lookup(lang: &str, key: &str) -> Option<&'static str> {
    let code = table_language(lang);
    if code != "en" {
        if let Some(hit) = table(code).and_then(|t| t.get(key).copied()) {
            return Some(hit);
        }
    }
    table("en").and_then(|t| t.get(key).copied())
}

/// Put `args` into `text`'s `{name}` holes; an unknown hole stays as written.
pub fn fill(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                if let Some((_, value)) = args.iter().find(|(k, _)| *k == name) {
                    out.push_str(&rest[..open]);
                    out.push_str(value);
                } else {
                    out.push_str(&rest[..open + 1 + close + 1]);
                }
                rest = &after[close + 1..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

// build.rs deflates each translations/<code>.tsv into OUT_DIR and lists them
// here as `PACKS`.
mod packs {
    include!(concat!(env!("OUT_DIR"), "/translations.rs"));
}

type Table = HashMap<&'static str, &'static str>;

static TABLES: [OnceLock<Table>; packs::PACKS.len()] =
    [const { OnceLock::new() }; packs::PACKS.len()];

/// Codes that have a pack of their own (English included).
pub fn pack_codes() -> impl Iterator<Item = &'static str> {
    packs::PACKS.iter().map(|(c, _)| *c)
}

fn table(code: &str) -> Option<&'static Table> {
    let i = packs::PACKS.iter().position(|(c, _)| *c == code)?;
    Some(TABLES[i].get_or_init(|| parse_pack(inflate(packs::PACKS[i].1))))
}

/// `key<TAB>text` lines; `#` starts a comment line; `\n` in a text is a line
/// break and `\t` a tab.
fn parse_pack(text: &'static str) -> Table {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(k, v)| {
            let v: &'static str = if v.contains('\\') {
                Box::leak(v.replace("\\n", "\n").replace("\\t", "\t").into_boxed_str())
            } else {
                v
            };
            (k, v)
        })
        .collect()
}

fn inflate(bytes: &[u8]) -> &'static str {
    use std::io::Read;
    let mut text = String::new();
    // build.rs wrote these bytes; a failure would only mean a corrupt build,
    // and English (or the key) is a safe answer then: never panic here.
    if flate2::read::DeflateDecoder::new(bytes)
        .read_to_string(&mut text)
        .is_err()
    {
        text.clear();
    }
    Box::leak(text.into_boxed_str())
}

// ——— Messages: English status lines and errors shown in another language ———

/// A text cut at its `{name}` holes.
#[derive(Debug)]
enum Part {
    Text(String),
    Hole(String),
}

#[derive(Debug)]
struct Pattern {
    key: &'static str,
    parts: Vec<Part>,
    /// Characters outside the holes: the more, the surer a match.
    fixed: usize,
}

/// `msg_*` keys by their English words, surest first.
fn message_patterns() -> &'static [Pattern] {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let Some(en) = table("en") else {
            return Vec::new();
        };
        let mut keys: Vec<&'static str> =
            en.keys().copied().filter(|k| k.starts_with("msg_")).collect();
        keys.sort_unstable();
        let mut pats: Vec<Pattern> = keys.iter().map(|k| pattern(k, en[k])).collect();
        pats.sort_by(|a, b| b.fixed.cmp(&a.fixed));
        pats
    })
}

fn pattern(key: &'static str, text: &str) -> Pattern {
    let parts = parts_of(text);
    let fixed = parts
        .iter()
        .map(|p| match p {
            Part::Text(s) => s.chars().count(),
            Part::Hole(_) => 0,
        })
        .sum();
    Pattern { key, parts, fixed }
}

/// `"Wrong PIN for {who}"` → text, hole. A brace that does not close a plain
/// name stays text.
fn parts_of(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut words = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close)
                if close > 0
                    && after[..close]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                words.push_str(&rest[..open]);
                if !words.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut words)));
                }
                parts.push(Part::Hole(after[..close].to_string()));
                rest = &after[close + 1..];
            }
            _ => {
                words.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    words.push_str(rest);
    if !words.is_empty() {
        parts.push(Part::Text(words));
    }
    parts
}

/// The values in `msg`'s holes when `msg` reads as `parts` end to end. A
/// hole takes the shortest run up to the next fixed words; a last hole takes
/// the rest. Two holes side by side cannot be told apart: no match.
fn match_parts<'a>(parts: &[Part], msg: &'a str) -> Option<Vec<(String, &'a str)>> {
    let mut values = Vec::new();
    let mut rest = msg;
    let mut i = 0;
    while i < parts.len() {
        match &parts[i] {
            Part::Text(t) => {
                rest = rest.strip_prefix(t.as_str())?;
                i += 1;
            }
            Part::Hole(name) => match parts.get(i + 1) {
                None => {
                    if rest.is_empty() {
                        return None;
                    }
                    values.push((name.clone(), rest));
                    rest = "";
                    i += 1;
                }
                Some(Part::Text(next)) => {
                    // A text that ends the pattern must end the message.
                    let at = if i + 2 == parts.len() {
                        if !rest.ends_with(next.as_str()) {
                            return None;
                        }
                        rest.len() - next.len()
                    } else {
                        rest.find(next.as_str())?
                    };
                    if at == 0 {
                        return None;
                    }
                    values.push((name.clone(), &rest[..at]));
                    rest = &rest[at..];
                    i += 1;
                }
                Some(Part::Hole(_)) => return None,
            },
        }
    }
    rest.is_empty().then_some(values)
}

/// The `msg_*` key whose English words `msg` is, with the values in its holes.
pub fn message_key(msg: &str) -> Option<(&'static str, Vec<(String, String)>)> {
    let bare = strip_rlm(msg);
    let msg = bare.trim();
    if msg.is_empty() {
        return None;
    }
    for p in message_patterns() {
        if let Some(values) = match_parts(&p.parts, msg) {
            let values = values.into_iter().map(|(k, v)| (k, v.to_string())).collect();
            return Some((p.key, values));
        }
    }
    None
}

/// An English status line as the person reads it in `lang`.
///
/// A message that is a `msg_*` text becomes that key's translation, with the
/// values carried over (a value that is itself such a message is translated
/// too). Lines, and parts joined by " · " / " — " / ": ", are read one by
/// one. Anything else (a name, text already translated) stays as it came.
pub fn shown(lang: &str, msg: &str) -> String {
    translate_status(lang, msg).unwrap_or_else(|| msg.to_string())
}

/// An English error as the person reads it in `lang`: like [`shown`], and a
/// technical error with no key of its own reads as its translated kind. The
/// English detail goes to the app log. Text that is already in `lang` stays
/// as it is.
pub fn shown_error(lang: &str, msg: &str) -> String {
    translate_status(lang, msg).unwrap_or_else(|| plain_kind(lang, msg))
}

/// The kind of a technical error in `lang`; anything else as it came.
fn plain_kind(lang: &str, msg: &str) -> String {
    if !msg.chars().any(|c| c.is_alphabetic()) || is_native_text(lang, msg) {
        return msg.to_string();
    }
    let kind = error_kind(msg);
    if kind == ErrorKind::NotAnError {
        return msg.to_string();
    }
    log_detail(msg);
    t(lang, kind.key())
}

/// Screens read the same error again and again; the log gets it once.
fn log_detail(msg: &str) {
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != msg {
        crate::flow_log::warn("app", msg);
        *last = msg.to_string();
    }
}

/// A chat preview or call-history line the engine wrote ("Voice message
/// 0:05", "Missed voice call") in `lang`. Only `msg_preview_*` / `msg_call_*`
/// texts are read: anything else is what a person typed and stays as is.
pub fn shown_preview(lang: &str, msg: &str) -> String {
    // Chats from older versions have these with a capital letter.
    let msg = match msg {
        "Missed Voice call" => "Missed voice call",
        "Missed Video call" => "Missed video call",
        _ => msg,
    };
    if table_language(lang) == "en" {
        return msg.to_string();
    }
    match message_key(msg) {
        Some((key, _)) if key.starts_with("msg_preview_") || key.starts_with("msg_call_") => {
            translate_message(lang, msg, 2).unwrap_or_else(|| msg.to_string())
        }
        _ => msg.to_string(),
    }
}

/// [`shown_error`] in the current language.
pub fn shown_error_current(msg: &str) -> String {
    shown_error(&current(), msg)
}

/// True when `msg` reads as one of `lang`'s own texts (values in its holes).
fn is_native_text(lang: &str, msg: &str) -> bool {
    let code = table_language(lang);
    let Some(tab) = table(code) else {
        return false;
    };
    let bare = strip_rlm(msg);
    let msg = bare.trim();
    if tab.values().any(|v| *v == msg) {
        return true;
    }
    tab.values()
        .filter(|v| v.contains('{'))
        .any(|v| match_parts(&parts_of(v), msg).is_some())
}

fn translate_status(lang: &str, msg: &str) -> Option<String> {
    if !msg.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    if let Some(text) = translate_message(lang, msg, 2) {
        return Some(text);
    }
    // Lines read one by one; a line with no key stays as it came.
    if msg.contains('\n') {
        let lines: Vec<String> = msg.lines().map(|l| shown(lang, l)).collect();
        return Some(lines.join("\n"));
    }
    for sep in [" · ", " — "] {
        if msg.contains(sep) {
            let parts: Vec<&str> = msg.split(sep).collect();
            if parts.iter().all(|p| translate_message(lang, p, 2).is_some()) {
                return Some(
                    parts
                        .iter()
                        .map(|p| translate_message(lang, p, 2).unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(sep),
                );
            }
        }
    }
    // "<what failed>: <why>" — the lead and the reason each on their own.
    if let Some((lead, why)) = msg.split_once(": ") {
        if let (Some(a), Some(b)) = (
            translate_message(lang, lead, 1),
            translate_message(lang, why, 1),
        ) {
            return Some(format!("{a}: {b}"));
        }
    }
    None
}

/// [`shown`] in the current language.
pub fn shown_current(msg: &str) -> String {
    shown(&current(), msg)
}

fn translate_message(lang: &str, msg: &str, depth: u8) -> Option<String> {
    let (key, values) = message_key(msg)?;
    let values: Vec<(String, String)> = values
        .into_iter()
        .map(|(name, value)| {
            let value = if depth > 0 {
                match translate_message(lang, &value, depth - 1) {
                    Some(text) => text,
                    None if name == "error" => plain_kind(lang, &value),
                    None => value,
                }
            } else {
                value
            };
            (name, value)
        })
        .collect();
    let args: Vec<(&str, &str)> = values.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Some(tf(lang, key, &args))
}

/// What kind of failure a technical error (one with no `msg_*` key) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Camera,
    Video,
    Sound,
    VoiceNote,
    Call,
    File,
    Picture,
    Invite,
    Identity,
    Security,
    Network,
    Message,
    Storage,
    Other,
    /// Not an error at all: a plain status line with no key; shown as it came.
    NotAnError,
}

impl ErrorKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Camera => "err_camera",
            Self::Video => "err_video",
            Self::Sound => "err_sound",
            Self::VoiceNote => "err_voice_note",
            Self::Call => "err_call",
            Self::File => "err_file",
            Self::Picture => "err_picture",
            Self::Invite => "err_invite",
            Self::Identity => "err_identity",
            Self::Security => "err_security",
            Self::Network => "err_network",
            Self::Message => "err_message",
            Self::Storage => "err_storage",
            Self::Other | Self::NotAnError => "err_other",
        }
    }
}

/// Sort a technical error into a kind the person can read. The first rule
/// whose word appears in the (lower-cased) error wins; order matters.
pub fn error_kind(msg: &str) -> ErrorKind {
    use ErrorKind::*;
    let m = msg.to_lowercase();
    const RULES: &[(&[&str], ErrorKind)] = &[
        (&["camera", "capture request", "preview", "could not open device"], Camera),
        (&["h264", "mediacodec", "openh264", "video", "keyframe", "sps/pps"], Video),
        (&["voice", "recording", "duration_ms", "opus blob", "audio_b64"], VoiceNote),
        (
            &[
                "mic", "speaker", "audio", "opus", "pcm", "output device", "output config",
                "input stream", "output stream", "start output", "sound",
            ],
            Sound,
        ),
        (&["qr", "picture"], Picture),
        (
            &["invite", "ghalbol.share", "connect_url", "connect invite", "extra path segments"],
            Invite,
        ),
        (
            &[
                "attach", "file", "download", "picked", "chosen", "save path", "sha256",
                "size_plaintext", "offer",
            ],
            File,
        ),
        (
            &[
                "call", "bridge", "media", "noise", "mux", "frame", "transport kem", "accept",
                "ringing", "busy", "remote static", "hkdf",
            ],
            Call,
        ),
        (
            &[
                "keystore", "vault", "backup", "password", "unlock", "biometric", "identity",
                "namespace",
            ],
            Identity,
        ),
        (
            &[
                "key", "signature", "secp256k1", "ed25519", "ecdsa", "seal", "cipher", "nonce",
                "sig hex", "sig_hex", "proof", "token", "decrypt", "encrypt",
            ],
            Security,
        ),
        (
            &[
                "coord", "http", "ws ", "ws:", "websocket", "socks", "tor", "webtunnel", "mdns",
                "delivery", "mailbox", "register", "lookup", "heartbeat", "p2p", "peer stream",
                "connect session", "network", "dns", "url", "host", "port", "multiaddr",
                "endpoint", "relay", "authority", "ipv6", "socket", "connect", "tls", "ws closed",
                "ws read", "ws binary", "ws json", "health", "offline", "timed out",
            ],
            Network,
        ),
        (
            &[
                "message", "text", "ack", "envelope", "recipient", "sender", "json", "inner",
                "peer", "contact", "wire", "alias", "topic", "list send", "read send",
                "played", "extend",
            ],
            Message,
        ),
        (
            &[
                "dir", "read", "write", "metadata", "path", "storage", "home", "userprofile",
                "disk", "commit", "parse",
            ],
            Storage,
        ),
        (
            &[
                "invalid", "empty", "missing", "too large", "too long", "too short", "mismatch",
                "must", "not ", "failed", "error", "unsupported", "unknown", "truncated",
                "exceeds", "out of range", "oversize", "short", "stopped", "unavailable",
                "unset", "odd length", "exhausted", "no ", "stream",
            ],
            Other,
        ),
    ];
    for (words, kind) in RULES {
        if words.iter().any(|w| m.contains(w)) {
            return *kind;
        }
    }
    NotAnError
}

#[cfg(test)]
mod tests;
