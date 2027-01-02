//! Where the open chat stands: at its newest message, or at the one being read.
use ghalbol_core::host;
use makepad_widgets::makepad_platform::event::TouchState;
use makepad_widgets::*;

use crate::App;

/// Frames without a change after which the chat counts as laid out.
const STILL_FRAMES: u8 = 6;
/// The same for a photo that got its real size: that is known at once, and the chat may be coasting.
const PHOTO_FRAMES: u8 = 2;
/// Give up after this many: something in the chat keeps changing its height.
const MOST_FRAMES: u16 = 300;
/// Messages loaded at a time, and at most: the chat is drawn whole. Beyond that the part of the
/// chat that is loaded moves along.
const PAGE: usize = 50;
const MOST_ROWS: usize = 500;

/// Waits until the chat is laid out. Texts and photos get their heights over several frames, and
/// `set_scroll_pos` clamps to the height drawn last.
pub(crate) struct Settle {
    height: f64,
    still: u8,
    /// Frames without a change that are enough.
    enough: u8,
    left: u16,
}

impl Settle {
    fn new(enough: u8) -> Self {
        Self { height: 0.0, still: 0, enough, left: MOST_FRAMES }
    }

    /// One more frame, with the chat this high (0 when it is not drawn). True once it is done.
    fn done(&mut self, height: f64) -> bool {
        let same = height > 0.0 && (height - self.height).abs() < 0.5;
        self.still = if same { self.still + 1 } else { 0 };
        self.height = height;
        self.left = self.left.saturating_sub(1);
        self.still >= self.enough || self.left == 0
    }
}

/// A message and how far below the top of the chat it stands.
pub(crate) struct Place {
    id: String,
    y: f64,
}

/// The chat when it last stood at its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AtEnd {
    /// Height of the part in sight.
    seen: f64,
    /// Height of all its messages.
    whole: f64,
}

/// What `chat_end` becomes after a drawing, and whether the chat has to go back to its end. `now`
/// is the chat as drawn, and how far below the part in sight it ends. When neither height changed,
/// the person scrolled away from the end, and the chat stays where they put it.
fn end_kept(was: Option<AtEnd>, now: Option<(AtEnd, f64)>) -> (Option<AtEnd>, bool) {
    let Some((now, below)) = now else {
        return (None, false);
    };
    let room_changed = was.is_some_and(|was| (now.seen - was.seen).abs() > 0.5);
    let grew_past_the_end = below > 0.5 && was.is_some_and(|was| now.whole - was.whole > 0.5);
    let go_there = room_changed || grew_past_the_end;
    ((go_there || below <= 0.5).then_some(now), go_there)
}

impl App {
    /// True when the last rendered chat row sits within ~140 px of the visible
    /// bottom of `chat_log` (Flutter `_stickToBottomThreshold`), or nothing is drawn yet.
    pub(crate) fn chat_log_near_bottom(&self, cx: &mut Cx) -> bool {
        if self.chat_is_covered() {
            return self.photo_place.is_none();
        }
        if self.window_end.is_some() {
            return false;
        }
        self.chat_end_below(cx).is_none_or(|(_, below)| below <= 140.0)
    }

    /// The height of the visible chat, and how far below it the newest message ends. `None`
    /// while nothing is drawn.
    fn chat_end_below(&self, cx: &mut Cx) -> Option<(f64, f64)> {
        let log = self.ui.view(cx, ids!(chat_log));
        let seen = log.area().rect(cx);
        let last = log.borrow()?.children.last()?.1.area().rect(cx);
        let below = last.pos.y + last.size.y - seen.pos.y - seen.size.y;
        (seen.size.y > 0.0 && last.size.y > 0.0).then_some((seen.size.y, below))
    }

