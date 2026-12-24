//! Slim site i18n for ghalbol.com on Makepad rev 1f60033.
//! Packs: `/i18n/<code>.tsv`. Lang chip bridge: `#l=<code>` from lang-nav.js.

use makepad_widgets::shader::draw_text::FontFamily;
use makepad_widgets::{Cx, Label, LiveId, Markdown, WidgetRef, WidgetUid, live_id};
use std::collections::HashMap;

#[path = "languages.rs"]
mod languages;
pub use languages::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptGroup {
    Latin,
    LatinExt,
    Cyrillic,
    Greek,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Oriya,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Arabic,
    Hebrew,
    Thaana,
    Tibetan,
    OlChiki,
    MeeteiMayek,
    Thai,
    Lao,
    Khmer,
    Myanmar,
    Ethiopic,
    Armenian,
    Georgian,
    CjkSc,
    CjkTc,
    CjkJp,
    CjkKr,
}

pub fn is_rtl(code: &str) -> bool {
    matches!(
        code.split(['-', '_']).next().unwrap_or(code),
        "ar" | "ur" | "fa" | "he" | "dv" | "ps" | "sd" | "ks" | "yi" | "ckb" | "ug"
    )
}

impl ScriptGroup {
    /// Hidden prototype labels in ui.rs (`i18n_fonts.font_<script>` and
    /// `font_<script>_bold`) that carry this script's faces. None where the
    /// page's own Plex faces cover the script.
    pub fn font_protos(self) -> Option<(LiveId, LiveId)> {
        Some(match self {
            ScriptGroup::Latin | ScriptGroup::Cyrillic | ScriptGroup::Greek => return None,
            ScriptGroup::LatinExt => (live_id!(font_latin_ext), live_id!(font_latin_ext_bold)),
            ScriptGroup::Devanagari => (live_id!(font_devanagari), live_id!(font_devanagari_bold)),
            ScriptGroup::Bengali => (live_id!(font_bengali), live_id!(font_bengali_bold)),
            ScriptGroup::Gurmukhi => (live_id!(font_gurmukhi), live_id!(font_gurmukhi_bold)),
            ScriptGroup::Gujarati => (live_id!(font_gujarati), live_id!(font_gujarati_bold)),
            ScriptGroup::Oriya => (live_id!(font_oriya), live_id!(font_oriya_bold)),
            ScriptGroup::Tamil => (live_id!(font_tamil), live_id!(font_tamil_bold)),
            ScriptGroup::Telugu => (live_id!(font_telugu), live_id!(font_telugu_bold)),
            ScriptGroup::Kannada => (live_id!(font_kannada), live_id!(font_kannada_bold)),
            ScriptGroup::Malayalam => (live_id!(font_malayalam), live_id!(font_malayalam_bold)),
            ScriptGroup::Sinhala => (live_id!(font_sinhala), live_id!(font_sinhala_bold)),
            ScriptGroup::Arabic => (live_id!(font_arabic), live_id!(font_arabic_bold)),
            ScriptGroup::Hebrew => (live_id!(font_hebrew), live_id!(font_hebrew_bold)),
            ScriptGroup::Thaana => (live_id!(font_thaana), live_id!(font_thaana_bold)),
            ScriptGroup::Tibetan => (live_id!(font_tibetan), live_id!(font_tibetan_bold)),
            ScriptGroup::OlChiki => (live_id!(font_olchiki), live_id!(font_olchiki_bold)),
            ScriptGroup::MeeteiMayek => (live_id!(font_meetei), live_id!(font_meetei_bold)),
            ScriptGroup::Thai => (live_id!(font_thai), live_id!(font_thai_bold)),
            ScriptGroup::Lao => (live_id!(font_lao), live_id!(font_lao_bold)),
            ScriptGroup::Khmer => (live_id!(font_khmer), live_id!(font_khmer_bold)),
            ScriptGroup::Myanmar => (live_id!(font_myanmar), live_id!(font_myanmar_bold)),
            ScriptGroup::Ethiopic => (live_id!(font_ethiopic), live_id!(font_ethiopic_bold)),
            ScriptGroup::Armenian => (live_id!(font_armenian), live_id!(font_armenian_bold)),
            ScriptGroup::Georgian => (live_id!(font_georgian), live_id!(font_georgian_bold)),
            ScriptGroup::CjkSc => (live_id!(font_cjk_sc), live_id!(font_cjk_sc_bold)),
            ScriptGroup::CjkTc => (live_id!(font_cjk_tc), live_id!(font_cjk_tc_bold)),
            ScriptGroup::CjkJp => (live_id!(font_cjk_jp), live_id!(font_cjk_jp_bold)),
            ScriptGroup::CjkKr => (live_id!(font_cjk_kr), live_id!(font_cjk_kr_bold)),
        })
    }
}

/// A script's regular and bold faces, read off the ui.rs prototypes.
pub struct ScriptFonts {
    pub regular: FontFamily,
    pub bold: FontFamily,
}

