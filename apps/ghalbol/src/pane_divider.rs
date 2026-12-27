//! The bar between the chat list and the open room: drag it to share out the width.

use ghalbol_core::host;
use makepad_widgets::makepad_platform::event::{HitOptions, TouchState};
use makepad_widgets::*;

use crate::App;

/// Width of the bar. The window tree reads it from here.
pub(crate) const DIVIDER_W: f64 = 12.0;

/// How far beside the bar a finger still takes hold of it. Less towards the room, whose buttons
/// begin close to the bar.
const TOUCH_LIST_SIDE: f64 = 14.0;
const TOUCH_ROOM_SIDE: f64 = 8.0;

/// The list stays wide enough for an avatar, a name, the unread count and the search hint.
const LIST_MIN: f64 = 240.0;
/// The room stays wide enough to read and write in. On the narrowest split windows the list's
/// least width comes first and leaves it a little less.
const ROOM_MIN: f64 = 320.0;

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look

    mod.widgets.PaneDividerBase = #(PaneDivider::register_widget(vm))

    mod.widgets.PaneDivider = set_type_default() do mod.widgets.PaneDividerBase{
        width: #(DIVIDER_W)
        height: Fill
        draw_bg +: {
            lit: instance(0.0)
            color: uniform(look.divider)
            grip: uniform(look.grip)
            grip_lit: uniform(#0183FB)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.clear(self.color)
                sdf.box(self.rect_size.x * 0.5 - 2.0, self.rect_size.y * 0.5 - 22.0, 4.0, 44.0, 2.0)
                return sdf.fill(mix(self.grip, self.grip_lit, self.lit))
            }
        }
    }
}

/// What the pointer does with the bar.
enum Drag {
    None,
    Start,
    /// Distance from where the drag began.
    By(f64),
    End { double_tap: bool },
}

#[derive(Script, ScriptHook, Widget)]
pub struct PaneDivider {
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
    draw_bg: DrawQuad,
    #[rust]
    lit: bool,
    #[live(true)]
    #[visible]
    visible: bool,
}

impl PaneDivider {
    fn light(&mut self, cx: &mut Cx, lit: bool) {
        if self.lit != lit {
            self.lit = lit;
            self.redraw(cx);
        }
    }

    fn drag(&mut self, cx: &mut Cx, event: &Event) -> Drag {
        let touch = Inset { left: TOUCH_LIST_SIDE, right: TOUCH_ROOM_SIDE, top: 0.0, bottom: 0.0 };
        let options = HitOptions::new().with_touch_margin(touch);
        match event.hits_with_options(cx, self.draw_bg.area(), options) {
            Hit::FingerHoverIn(_) => {
                cx.set_cursor(MouseCursor::ColResize);
                self.light(cx, true);
            }
            Hit::FingerHoverOut(_) => self.light(cx, false),
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                cx.set_cursor(MouseCursor::ColResize);
                self.light(cx, true);
                return Drag::Start;
            }
            Hit::FingerMove(fe) => return Drag::By(fe.abs.x - fe.abs_start.x),
            Hit::FingerUp(fe) => {
                self.light(cx, fe.is_over && fe.device.has_hovers());
                return Drag::End { double_tap: fe.was_tap() && fe.tap_count == 2 };
            }
            _ => {}
        }
        Drag::None
    }
}

impl Widget for PaneDivider {
    // `App::divider_pointer` hands it the pointer, before the list and the room see it.
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.visible {
            let lit = if self.lit { 1.0 } else { 0.0 };
            self.draw_bg.draw_vars.set_dyn_instance(cx, id!(lit), &[lit]);
            self.draw_bg.draw_walk(cx, walk);
        }
        DrawStep::done()
    }
}

/// Least and greatest width of the list when list and room share `both`. Even at its
/// greatest, with the bar added, the list is clearly narrower than the room.
fn list_limits(both: f64) -> (f64, f64) {
    let min = (both * 0.25).clamp(LIST_MIN, 300.0);
    (min, (both * 0.45).min(both - ROOM_MIN).max(min))
}

/// Width of the list beside an open room: the `chosen` one as far as it fits this window, else
/// one that leaves the room more than half of the window, side rail and list taken together.
pub(crate) fn list_width(window_w: f64, rail: f64, chosen: Option<f64>) -> f64 {
    let (min, max) = list_limits(window_w - rail - DIVIDER_W);
    let wish = chosen.unwrap_or_else(|| (window_w * 0.47 - rail).min(400.0));
    wish.clamp(min, max).round()
}