    /// A chat that stood at its end stays there when it gets less room, or more: something is
    /// pinned above it, an answer begins below it, the device is turned. A file that grows after
    /// it was drawn does the same. Runs after a drawing.
    pub(crate) fn stay_at_end(&mut self, cx: &mut Cx) {
        // The options of a message take room for a moment and show that message.
        if !self.message_menu.is_empty()
            || self.reveal.is_some()
            || self.pin.is_some()
            || self.held.is_some()
            || self.chat_is_covered()
        {
            return;
        }
        if self.window_end.is_some() {
            self.chat_end = None;
            return;
        }
        let now = self.chat_end_below(cx).map(|(seen, below)| (AtEnd { seen, whole: self.chat_height(cx) }, below));
        let (at_end, go_there) = end_kept(self.chat_end, now);
        self.chat_end = at_end;
        if go_there {
            self.pin_chat_bottom(cx);
        }
    }

    /// Bring the newest message into sight and keep it there until the chat is laid out.
    pub(crate) fn pin_chat_bottom(&mut self, cx: &mut Cx) {
        self.held = None;
        self.pin = Some(Settle::new(STILL_FRAMES));
        self.scroll_to_end(cx);
        let _ = cx.new_next_frame();
    }

    fn scroll_to_end(&self, cx: &mut Cx) {
        let log = self.ui.view(cx, ids!(chat_log));
        log.set_scroll_pos(cx, dvec2(0.0, 1.0e9));
        // Without a new drawing the height would look settled.
        log.redraw(cx);
    }

    fn chat_height(&self, cx: &mut Cx) -> f64 {
        let log = self.ui.view(cx, ids!(chat_log));
        let Some(inner) = log.borrow() else {
            return 0.0;
        };
        let (Some((_, first)), Some((_, last))) = (inner.children.first(), inner.children.last()) else {
            return 0.0;
        };
        let (first, last) = (first.area().rect(cx), last.area().rect(cx));
        if last.size.y <= 0.0 { 0.0 } else { last.pos.y + last.size.y - first.pos.y }
    }

    /// The topmost message that begins in sight, or the one that fills the view. One that is cut off
    /// at the top may be a photo that still grows.
    pub(crate) fn chat_place(&self, cx: &mut Cx) -> Option<Place> {
        let log = self.ui.view(cx, ids!(chat_log)).area().rect(cx);
        let mut cut_off = None;
        for row in 0..self.chat_rows.len() {
            let id = self.chat_rows[row].id();
            let Some(rect) = self.row_rect(cx, row).filter(|_| !id.is_empty()) else {
                continue;
            };
            let place = Place { id: id.to_string(), y: rect.pos.y - log.pos.y };
            if place.y >= log.size.y {
                break;
            }
            if place.y >= 0.0 {
                return Some(place);
            }
            if place.y + rect.size.y > 0.0 {
                cut_off = Some(place);
            }
        }
        cut_off
    }

    /// Photos are about to get their real size; what is being read stays where it is.
    pub(crate) fn keep_place_for_photos(&mut self, cx: &mut Cx) {
        if let Some((place, _)) = self.held.take() {
            self.keep_place(cx, place);
        } else if let Some(place) = self.chat_place(cx) {
            self.keep_place(cx, place);
            self.held = self.held.take().map(|(place, _)| (place, Settle::new(PHOTO_FRAMES)));
        }
    }

    /// Keep `place` where it is while the chat around it changes.
    pub(crate) fn keep_place(&mut self, cx: &mut Cx, place: Place) {
        self.pin = None;
        self.held = Some((place, Settle::new(STILL_FRAMES)));
        self.ui.view(cx, ids!(chat_log)).redraw(cx);
        let _ = cx.new_next_frame();
    }

    /// The room is about to change its width or its language, and with it the height of every message.
    pub(crate) fn keep_chat_while_resizing(&mut self, cx: &mut Cx) {
        if let Some(place) = self.held.take().map(|(place, _)| place) {
            self.keep_place(cx, place);
        } else if self.pin.is_some() || self.chat_log_near_bottom(cx) {
            self.pin_chat_bottom(cx);
        } else if let Some(place) = self.chat_place(cx) {
            self.keep_place(cx, place);
        }
    }