fn proto_family(cx: &mut Cx, ui: &WidgetRef, id: LiveId) -> Option<FontFamily> {
    let proto = ui.widget(cx, &[live_id!(i18n_fonts), id]);
    let label = proto.borrow::<Label>()?;
    Some(label.draw_text.text_style.font_family.clone())
}

/// Faces for `group`, or None when the page's Plex faces are the right ones.
pub fn script_fonts(cx: &mut Cx, ui: &WidgetRef, group: ScriptGroup) -> Option<ScriptFonts> {
    let (regular, bold) = group.font_protos()?;
    Some(ScriptFonts {
        regular: proto_family(cx, ui, regular)?,
        bold: proto_family(cx, ui, bold)?,
    })
}

/// Script of a catalogue language's site copy (by its table language).
pub fn script_group(code: &str) -> ScriptGroup {
    match table_language(code) {
        "hi" | "mr" | "ne" | "sa" | "mai" | "bho" | "awa" | "mag" | "hne" | "raj" | "kok"
        | "doi" | "brx" => ScriptGroup::Devanagari,
        "bn" | "as" | "trp" | "bpy" => ScriptGroup::Bengali,
        "pa" => ScriptGroup::Gurmukhi,
        "gu" => ScriptGroup::Gujarati,
        "or" => ScriptGroup::Oriya,
        "ta" => ScriptGroup::Tamil,
        "te" => ScriptGroup::Telugu,
        "kn" | "tcy" => ScriptGroup::Kannada,
        "ml" => ScriptGroup::Malayalam,
        "si" => ScriptGroup::Sinhala,
        "ar" | "ur" | "fa" | "ps" | "sd" | "ks" => ScriptGroup::Arabic,
        "he" | "yi" => ScriptGroup::Hebrew,
        "dv" => ScriptGroup::Thaana,
        "bo" => ScriptGroup::Tibetan,
        "sat" => ScriptGroup::OlChiki,
        "mni" => ScriptGroup::MeeteiMayek,
        "th" => ScriptGroup::Thai,
        "lo" => ScriptGroup::Lao,
        "km" => ScriptGroup::Khmer,
        "my" => ScriptGroup::Myanmar,
        "am" => ScriptGroup::Ethiopic,
        "hy" => ScriptGroup::Armenian,
        "ka" => ScriptGroup::Georgian,
        "zh" => ScriptGroup::CjkSc,
        "zh-Hant" => ScriptGroup::CjkTc,
        "ja" => ScriptGroup::CjkJp,
        "ko" => ScriptGroup::CjkKr,
        "vi" | "tr" | "az" | "tk" | "ro" | "pl" | "cs" | "sk" | "hu" | "fi" | "et" | "lv"
        | "lt" | "mt" | "sq" | "hr" | "bs" | "sl" | "ga" | "cy" | "eu" | "ca" | "gl" | "is"
        | "sv" | "no" | "da" | "nl" | "de" | "pt" | "es" | "fr" | "it" | "af" | "sw" | "ha"
        | "yo" | "ig" | "zu" | "xh" | "so" | "rw" | "mg" | "ht" | "qu" | "gn" | "fil" | "id"
        | "ms" | "lus" | "kha" | "uz" => ScriptGroup::LatinExt,
        "ru" | "uk" | "bg" | "sr" | "mk" | "be" | "kk" | "ky" | "tg" | "mn" => {
            ScriptGroup::Cyrillic
        }
        "el" => ScriptGroup::Greek,
        _ => ScriptGroup::Latin,
    }
}

pub fn lang_from_hash(hash: &str) -> Option<&'static str> {
    for part in hash.trim_start_matches('#').split('&') {
        let part = part.trim();
        if let Some(raw) = part.strip_prefix("l=") {
            let raw = raw.split('&').next().unwrap_or(raw);
            let decoded = urlencoding_decode(raw);
            if let Some(lang) = language_by_code(&decoded) {
                return Some(lang.code);
            }
        }
    }
    None
}

