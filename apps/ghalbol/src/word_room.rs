//! Measures the words of every language with the app's own fonts, so that a text too wide for its
//! place on the narrowest phone fails a test instead of being cut off on somebody's screen.

use ghalbol_core::i18n;
use makepad_widgets::makepad_draw::text::{
    font::FontId,
    font_family::FontFamilyId,
    layouter::{BorrowedLayoutParams, LayoutOptions, Layouter, Settings, Style},
    loader::{FontDefinition, FontFamilyDefinition},
};
use std::path::PathBuf;

/// The narrowest phone that Android's own guidelines name.
pub const NARROWEST: f32 = 320.0;

pub struct Ruler {
    layouter: Layouter,
    family: FontFamilyId,
}

fn font_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/fonts")
}

impl Ruler {
    pub fn new() -> Self {
        let mut names: Vec<String> = std::fs::read_dir(font_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".ttf"))
            .collect();
        // Latin first, as in `WorldFonts`: it decides for the letters that several fonts have.
        names.sort_by_key(|name| (name != "NotoSans-Regular.ttf", name.clone()));
        let mut layouter = Layouter::new(Settings::default());
        let mut font_ids = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let id = FontId::from(index as u64 + 1);
            let data = std::fs::read(font_dir().join(name)).unwrap();
            layouter.define_font(
                id,
                FontDefinition {
                    data: makepad_widgets::makepad_draw::text::loader::FontData::from_vec(data),
                    index: 0,
                    ascender_fudge_in_ems: 0.0,
                    descender_fudge_in_ems: 0.0,
                    weight: Some(400.0),
                    variations: Vec::new(),
                },
            );
            font_ids.push(id);
        }
        let family = FontFamilyId::from(1);
        let expected_member_count = font_ids.len();
        layouter.define_font_family(family, FontFamilyDefinition { font_ids, expected_member_count, diagnostics: Default::default() });
        Self { layouter, family }
    }

    /// How wide `text` is on one line.
    pub fn width(&mut self, text: &str, size: f32) -> f32 {
        // The Chinese font is Makepad's and not in this folder: every sign of it is a square.
        let wide = text.chars().filter(|c| is_square(*c)).count() as f32;
        let rest: String = text.chars().filter(|c| !is_square(*c)).collect();
        let params = BorrowedLayoutParams {
            text: &rest,
            style: Style { font_family_id: self.family, font_size_in_pts: size, color: None },
            options: LayoutOptions { wrap: false, ..LayoutOptions::default() },
        };
        self.layouter.get_or_layout(params).size_in_lpxs.width + wide * size * 96.0 / 72.0
    }

    /// The widest piece that cannot be broken onto another line.
    pub fn widest_word(&mut self, text: &str, size: f32) -> f32 {
        crate::nav_bar::pieces(text)
            .map(|word| {
                let longest = if word.chars().any(is_square) { &word[..word.chars().next().unwrap().len_utf8()] } else { word };
                self.width(longest, size)
            })
            .fold(0.0, f32::max)
    }

    /// How many rows `text` takes in this width.
    pub fn rows(&mut self, text: &str, size: f32, width: f32) -> usize {
        let space = self.width(" ", size);
        let (mut rows, mut used) = (1, 0.0);
        for piece in crate::nav_bar::pieces(text) {
            let piece = self.width(piece, size);
            if used > 0.0 && used + space + piece > width {
                rows += 1;
                used = piece;
            } else {
                used += if used > 0.0 { space + piece } else { piece };
            }
        }
        rows
    }
}

fn is_square(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}')
}

/// Every language of the app with its text for `key`.
pub fn in_all_languages(key: &str) -> Vec<(&'static str, String)> {
    i18n::pack_codes().map(|code| (code, i18n::t(code, key))).collect()
}


/// The smallest size of a hint on one row, and the size of one on several rows, as shares of the
/// usual size. The same numbers are in `patches/makepad/field_hint_fits.rs.patch`.
const SMALLEST: f32 = 0.65;
const IN_ROWS: f32 = 0.8;
const HINT: f32 = 15.0;

/// `room` is what is free for the words inside the field on the narrowest phone.
fn check_hints(keys: &[&str], room: f32, most_rows: usize) {
    let mut ruler = Ruler::new();
    let mut wrong = Vec::new();
    for key in keys {
        for (code, hint) in in_all_languages(key) {
            if ruler.width(&hint, HINT * SMALLEST) <= room {
                continue;
            }
            let size = HINT * IN_ROWS;
            if ruler.widest_word(&hint, size) > room || ruler.rows(&hint, size, room) > most_rows {
                wrong.push(format!("{code}: {key}: {hint}"));
            }
        }
    }
    assert!(wrong.is_empty(), "too long for {room}:\n{}", wrong.join("\n"));
}

#[test]
fn hints_fit_their_fields_in_every_language() {
    // A page leaves 24 free at each side, a field 16; beside a password is a sign of 44 with a gap of 8.
    let field = NARROWEST - 2.0 * 24.0 - 2.0 * 16.0;
    check_hints(
        &["invitation_link", "display_name", "custom_status", "search_chats", "your_name_optional", "new_category"],
        // Settings leaves 32.
        field - 16.0,
        2,
    );
    let beside_sign = field - 8.0 - 44.0;
    check_hints(
        &["password_hint", "new_password", "current_password", "confirm_new_password", "private_key_hex"],
        beside_sign,
        2,
    );
    // The field of a chat, between two signs on the left and two on the right.
    check_hints(&["message"], 94.0, 1);
}