    pub(crate) fn settle_chat(&mut self, cx: &mut Cx) {
        // A chat that is not drawn, under a page or another tab, would look settled: it goes on in
        // `set_screen` and `set_hub_tab`.
        if self.hub_tab != 0 || !self.ui.widget(cx, ids!(hub_view)).visible() {
            return;
        }
        let height = if self.pin.is_some() || self.held.is_some() { self.chat_height(cx) } else { 0.0 };
        if let Some(mut pin) = self.pin.take() {
            self.scroll_to_end(cx);
            if !pin.done(height) {
                self.pin = Some(pin);
                let _ = cx.new_next_frame();
            }
        }
        if let Some((place, mut settle)) = self.held.take() {
            let top = self.ui.view(cx, ids!(chat_log)).area().rect(cx).pos.y;
            if let Some(rect) = self.message_row(&place.id).and_then(|row| self.row_rect(cx, row)) {
                let by = rect.pos.y - top - place.y;
                if by.abs() > 0.5 {
                    self.scroll_chat_by(cx, by);
                }
            }
            if !settle.done(height) {
                self.held = Some((place, settle));
                self.ui.view(cx, ids!(chat_log)).redraw(cx);
                let _ = cx.new_next_frame();
            }
        }
    }

    /// Whoever takes hold of the chat decides where it stands.
    pub(crate) fn chat_taken_hold_of(&mut self, cx: &mut Cx, event: &Event) {
        let at = match event {
            Event::TouchUpdate(e) => {
                let touched = e.touches.iter().any(|t| !matches!(t.state, TouchState::Stop));
                if std::mem::replace(&mut self.chat_touched, touched) && !touched {
                    // Photos that came in under the finger.
                    self.show_decoded_photos(cx);
                }
                e.touches.iter().find(|t| matches!(t.state, TouchState::Start)).map(|t| t.abs)
            }
            Event::MouseDown(e) => Some(e.abs),
            Event::Scroll(e) => Some(e.abs),
            _ => None,
        };
        if (self.pin.is_some() || self.held.is_some()) && at.is_some_and(|at| self.in_chat_log(cx, at)) {
            self.pin = None;
            self.held = None;
            // What the chat grew by until now is no reason to go back to its end.
            self.chat_end = None;
        }
    }

    /// The button over the chat that goes to its newest message, with the number of messages
    /// that arrived since the person scrolled up.
    pub(crate) fn sync_newest_button(&mut self, cx: &mut Cx) {
        let away = !self.open_peer.is_empty()
            && self.pin.is_none()
            && !self.chat_rows.is_empty()
            && !self.chat_log_near_bottom(cx);
        if !away {
            self.unseen = 0;
        }
        let shown = away.then_some(self.unseen);
        if shown == self.newest_button {
            return;
        }
        self.newest_button = shown;
        if let Some(unseen) = shown {
            let text = if unseen > 0 { format!("\u{f078}  {unseen}") } else { "\u{f078}".into() };
            self.ui.button(cx, ids!(newest_button)).set_text(cx, &text);
        }
        self.ui.widget(cx, ids!(newest_button)).set_visible(cx, away);
        self.ui.view(cx, ids!(chat_area)).redraw(cx);
    }

    /// Go to the newest message, also from a part of the chat that ends before it.
    pub(crate) fn show_newest(&mut self, cx: &mut Cx) {
        if self.window_end.take().is_some() {
            self.window_limit = 0;
            self.refresh_transcript(cx);
        }
        self.unseen = 0;
        self.pin_chat_bottom(cx);
    }

