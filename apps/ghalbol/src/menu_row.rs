//! One row of a menu: a sign and the words beside it, pressed as one.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    mod.widgets.MenuRowBase = #(MenuRow::register_widget(vm))
}

/// Room the sign is centred in, so that wide and narrow signs share one line.
const SIGN_WIDTH: f64 = 24.0;
/// From the edge of the row to the sign, as wide as the button's own side padding.
const SIDE: f64 = 20.0;
/// From the edge of the button's padding to the words.
const WORDS_FROM: f64 = SIGN_WIDTH + 14.0;

/// Beside somebody who can be chosen from a list.
pub(crate) const NOT_CHOSEN: &str = "\u{f111}";
pub(crate) const CHOSEN: &str = "\u{f058}";

/// The colour of a sign says what kind of thing the row does, and the same sign has the same colour in
/// every menu. All of them stand out from the white row by at least 3:1.
fn sign_color(sign: &str) -> Vec4 {
    let rgb = match sign {
        // Green, to reach somebody or go on: voice, video, add contact, resume.
        "\u{f095}" | "\u{f03d}" | "\u{f234}" | "\u{f04b}" => 0x0A8F5B,
        // Blue, to pass on or answer: share, join, reply, forward; and what is chosen.
        "\u{f1e0}" | "\u{f0c1}" | "\u{f3e5}" | "\u{f064}" | CHOSEN => 0x0176E0,
        // Purple, what is special about a chat: live, only this chat, pin.
        "\u{f519}" | "\u{f075}" | "\u{f08d}" => 0x7B4DD6,
        // Amber, to change or hold: rename and edit, pause, mute and for how long.
        "\u{f304}" | "\u{f04c}" | "\u{f1f6}" | "\u{f017}" | "\u{f133}" => 0xC27200,
        // Teal, to get what is there: old messages, copy.
        "\u{f1da}" | "\u{f0c5}" => 0x0B8494,
        // Orange, a warning: report.
        "\u{f024}" => 0xD9540A,
        // Red, to stop or take away: block, remove contact, delete, cancel.
        "\u{f05e}" | "\u{f235}" | "\u{f1f8}" | "\u{f00d}" => 0xC62828,
        // Navy, the app itself: lock.
        "\u{f023}" => 0x10236D,
        // Pale, an empty circle: the words say it all, and the row turns blue when it is chosen.
        NOT_CHOSEN => 0xCBD5E1,
        _ => PLAIN,
    };
    let part = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    vec4(part(16), part(8), part(0), 1.0)
}

/// Grey, for a sign without a colour of its own.
const PLAIN: u32 = 0x5A6B7D;

/// A [`Button`] with a Font Awesome sign where its words begin: on the left, and on the right in a
/// language that is written from the right.
#[derive(Script, Widget)]
pub struct MenuRow {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    button: Button,
    #[live]
    draw_sign: DrawText,
    #[live]
    sign: String,
    /// The side the button is laid out for; none after the script gave it its declared layout.
    #[rust]
    from_right: Option<bool>,
}

impl ScriptHook for MenuRow {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, _apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        self.from_right = None;
    }
}

impl MenuRow {
    fn lay_out(&mut self, cx: &mut Cx) {
        let from_right = crate::i18n::reads_right_to_left(&self.button.text());
        if self.from_right == Some(from_right) {
            return;
        }
        let (left, right, side) = if from_right { (0.0, WORDS_FROM, 1.0) } else { (WORDS_FROM, 0.0, 0.0) };
        let button = &mut self.button;
        script_apply_eval!(cx, button, {
            label_walk: mod.prelude.widgets.Walk{
                width: mod.prelude.widgets.Fill
                height: mod.prelude.widgets.Fit
                margin: mod.prelude.widgets.Inset{left: #(left) right: #(right) top: 0. bottom: 0.}
            }
            label_align: mod.prelude.widgets.Align{x: #(side) y: 0.0}
        });
        self.from_right = Some(from_right);
    }
}

impl Widget for MenuRow {
    fn script_call(&mut self, vm: &mut ScriptVm, method: LiveId, args: ScriptValue) -> ScriptAsyncResult {
        self.button.script_call(vm, method, args)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.button.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.button.visible() {
            return DrawStep::done();
        }
        self.lay_out(cx);
        let step = self.button.draw_walk(cx, scope, walk);
        let row = self.button.area().rect(cx);
        let x = if self.from_right == Some(true) { row.size.x - SIDE - SIGN_WIDTH } else { SIDE };
        let place = Walk {
            abs_pos: Some(row.pos + dvec2(x, 0.0)),
            ..Walk::fixed(SIGN_WIDTH, row.size.y)
        };
        cx.begin_turtle(place, Layout { align: Align { x: 0.5, y: 0.5 }, ..Layout::default() });
        self.draw_sign.color = sign_color(&self.sign);
        self.draw_sign.draw_walk(cx, Walk::fit(), Align::default(), &self.sign);
        cx.end_turtle();
        step
    }

    fn text(&self) -> String {
        self.button.text()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.button.set_text(cx, v);
    }
}

impl MenuRowRef {
    pub fn clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|row| row.button.clicked(actions))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_of_the_chat_menu_has_a_colored_sign() {
        let rows: Vec<&str> = include_str!("splash_ui.rs").lines().filter(|l| l.contains(":= MenuRow")).collect();
        assert!(!rows.is_empty());
        for row in rows {
            let code = row.split("sign: \"\\u{").nth(1).and_then(|r| r.split('}').next()).expect(row);
            let sign = char::from_u32(u32::from_str_radix(code, 16).unwrap()).unwrap();
            assert_ne!(sign_color(&sign.to_string()), sign_color(""), "{row}");
        }
    }
}
