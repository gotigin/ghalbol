//! A round call button: a sign in a circle and its word underneath, pressed as one.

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
}

impl Widget for CallButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) if fe.is_primary_hit() => self.press(cx, 1.0),
            Hit::FingerUp(fe) => {
                self.press(cx, 0.0);
                if fe.is_over && fe.is_primary_hit() {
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

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.visible {
            return DrawStep::done();
        }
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

    pub fn set(&self, cx: &mut Cx, sign: &str, word: &str, on: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set(cx, sign, word, on);
        }
    }
}