fn urlencoding_decode(s: &str) -> String {
    // Enough for language codes (ASCII / %2D).
    let mut out = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                out.push((a * 16 + b) as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(target_arch = "wasm32")]
pub fn pack_web_path(table: &str) -> String {
    format!("./i18n/{table}.tsv")
}

#[derive(Default)]
pub struct SiteLang {
    pub wanted: String,
    pub last_hash_lang: Option<String>,
    packs: HashMap<String, HashMap<String, String>>,
    #[cfg(target_arch = "wasm32")]
    pending: Option<(LiveId, String)>,
    /// Each restyled Markdown's own faces (draw_text, normal, bold, italic,
    /// bold italic), put back when the page returns to a Plex script.
    md_fonts: HashMap<WidgetUid, [FontFamily; 5]>,
}

impl SiteLang {
    pub fn want(&mut self, code: &str) -> Option<String> {
        self.wanted = code.to_string();
        let table = table_language(code);
        if table == "en" {
            self.packs
                .entry("en".into())
                .or_insert_with(HashMap::new);
            return None;
        }
        if self.packs.contains_key(table) {
            return None;
        }
        Some(table.to_string())
    }

    pub fn has_pack(&self, code: &str) -> bool {
        let table = table_language(code);
        table == "en" || self.packs.contains_key(table)
    }

    pub fn insert_pack(&mut self, table: &str, text: &str) {
        let mut map = HashMap::new();
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('\t') {
                map.insert(k.to_string(), v.to_string());
            }
        }
        self.packs.insert(table.to_string(), map);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn set_pending(&mut self, id: LiveId, table: String) {
        self.pending = Some((id, table));
    }

    #[cfg(target_arch = "wasm32")]
    pub fn take_response(&mut self, request_id: LiveId, body: Option<&[u8]>) -> bool {
        let Some((id, table)) = self.pending.take() else {
            return false;
        };
        if id != request_id {
            self.pending = Some((id, table));
            return false;
        }
        if let Some(bytes) = body {
            if let Ok(text) = std::str::from_utf8(bytes) {
                self.insert_pack(&table, text);
                return true;
            }
        }
        false
    }

    /// Put Markdown `w` on `fonts` (None: back on its own faces). `bold_face`
    /// is for copy whose normal face is the bold one (headlines, eyebrows).
    pub fn style_markdown(&mut self, w: &WidgetRef, fonts: Option<&ScriptFonts>, bold_face: bool) {
        let uid = w.widget_uid();
        if fonts.is_none() && !self.md_fonts.contains_key(&uid) {
            return; // never restyled: already on its own faces
        }
        let Some(mut md) = w.borrow_mut::<Markdown>() else {
            return;
        };
        let own = self.md_fonts.entry(uid).or_insert_with(|| {
            [
                md.draw_text.text_style.font_family.clone(),
                md.text_style_normal.font_family.clone(),
                md.text_style_bold.font_family.clone(),
                md.text_style_italic.font_family.clone(),
                md.text_style_bold_italic.font_family.clone(),
            ]
        });
        let [draw, normal, bold, italic, bold_italic] = match fonts {
            None => own.clone(),
            Some(f) => {
                let face = if bold_face { &f.bold } else { &f.regular };
                [face.clone(), face.clone(), f.bold.clone(), face.clone(), f.bold.clone()]
            }
        };
        md.draw_text.text_style.font_family = draw;
        md.text_style_normal.font_family = normal;
        md.text_style_bold.font_family = bold;
        md.text_style_italic.font_family = italic;
        md.text_style_bold_italic.font_family = bold_italic;
    }

    pub fn text(&self, key: &str, english: &str) -> String {
        if self.wanted.is_empty() || self.wanted == "en" {
            return english.to_string();
        }
        let table = table_language(&self.wanted);
        let out = self
            .packs
            .get(table)
            .and_then(|m| m.get(key))
            .cloned()
            .unwrap_or_else(|| english.to_string());
        if is_rtl(&self.wanted) {
            rtl_marks(&isolate_ltr_runs(&out))
        } else {
            out
        }
    }
}

const RLM: char = '\u{200F}';
const LRI: char = '\u{2066}';
const PDI: char = '\u{2069}';

/// Left-to-right isolate for URLs and shell commands inside RTL copy.
fn isolate_ltr_runs(text: &str) -> String {
    const MARKS: [&str; 5] = ["https://", "http://", "./", "~/", "<"];
    let mut out = String::with_capacity(text.len() + 48);
    let mut at = 0;
    let bytes = text.as_bytes();
    while at < bytes.len() {
        let mut next = None;
        for p in MARKS {
            if let Some(i) = text[at..].find(p) {
                let start = at + i;
                next = Some(next.map_or(start, |n: usize| n.min(start)));
            }
        }
        let Some(run_at) = next else {
            out.push_str(&text[at..]);
            break;
        };
        out.push_str(&text[at..run_at]);
        let rest = &text[run_at..];
        let end = rest
            .char_indices()
            .take_while(|(_, c)| !c.is_whitespace() && *c != ')' && *c != '（')
            .map(|(i, c)| i + c.len_utf8())
            .last()
            .unwrap_or(0);
        let run = &rest[..end];
        if run.bytes().any(|b| b.is_ascii_alphanumeric()) {
            out.push(LRI);
            out.push_str(run);
            out.push(PDI);
        } else {
            out.push_str(run);
        }
        at = run_at + end;
    }
    out
}

/// A leading RLM makes a line a right-to-left paragraph: the site's
/// rtl_paragraph_direction Makepad patch (sites/ghalbol/patches/makepad) lays
/// it out from the right, so Latin words and the closing full stop stay where
/// the sentence puts them.
fn rtl_marks(text: &str) -> String {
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
