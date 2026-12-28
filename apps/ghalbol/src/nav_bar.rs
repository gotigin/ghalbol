//! The bar at the bottom of a phone: Chats, Contacts, Invite, Settings, each a sign with its word below.
//!
//! The four share the width of the window and nothing slides sideways. A longer word gets more of the
//! width, and all four words get smaller together when a language still needs more. The test below
//! measures them in every language on the narrowest phone.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    set_type_default() do #(DrawPeer::script_shader(vm)){
        ..mod.draw.DrawQuad
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 7.0)
            sdf.fill(self.face)
            return sdf.result
        }
    }

    mod.widgets.NavBarBase = #(NavBar::register_widget(vm))

    mod.widgets.NavBar = set_type_default() do mod.widgets.NavBarBase{
        width: Fill
        height: Fit
        draw_sign +: { text_style.font_size: 14 }
        draw_word +: { text_style.font_size: 11 }
    }
}

const SIGNS: [&str; 4] = ["\u{f086}", "\u{f500}", "\u{f234}", "\u{f013}"];
const PEERS: usize = SIGNS.len();
/// Free on both sides of a word, inside the box of the selected one.
const BESIDE_WORD: f64 = 3.0;
/// Sizes to try for the words, from the usual one down.
const WORD_SIZES: [f32; 6] = [11.0, 10.5, 10.0, 9.5, 9.0, 8.5];

/// The width of each peer: the same for all, or by what the words need when one needs more than that.
/// None when they do not fit at all.
fn widths(needed: [f64; PEERS], room: f64) -> Option<[f64; PEERS]> {
    let same = room / PEERS as f64;
    if needed.iter().all(|n| *n <= same) {
        return Some([same; PEERS]);
    }
    let spare = room - needed.iter().sum::<f64>();
    (spare >= 0.0).then(|| needed.map(|n| n + spare / PEERS as f64))
}

/// The largest size at which all words fit, with the width of each peer. `widest` measures the widest
/// piece of a word at a size.
fn fit(room: f64, mut widest: impl FnMut(usize, f32) -> f64) -> Option<(f32, [f64; PEERS])> {
    WORD_SIZES.iter().find_map(|size| {
        let needed = std::array::from_fn(|peer| widest(peer, *size) + 2.0 * BESIDE_WORD);
        widths(needed, room).map(|widths| (*size, widths))
    })
}

/// Pieces that a line can end after.
pub(crate) fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == '\u{200b}').filter(|piece| !piece.is_empty())
}

#[derive(Script, ScriptHook)]
#[repr(C)]
struct DrawPeer {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    face: Vec4f,
}

#[derive(Clone, Copy, Debug, Default)]
pub enum NavBarAction {
    #[default]
    None,
    Chosen(usize),
}

#[derive(Script, ScriptHook, Widget)]
pub struct NavBar {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawPeer,
    #[live]
    draw_sign: DrawText,
    #[live]
    draw_word: DrawText,
    #[rust]
    words: [String; PEERS],
    /// The width of each peer as last drawn.
    #[rust]
    laid_out: [f64; PEERS],
    #[rust]
    selected: usize,
    /// The peer under the pointer, and whether it is pressed.
    #[rust]
    under: Option<(usize, bool)>,
    #[rust]
    area: Area,
    #[live(true)]
    #[visible]
    visible: bool,
}

impl NavBar {
    fn touch(&mut self, cx: &mut Cx, under: Option<(usize, bool)>) {
        if self.under != under {
            self.under = under;
            self.redraw(cx);
        }
    }

    fn peer_at(&self, cx: &Cx, x: f64) -> usize {
        let bar = self.area.rect(cx);
        let mut end = bar.pos.x;
        for (peer, width) in self.laid_out.iter().enumerate() {
            end += width;
            if x < end {
                return peer;
            }
        }
        PEERS - 1
    }

    fn lay_out(&mut self, cx: &mut Cx2d, room: f64) -> f32 {
        let (words, draw) = (&self.words, &mut self.draw_word);
        let fitted = fit(room, |peer, size| {
            draw.text_style.font_size = size;
            pieces(&words[peer])
                .map(|piece| draw.layout(cx, 0.0, 0.0, None, false, Align::default(), piece).size_in_lpxs.width as f64)
                .fold(0.0, f64::max)
        });
        let (size, widths) = fitted.unwrap_or((WORD_SIZES[WORD_SIZES.len() - 1], [room / PEERS as f64; PEERS]));
        self.laid_out = widths;
        size
    }
}

