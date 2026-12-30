//! Every emoji of one kind, to react with, or the row of kinds to choose from.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look

    mod.widgets.EmojiGridBase = #(EmojiGrid::register_widget(vm))

    mod.widgets.EmojiGrid = set_type_default() do mod.widgets.EmojiGridBase{
        width: Fill
        height: Fit
        draw_text +: { color: look.ink text_style.font_size: 20 }
        draw_chosen +: {
            color: look.mine
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(1.0, 1.0, self.rect_size.x - 2.0, self.rect_size.y - 2.0, 8.0)
                sdf.fill(self.color)
                return sdf.result
            }
        }
    }
}

/// Room of one emoji; a finger needs about this much.
const CELL: f64 = 42.0;
/// The page with all emoji is never higher than this part of the screen (`emoji_scroll`).
const MOST_OF_SCREEN: f64 = 0.6;
/// The newest that the font of the app can draw.
const NEWEST: (u32, u32) = (16, 0);

pub(crate) fn kinds() -> Vec<emojis::Group> {
    emojis::Group::iter().collect()
}

/// The derive of a widget does not read lifetimes.
type Emoji = &'static str;

fn of_kind(kind: usize) -> Vec<Emoji> {
    let Some(group) = kinds().get(kind).copied() else {
        return Vec::new();
    };
    group
        .emojis()
        .filter(|e| (e.emoji_version().major(), e.emoji_version().minor()) <= NEWEST)
        .map(|e| e.as_str())
        .collect()
}

#[derive(Clone, Debug, Default)]
pub enum EmojiGridAction {
    #[default]
    None,
    Kind(usize),
    Chosen(&'static str),
}

#[derive(Script, ScriptHook, Widget)]
pub struct EmojiGrid {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    draw_text: DrawText,
    #[live]
    draw_chosen: DrawColor,
    /// Shows one emoji for each kind instead of all of one kind.
    #[live]
    kinds: bool,
    #[redraw]
    #[rust]
    area: Area,
    #[rust]
    kind: usize,
    #[rust]
    shown: Vec<Emoji>,
}

/// Columns and the width of each. The kinds always stand in one row.
fn columns_of(width: f64, one_row_of: Option<usize>) -> (usize, f64) {
    let columns = one_row_of.unwrap_or((width / CELL) as usize).max(1);
    (columns, width / columns as f64)
}

fn index_at(at: DVec2, columns: usize, cell_width: f64, count: usize) -> Option<usize> {
    if at.x < 0.0 || at.y < 0.0 {
        return None;
    }
    let column = (at.x / cell_width) as usize;
    let index = (at.y / CELL) as usize * columns + column;
    (column < columns && index < count).then_some(index)
}

impl EmojiGrid {
    fn fill(&mut self) {
        if self.shown.is_empty() {
            self.shown = if self.kinds {
                (0..kinds().len()).filter_map(|kind| of_kind(kind).first().copied()).collect()
            } else {
                of_kind(self.kind)
            };
        }
    }

    fn columns(&self, width: f64) -> (usize, f64) {
        columns_of(width, self.kinds.then_some(self.shown.len()))
    }

    fn show(&mut self, cx: &mut Cx, kind: usize) {
        if self.kind != kind {
            self.kind = kind;
            self.shown.clear();
            self.redraw(cx);
        }
    }
}

impl Widget for EmojiGrid {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerHoverIn(_) => cx.set_cursor(MouseCursor::Hand),
            Hit::FingerUp(up) if up.is_over && up.was_tap() && up.is_primary_hit() => {
                let rect = self.area.rect(cx);
                let (columns, cell) = self.columns(rect.size.x);
                let Some(index) = index_at(up.abs - rect.pos, columns, cell, self.shown.len()) else {
                    return;
                };
                let action = if self.kinds {
                    EmojiGridAction::Kind(index)
                } else {
                    EmojiGridAction::Chosen(self.shown[index])
                };
                cx.widget_action(self.widget_uid(), action);
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.fill();
        let width = cx.peek_walk_turtle(walk).size.x;
        let (columns, cell) = self.columns(width);
        let rows = self.shown.len().div_ceil(columns);
        let walk = Walk { height: Size::Fixed(rows as f64 * CELL), ..walk };
        // What is scrolled past the upper edge of the page. The page itself can still move down once
        // the rest of the screen is laid out, so only its own edges say what will be seen.
        let top = cx.turtle().origin_unscrolled().y;
        cx.begin_turtle(walk, Layout::default());
        let from = cx.turtle().rect().pos;
        let bottom = top + cx.current_pass_size().y * MOST_OF_SCREEN;
        for (index, emoji) in self.shown.iter().enumerate() {
            let pos = from + dvec2((index % columns) as f64 * cell, (index / columns) as f64 * CELL);
            // Each new picture costs time and memory on the graphics chip.
            if pos.y > bottom || pos.y + CELL < top {
                continue;
            }
            if self.kinds && index == self.kind {
                self.draw_chosen.draw_abs(cx, Rect { pos, size: dvec2(cell, CELL) });
            }
            let place = Walk { abs_pos: Some(pos), ..Walk::fixed(cell, CELL) };
            cx.begin_turtle(place, Layout { align: Align { x: 0.5, y: 0.5 }, ..Layout::default() });
            self.draw_text.draw_walk(cx, Walk::fit(), Align::default(), emoji);
            cx.end_turtle();
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl EmojiGridRef {
    pub fn show(&self, cx: &mut Cx, kind: usize) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show(cx, kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_emoji_the_other_side_accepts() {
        assert_eq!(kinds().len(), 9);
        let all: Vec<_> = (0..kinds().len()).flat_map(of_kind).collect();
        assert!(all.len() > 1800, "{}", all.len());
        // `chat_about` shows no longer reaction.
        assert!(all.iter().all(|e| e.len() <= 32));
        for face in ["👍", "🎉", "🇮🇳", "👨‍👩‍👧‍👦"] {
            assert!(all.contains(&face), "{face}");
        }
    }

    #[test]
    fn a_tap_finds_its_emoji() {
        let (columns, cell) = columns_of(340.0, None);
        assert_eq!((columns, cell), (8, 42.5));
        assert_eq!(index_at(dvec2(1.0, 1.0), columns, cell, 20), Some(0));
        assert_eq!(index_at(dvec2(339.0, 43.0), columns, cell, 20), Some(15));
        // Beside the last one.
        assert_eq!(index_at(dvec2(200.0, 85.0), columns, cell, 20), None);
        assert_eq!(columns_of(340.0, Some(9)).0, 9);
    }
}
