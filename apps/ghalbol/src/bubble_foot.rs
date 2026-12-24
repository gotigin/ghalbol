//! The line with the time at the end of a bubble that is as wide as its content.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    mod.widgets.BubbleFootBase = #(BubbleFoot::register_widget(vm))

    mod.widgets.BubbleFoot = set_type_default() do mod.widgets.BubbleFootBase{
        ..mod.widgets.View
        width: Fit
        height: Fit
    }
}

/// Stands on the right under wider content. A column aligns all its rows the same way, so with
/// `align.x: 1.0` words shorter than this line would stand on the right too.
#[derive(Script, ScriptHook, Widget)]
pub struct BubbleFoot {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
}

impl Widget for BubbleFoot {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let above = cx.turtle().effective_inner_width();
        // What the column itself will move it by.
        let moved = cx.turtle().align().x;
        let start = cx.align_list_len();
        cx.begin_turtle(walk, Layout::flow_down());
        self.view.draw_walk_all(cx, scope, Walk::fit());
        let width = cx.end_turtle().size.x;
        let gap = (above - width).max(0.0) * (1.0 - moved);
        cx.shift_align_entries(start, cx.align_list_len(), gap, 0.0);
        DrawStep::done()
    }
}