impl Widget for NavBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                let peer = self.peer_at(cx, fe.abs.x);
                self.touch(cx, Some((peer, true)));
            }
            Hit::FingerUp(fe) => {
                let peer = self.peer_at(cx, fe.abs.x);
                // Like a button: the finger has to leave where it came down.
                if fe.is_over && fe.is_primary_hit() && self.under == Some((peer, true)) {
                    cx.widget_action(self.uid, NavBarAction::Chosen(peer));
                }
                self.touch(cx, None);
            }
            Hit::FingerHoverIn(fe) | Hit::FingerHoverOver(fe) => {
                cx.set_cursor(MouseCursor::Hand);
                let peer = self.peer_at(cx, fe.abs.x);
                self.touch(cx, Some((peer, false)));
            }
            Hit::FingerHoverOut(_) => self.touch(cx, None),
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.visible {
            return DrawStep::done();
        }
        cx.begin_turtle(walk, Layout { flow: Flow::right(), ..self.layout });
        let room = cx.turtle().inner_rect().size.x;
        self.draw_word.text_style.font_size = self.lay_out(cx, room);
        let several_rows = self.words.iter().any(|word| pieces(word).nth(1).is_some());
        for peer in 0..PEERS {
            let chosen = self.selected == peer;
            let (face, ink) = match self.under {
                _ if chosen => (crate::look::color("brand"), vec4(1.0, 1.0, 1.0, 1.0)),
                Some((under, pressed)) if under == peer => {
                    (crate::look::color(if pressed { "down" } else { "hover" }), crate::look::color("ink"))
                }
                _ => (vec4(0.0, 0.0, 0.0, 0.0), crate::look::color("soft")),
            };
            self.draw_bg.face = face;
            self.draw_sign.color = ink;
            self.draw_word.color = ink;
            let column = Layout {
                flow: Flow::Down,
                spacing: 4.0,
                align: Align { x: 0.5, y: 0.0 },
                padding: Inset { left: 0.0, right: 0.0, top: 9.0, bottom: 7.0 },
                ..Layout::default()
            };
            // With one word on two rows all boxes have room for two, so that they are equally high.
            let height = if several_rows { Size::Fixed(74.0) } else { Size::Fixed(58.0) };
            self.draw_bg.begin(cx, Walk::new(Size::Fixed(self.laid_out[peer]), height), column);
            self.draw_sign.draw_walk(cx, Walk::fit(), Align::default(), SIGNS[peer]);
            cx.begin_turtle(
                Walk::new(Size::fill(), Size::fit()),
                Layout { flow: Flow::right_wrap(), ..Layout::default() },
            );
            let fill = Walk::new(Size::fill(), Size::fit());
            self.draw_word.draw_walk(cx, fill, Align { x: 0.5, y: 0.0 }, &self.words[peer]);
            cx.end_turtle();
            self.draw_bg.end(cx);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl NavBarRef {
    pub fn chosen(&self, actions: &Actions) -> Option<usize> {
        match actions.find_widget_action(self.widget_uid()).cast::<NavBarAction>() {
            NavBarAction::Chosen(peer) => Some(peer),
            NavBarAction::None => None,
        }
    }

    /// How wide `text` is on one line, for words that stand elsewhere (`rail.rs`).
    pub fn word_width(&self, cx: &mut Cx, text: &str, size: f32) -> f64 {
        self.borrow_mut().map_or(0.0, |mut inner| {
            inner.draw_word.text_style.font_size = size;
            f64::from(inner.draw_word.layout(cx, 0.0, 0.0, None, false, Align::default(), text).size_in_lpxs.width)
        })
    }

    pub fn set_words(&self, cx: &mut Cx, words: [String; PEERS]) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.words = words;
            inner.redraw(cx);
        }
    }

    pub fn select(&self, cx: &mut Cx, peer: usize) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.selected = peer;
            inner.redraw(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word_room::{Ruler, NARROWEST};

    #[test]
    fn the_words_fit_the_narrowest_phone_in_every_language() {
        let mut ruler = Ruler::new();
        for code in ghalbol_core::i18n::pack_codes() {
            let words = ["chats", "contacts", "invite", "settings"].map(|key| ghalbol_core::i18n::t(code, key));
            // The bar has 2 free at each side of the window.
            let fitted = fit(NARROWEST as f64 - 4.0, |peer, size| ruler.widest_word(&words[peer], size) as f64);
            let (size, widths) = fitted.unwrap_or_else(|| panic!("{code}: {words:?} do not fit"));
            for (word, width) in words.iter().zip(widths) {
                let rows = ruler.rows(word, size, (width - 2.0 * BESIDE_WORD) as f32);
                assert!(rows <= 2, "{code}: {word} needs {rows} rows");
            }
        }
    }

    #[test]
    fn a_long_word_gets_more_of_the_width() {
        assert_eq!(widths([70.0, 60.0, 50.0, 40.0], 320.0), Some([80.0; 4]));
        assert_eq!(widths([100.0, 60.0, 50.0, 40.0], 290.0), Some([110.0, 70.0, 60.0, 50.0]));
        assert_eq!(widths([100.0; 4], 320.0), None);
    }
}