impl App {
    fn divider_on_screen(&self, cx: &mut Cx) -> bool {
        // A hidden view keeps the area it was last drawn with.
        self.open_photo.is_empty()
            && [ids!(hub_view), ids!(chats_pane), ids!(chat_divider)]
                .into_iter()
                .all(|id| self.ui.widget(cx, id).visible())
    }

    /// Drag the bar between list and room. True when the bar has the pointer, so that nothing
    /// under or beside it may see `event`.
    pub(crate) fn divider_pointer(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let start = match event {
            Event::MouseDown(e) => Some(e.abs),
            Event::TouchUpdate(e) => {
                e.touches.iter().find(|t| matches!(t.state, TouchState::Start)).map(|t| t.abs)
            }
            Event::MouseMove(_) | Event::MouseUp(_) | Event::MouseLeave(_) => None,
            Event::LongPress(_) => return self.divider_from.is_some(),
            _ => return false,
        };
        if !self.divider_on_screen(cx) {
            self.divider_from = None;
            return false;
        }
        if self.divider_from.is_none() {
            // A second finger does not take the bar, and a call window lies over it.
            let second = matches!(event, Event::TouchUpdate(e) if e.touches.len() > 1);
            if second || start.is_some_and(|at| self.call_holds_pointer(cx, at)) {
                return false;
            }
        }
        let widget = self.ui.widget(cx, ids!(chat_divider));
        let Some(drag) = widget.borrow_mut::<PaneDivider>().map(|mut bar| bar.drag(cx, event)) else {
            return false;
        };
        match (drag, self.divider_from) {
            (Drag::Start, _) => {
                self.divider_from = Some(self.list_w);
                true
            }
            (Drag::By(by), Some(from)) => {
                // A mere tap sets nothing.
                if by != 0.0 {
                    self.set_list_width(cx, Some(from + by));
                }
                true
            }
            (Drag::End { double_tap }, Some(_)) => {
                self.divider_from = None;
                if double_tap {
                    self.set_list_width(cx, None);
                }
                if self.chosen_list_w != host::chat_list_width(&self.namespace) {
                    // What is on the screen, not how far past the limit the pointer went.
                    self.chosen_list_w = self.chosen_list_w.map(|_| self.list_w);
                    if let Err(err) = host::set_chat_list_width(&self.namespace, self.chosen_list_w) {
                        log!("chat list width not saved: {err}");
                    }
                }
                true
            }
            (_, from) => from.is_some(),
        }
    }

    fn set_list_width(&mut self, cx: &mut Cx, chosen: Option<f64>) {
        self.chosen_list_w = chosen;
        self.keep_chat_while_resizing(cx);
        self.apply_shell_layout(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rail(window_w: f64) -> f64 {
        if window_w >= 1100.0 { 220.0 } else { 176.0 }
    }

    #[test]
    fn neither_side_gets_too_small_on_any_window() {
        for window_w in (720..4000).map(f64::from) {
            let rail = rail(window_w);
            for chosen in [None, Some(-50.0), Some(0.0), Some(333.0), Some(9000.0)] {
                let list = list_width(window_w, rail, chosen);
                let room = window_w - rail - DIVIDER_W - list;
                assert!(list >= LIST_MIN, "{window_w} {chosen:?}: list {list}");
                assert!(room >= 290.0, "{window_w} {chosen:?}: room {room}");
                assert!(room >= (list + DIVIDER_W) * 1.15, "{window_w} {chosen:?}: {list} beside {room}");
            }
        }
    }

    #[test]
    fn the_room_starts_wider_than_rail_and_list_together() {
        for window_w in (960..4000).map(f64::from) {
            let left = rail(window_w) + list_width(window_w, rail(window_w), None);
            assert!(window_w - DIVIDER_W - left > left, "{window_w}: {left}");
        }
    }

    #[test]
    fn a_chosen_width_comes_back_after_a_small_window() {
        assert_eq!(list_width(1280.0, 220.0, Some(440.0)), 440.0);
        assert!(list_width(800.0, 176.0, Some(440.0)) < 440.0);
        assert_eq!(list_width(1280.0, 220.0, Some(440.0)), 440.0);
    }
}