    /// Load the next messages once the person has scrolled to the first or the last one.
    pub(crate) fn maybe_autoload(&mut self, cx: &mut Cx) {
        // A finger that still drags would put the chat back to where the drag began.
        if !(self.has_more || self.window_end.is_some())
            || self.open_peer.is_empty()
            || self.chat_is_covered()
            || self.chat_touched
            || self.pin.is_some()
            || self.held.is_some()
            || self.reveal.is_some()
        {
            return;
        }
        if self.window_end.is_some() && self.chat_end_below(cx).is_some_and(|(_, below)| below <= 8.0) {
            self.load_newer(cx);
            return;
        }
        let log = self.ui.view(cx, ids!(chat_log));
        let log_rect = log.area().rect(cx);
        // The first child is the status line.
        let first = log.borrow().and_then(|inner| Some(inner.children.get(1)?.1.area().rect(cx)));
        if self.has_more
            && log_rect.size.y > 0.0
            && first.is_some_and(|r| r.size.y > 0.0 && r.pos.y >= log_rect.pos.y - 8.0) {
            self.load_older(cx);
        }
    }

    pub(crate) fn load_older(&mut self, cx: &mut Cx) {
        let place = self.chat_place(cx);
        let limit = self.transcript_limit() + PAGE;
        if limit > MOST_ROWS {
            // The newest ones make room, unless they are the ones being read.
            let end = self.chat_rows.len().saturating_sub(PAGE);
            let reading = place.as_ref().and_then(|p| self.message_row(&p.id));
            if reading.is_none_or(|row| row + PAGE > end) {
                return;
            }
            self.end_window_at(end, 0);
        }
        self.window_limit = limit.min(MOST_ROWS);
        self.refresh_transcript(cx);
        if let Some(place) = place {
            self.keep_place(cx, place);
        }
    }

    fn load_newer(&mut self, cx: &mut Cx) {
        let place = self.chat_place(cx);
        self.end_window_at(self.chat_rows.len(), PAGE);
        self.window_limit = (self.transcript_limit() + PAGE).min(MOST_ROWS);
        self.refresh_transcript(cx);
        if let Some(place) = place {
            self.keep_place(cx, place);
        }
    }

    /// The part of the chat that is loaded next ends `newer` messages after the last of the first
    /// `rows` rows.
    fn end_window_at(&mut self, rows: usize, newer: usize) {
        if let Some(row) = self.chat_rows[..rows].iter().rfind(|r| !r.id().is_empty()) {
            self.window_end = Some(host::WindowEnd { message_id: row.id().to_string(), newer });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_is_laid_out_once_its_height_stays_the_same() {
        let mut settle = Settle::new(STILL_FRAMES);
        // Not drawn yet, then a photo gets its height late.
        for height in [0.0, 0.0, 500.0, 500.0, 500.0, 900.0, 900.0] {
            assert!(!settle.done(height));
        }
        let more = (0..20).position(|_| settle.done(900.0)).unwrap() + 1;
        assert_eq!(more, usize::from(STILL_FRAMES) - 1);
    }

    #[test]
    fn waiting_for_a_restless_chat_ends() {
        let mut settle = Settle::new(STILL_FRAMES);
        assert!((0..=MOST_FRAMES).any(|i| settle.done(100.0 + f64::from(i))));
    }
    #[test]
    fn a_chat_at_its_end_follows_growth_but_not_the_person() {
        let at = |seen, whole| AtEnd { seen, whole };
        let was = Some(at(500.0, 2000.0));
        // Nothing changed.
        assert_eq!(end_kept(was, Some((at(500.0, 2000.0), 0.0))), (was, false));
        // The person scrolls up: only the place changed.
        assert_eq!(end_kept(was, Some((at(500.0, 2000.0), 40.0))), (None, false));
        // Further up, a file that grows moves nothing.
        assert_eq!(end_kept(None, Some((at(500.0, 2060.0), 100.0))), (None, false));
        // A file grew while the chat stood at its end.
        assert_eq!(end_kept(was, Some((at(500.0, 2060.0), 60.0))), (Some(at(500.0, 2060.0)), true));
        // The chat got less room.
        assert_eq!(end_kept(was, Some((at(400.0, 2000.0), 100.0))), (Some(at(400.0, 2000.0)), true));
        // Not drawn.
        assert_eq!(end_kept(was, None), (None, false));
    }
}
