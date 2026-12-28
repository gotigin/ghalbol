//! The words of the side rail: one size for all of them where that works, so that no word breaks
//! inside.

use crate::App;
use crate::nav_bar::{NavBarWidgetRefExt, pieces};
use makepad_widgets::*;

/// What the rail (12 at each side) and `RailTab` (40 for the sign, 6 behind the words) take.
const BESIDE_WORDS: f64 = 2.0 * 12.0 + 40.0 + 6.0;
/// Sizes to try, from the usual one down.
const WORD_SIZES: [f32; 12] = [13.0, 12.5, 12.0, 11.5, 11.0, 10.5, 10.0, 9.5, 9.0, 8.5, 8.0, 7.5];

/// Never a rail of signs alone; a wide window gets a roomier one.
pub(crate) fn width(window_w: f64) -> f64 {
    if window_w >= 1100.0 { 220.0 } else { 176.0 }
}

/// No word pulls the others below this size: a longer one is smaller alone.
const SMALLEST_FOR_ALL: f32 = 11.0;

/// A size for each word. `widest` measures the widest piece of a word at a size.
fn fit<const N: usize>(rail: f64, mut widest: impl FnMut(usize, f32) -> f64) -> [Option<f32>; N] {
    let room = rail - BESIDE_WORDS;
    let own: [_; N] = std::array::from_fn(|word| WORD_SIZES.into_iter().find(|size| widest(word, *size) <= room));
    let all = own.iter().flatten().fold(WORD_SIZES[0], |a, b| a.min(*b)).max(SMALLEST_FOR_ALL);
    own.map(|size| size.map(|size| size.min(all)))
}

const WORDS: [&str; 5] = ["chats", "contacts", "invite", "settings", "lock"];

impl App {
    /// After a change of the language or of the rail's width, and once the declared sizes are back.
    pub(crate) fn fit_rail_words(&self, cx: &mut Cx) {
        let words = WORDS.map(crate::i18n::tr);
        let bar = self.ui.nav_bar(cx, ids!(bottom_nav_bar));
        let sizes: [_; WORDS.len()] = fit(self.rail_w, |word, size| {
            pieces(&words[word]).map(|piece| bar.word_width(cx, piece, size)).fold(0.0, f64::max)
        });
        let tabs: [&[&[LiveId]]; WORDS.len()] = [
            &[ids!(tab_chats), ids!(tab_chats_on)],
            &[ids!(tab_contacts), ids!(tab_contacts_on)],
            &[ids!(tab_invite), ids!(tab_invite_on)],
            &[ids!(tab_settings), ids!(tab_settings_on)],
            &[ids!(lock_button)],
        ];
        for (tabs, size) in tabs.into_iter().zip(sizes) {
            let size = f64::from(size.unwrap_or(WORD_SIZES[WORD_SIZES.len() - 1]));
            for id in tabs {
                let mut tab = self.ui.widget(cx, id);
                script_apply_eval!(cx, tab, { draw_text +: { text_style +: { font_size: #(size) } } });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word_room::Ruler;

    #[test]
    fn no_word_of_the_rail_breaks_inside_in_any_language() {
        let mut ruler = Ruler::new();
        for code in ghalbol_core::i18n::pack_codes() {
            let words = WORDS.map(|key| ghalbol_core::i18n::t(code, key));
            for rail in [width(720.0), width(1920.0)] {
                let sizes: [_; WORDS.len()] = fit(rail, |word, size| f64::from(ruler.widest_word(&words[word], size)));
                for (word, size) in words.iter().zip(sizes) {
                    let size = size.unwrap_or_else(|| panic!("{code}: {word} does not fit {rail}"));
                    let rows = ruler.rows(word, size, (rail - BESIDE_WORDS) as f32);
                    assert!(rows <= 2, "{code}: {word} needs {rows} rows");
                }
            }
        }
    }

    #[test]
    fn one_very_long_word_does_not_make_the_others_tiny() {
        let widths = |wide: [f64; 2]| move |word: usize, size: f32| wide[word] * f64::from(size) / 13.0;
        assert_eq!(fit(176.0, widths([60.0, 100.0])), [Some(13.0); 2]);
        assert_eq!(fit(176.0, widths([60.0, 120.0])), [Some(11.0); 2]);
        assert_eq!(fit(176.0, widths([60.0, 176.0])), [Some(11.0), Some(7.5)]);
    }
}
