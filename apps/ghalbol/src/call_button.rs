//! A round call button: a sign in a circle and its word underneath, pressed as one.

use ghalbol_core::host;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    set_type_default() do #(DrawCallButton::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: uniform(#FFFFFF2E)
        color_on: uniform(#FFFFFF)
        pixel: fn() {
            let r = self.rect_size.x * 0.5
            let away = length(self.pos * self.rect_size - vec2(r, r)) - r
            let edge = clamp(0.0 - away, 0.0, 1.0)
            let face = mix(self.color, self.color_on, self.on)
            let lit = mix(face, vec4(mix(face.xyz, vec3(0.5, 0.5, 0.5), 0.35), max(face.w, 0.35)), self.down)
            let a = lit.w * edge
            return vec4(lit.xyz * a, a)
        }
    }

    mod.widgets.CallButtonBase = #(CallButton::register_widget(vm))

    mod.widgets.CallButton = set_type_default() do mod.widgets.CallButtonBase{
        width: Fill
        height: Fit
        diameter: 56.0
        draw_sign +: { color: #FFFFFF text_style.font_size: 17 }
        draw_word +: {
            color: #FFFFFF
            text_style.font_size: 10
            max_lines: 2
            text_overflow: Ellipsis
        }
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
struct DrawCallButton {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    on: f32,
    #[live]
    down: f32,
}

/// A swipe of an incoming call's button counts from here on, in any direction, as on Android's call
/// page (`GhalbolCallSwipe.java`).
const SWIPE_FAR: f64 = 64.0;
/// Below this a finger only trembles, and the button keeps still.
const SWIPE_STILL: f64 = 8.0;

/// `on_button`: the finger left the glass where the button stands when nobody pulls it. `taken`:
/// Android took it over for a gesture of its own, which answers no call.
fn counts_as_press(pull: DVec2, on_button: bool, swipes: bool, taken: bool) -> bool {
    !taken && (on_button || (swipes && pull.length() >= SWIPE_FAR))
}

#[derive(Clone, Copy, Debug, Default)]
pub enum CallButtonAction {
    #[default]
    None,
    Clicked,
}

#[derive(Script, ScriptHook, Widget)]
pub struct CallButton {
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
    draw_bg: DrawCallButton,
    #[live]
    draw_sign: DrawText,
    #[live]
    draw_word: DrawText,
    #[live]
    diameter: f64,
    /// Font Awesome sign.
    #[live]
    sign: String,
    #[live]
    word: String,
    /// Sign and word, sign included: the whole of it takes the press.
    #[rust]
    area: Area,
    /// Accept and Decline of an incoming call can be swiped too.
    #[rust]
    swipes: bool,
    /// How far the button follows the finger.
    #[rust]
    pull: DVec2,
    /// Where it stood when the finger came down.
    #[rust]
    home: Rect,
    /// See [`host::touches_lost`].
    #[rust]
    lost: i32,
    #[live(true)]
    #[visible]
    visible: bool,
}

impl CallButton {
    /// `on` lights the button up: something is switched away from normal (muted, camera off).
    pub fn set(&mut self, cx: &mut Cx, sign: &str, word: &str, on: bool) {
        let lit = if on { 1.0 } else { 0.0 };
        if self.sign != sign || self.word != word || self.draw_bg.on != lit {
            self.sign = sign.to_string();
            self.word = word.to_string();
            self.draw_bg.on = lit;
            self.redraw(cx);
        }
    }

    fn press(&mut self, cx: &mut Cx, down: f32) {
        if self.draw_bg.down != down {
            self.draw_bg.down = down;
            self.redraw(cx);
        }
    }

    fn follow(&mut self, cx: &mut Cx, pull: DVec2) {
        if self.pull != pull {
            self.pull = pull;
            self.redraw(cx);
        }
    }
}

impl Widget for CallButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                self.home = fe.rect;
                self.lost = host::touches_lost();
                self.press(cx, 1.0);
            }
            Hit::FingerMove(fe) if self.swipes => {
                let pull = fe.abs - fe.abs_start;
                if self.pull != DVec2::default() || pull.length() >= SWIPE_STILL {
                    self.follow(cx, pull);
                }
            }
            Hit::FingerUp(fe) => {
                self.press(cx, 0.0);
                let pull = fe.abs - fe.abs_start;
                let on_button = if self.swipes { self.home.contains(fe.abs) } else { fe.is_over };
                self.follow(cx, DVec2::default());
                let taken = self.lost != host::touches_lost();
                if fe.is_primary_hit() && counts_as_press(pull, on_button, self.swipes, taken) {
                    cx.widget_action(self.uid, CallButtonAction::Clicked);
                }
            }
            Hit::FingerHoverIn(_) => {
                cx.set_cursor(MouseCursor::Hand);
                self.press(cx, 0.4);
            }
            Hit::FingerHoverOut(_) => self.press(cx, 0.0),
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, mut walk: Walk) -> DrawStep {
        if !self.visible {
            return DrawStep::done();
        }
        // Moved without moving the others: what one side gains the other loses.
        walk.margin.left += self.pull.x;
        walk.margin.right -= self.pull.x;
        walk.margin.top += self.pull.y;
        walk.margin.bottom -= self.pull.y;
        let column = Layout {
            flow: Flow::Down,
            spacing: 6.0,
            align: Align { x: 0.5, y: 0.0 },
            ..self.layout
        };
        cx.begin_turtle(walk, column);
        let middle = Layout { align: Align { x: 0.5, y: 0.5 }, ..Layout::default() };
        self.draw_bg.begin(cx, Walk::fixed(self.diameter, self.diameter), middle);
        let dark = self.draw_bg.on * 0.95;
        self.draw_sign.color = vec4(1.0 - dark, 1.0 - dark * 0.93, 1.0 - dark * 0.88, 1.0);
        self.draw_sign.draw_walk(cx, Walk::fit(), Align::default(), &self.sign);
        self.draw_bg.end(cx);
        if !self.word.is_empty() {
            let wrap = Layout {
                flow: Flow::right_wrap(),
                ..Layout::default()
            };
            cx.begin_turtle(Walk::new(Size::fill(), Size::fit()), wrap);
            let fill = Walk::new(Size::fill(), Size::fit());
            self.draw_word.draw_walk(cx, fill, Align { x: 0.5, y: 0.0 }, &self.word);
            cx.end_turtle();
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl CallButtonRef {
    pub fn clicked(&self, actions: &Actions) -> bool {
        matches!(
            actions.find_widget_action(self.widget_uid()).cast::<CallButtonAction>(),
            CallButtonAction::Clicked
        )
    }

    /// Called as long as there is a call. A button that was pulled goes back when Android's own
    /// gesture takes the finger away.
    pub fn set_swipes(&self, cx: &mut Cx, swipes: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.swipes = swipes;
            let pulled = inner.pull != DVec2::default();
            if pulled && (!swipes || inner.lost != host::touches_lost()) {
                inner.follow(cx, DVec2::default());
                inner.press(cx, 0.0);
            }
        }
    }

    pub fn set(&self, cx: &mut Cx, sign: &str, word: &str, on: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set(cx, sign, word, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incoming_call_is_answered_by_a_tap_or_a_swipe() {
        for (x, y) in [(0.0, -64.0), (64.0, 0.0), (-64.0, 0.0), (0.0, 64.0), (-50.0, -50.0)] {
            assert!(counts_as_press(dvec2(x, y), false, true, false));
            assert!(!counts_as_press(dvec2(x, y), false, false, false), "the other buttons are only tapped");
        }
        assert!(counts_as_press(dvec2(0.0, 0.0), true, true, false));
        assert!(counts_as_press(dvec2(3.0, 2.0), true, false, false));
        assert!(!counts_as_press(dvec2(0.0, -60.0), false, true, false), "too short");
        assert!(!counts_as_press(dvec2(-1.0e6, -1.0e6), false, true, true), "taken by Android");
    }
}
