//! The words of a message, with web addresses in them marked as links.

use std::ops::Range;

use ghalbol_core::web_links::{self, WebLink};
use makepad_widgets::makepad_draw::shader::draw_text::TextOverflow;
use makepad_widgets::makepad_draw::text::color::Color;
use makepad_widgets::makepad_draw::text::layouter::LaidoutText;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look

    mod.widgets.LinkTextBase = #(LinkText::register_widget(vm))

    mod.widgets.LinkText = set_type_default() do mod.widgets.LinkTextBase{
        width: Fit
        height: Fit
        flow: Right{wrap: true}
        link_color: look.link
        // As the theme's Label.
        draw_text +: {
            ink_centered: true
            text_style: theme.font_regular{
                line_spacing: theme.font_wdgt_line_spacing
            }
        }
    }
}

/// Drawn like a [`Label`], which is all it is when the words hold no address. It takes no taps
/// itself: whoever handles those on the message asks [`LinkTextRef::link_at`].
#[derive(Script, ScriptHook, Widget)]
pub struct LinkText {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[redraw]
    #[live]
    draw_text: DrawText,
    #[live]
    draw_line: DrawColor,
    #[live]
    link_color: Vec4f,
    #[walk]
    walk: Walk,
    #[live]
    align: Align,
    #[live(Flow::right_wrap())]
    flow: Flow,
    #[live(0usize)]
    max_lines: usize,
    #[live]
    text_overflow: TextOverflow,
    #[live]
    text: ArcStringMut,
    #[rust]
    area: Area,
    /// The words that `links` was made for.
    #[rust]
    searched: String,
    #[rust]
    links: Vec<WebLink>,
    /// Where the links stand, from the top left corner, with their place in `links`.
    #[rust]
    spots: Vec<(Rect, usize)>,
}

impl LinkText {
    fn find_links(&mut self) {
        let text = self.text.as_ref();
        if self.searched != text {
            self.links = web_links::find(text);
            self.searched = text.to_string();
        }
    }

    fn draw_links(&mut self, cx: &mut Cx2d, walk: Walk) {
        let walk = cx.resolve_walk(walk, ResolveAt::BeforeBegin);
        let widest = cx
            .walk_max_width(walk)
            .or_else(|| cx.current_turtle_max_width())
            .or_else(|| cx.turtle().max_width(walk))
            .map(|w| w.max(0.0) as f32 / self.draw_text.font_scale.max(0.0001));
        let text = self.draw_text.layout(cx, 0.0, 0.0, widest, true, self.align, self.text.as_ref());
        let mut text = (*text).clone();
        let (plain, link_color) = (glyph_color(self.draw_text.color), glyph_color(self.link_color));
        for row in &mut text.rows {
            let row_start = row.text.start_in_parent();
            for glyph in &mut row.glyphs {
                // Each letter names its color: one that does not takes that of the letter before.
                let linked = self.links.iter().any(|l| l.at.contains(&(row_start + glyph.cluster)));
                glyph.color = Some(if linked { link_color } else { plain });
            }
        }
        let shift = if self.draw_text.ink_centered { text.ink_center_offset_in_lpxs() } else { 0.0 };
        let scale = self.draw_text.font_scale as f64;
        // Drawing leaves the color of the last letter behind. After a link at the end, all words
        // would be drawn as a link the next time.
        let words = self.draw_text.color;
        let origin = self.draw_text.draw_walk_laidout(cx, walk, &text).pos;
        self.draw_text.color = words;
        self.draw_line.color = self.link_color;
        for (i, link) in self.links.iter().enumerate() {
            for (rect, base) in spots_of(&text, &link.at) {
                let rect = Rect { pos: rect.pos * scale, size: rect.size * scale };
                let line = Rect {
                    pos: origin + dvec2(rect.pos.x, (base + shift as f64 + 2.0) * scale),
                    size: dvec2(rect.size.x, 1.0),
                };
                self.draw_line.draw_abs(cx, line);
                self.spots.push((rect, i));
            }
        }
    }

    fn link_at(&self, cx: &Cx, at: DVec2) -> Option<&str> {
        let own = self.area.rect(cx);
        if !own.contains(at) {
            return None;
        }
        // A finger covers more than the letters.
        let spot = self.spots.iter().find(|(rect, _)| {
            let room = Rect { pos: own.pos + rect.pos - dvec2(3.0, 2.0), size: rect.size + dvec2(6.0, 4.0) };
            room.contains(at)
        })?;
        Some(&self.links.get(spot.1)?.url)
    }
}

fn glyph_color(color: Vec4f) -> Color {
    let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::new(part(color.x), part(color.y), part(color.z), part(color.w))
}

/// The place of these bytes in each row they stand in, and the line the letters stand on.
fn spots_of(text: &LaidoutText, at: &Range<usize>) -> Vec<(Rect, f64)> {
    let mut out = Vec::new();
    for row in &text.rows {
        let start = row.text.start_in_parent();
        let mut from = f32::MAX;
        let mut to = f32::MIN;
        for glyph in row.glyphs.iter().filter(|g| at.contains(&(start + g.cluster))) {
            from = from.min(glyph.origin_in_lpxs.x);
            to = to.max(glyph.origin_in_lpxs.x + glyph.advance_in_lpxs());
        }
        if to > from {
            let top = row.origin_in_lpxs.y - row.ascender_in_lpxs;
            let height = row.ascender_in_lpxs - row.descender_in_lpxs;
            out.push((
                Rect {
                    pos: dvec2((row.origin_in_lpxs.x + from) as f64, top as f64),
                    size: dvec2((to - from) as f64, height as f64),
                },
                row.origin_in_lpxs.y as f64,
            ));
        }
    }
    out
}

impl Widget for LinkText {
    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.find_links();
        self.spots.clear();
        let walk = cx.resolve_walk(walk, ResolveAt::BeforeBegin);
        cx.begin_turtle(walk, Layout { flow: self.flow, ..Default::default() });
        self.draw_text.max_lines = self.max_lines;
        self.draw_text.text_overflow = self.text_overflow;
        if self.links.is_empty() {
            // Nothing drawn at all for no words would leave the ones before.
            let text = if self.text.as_ref().is_empty() { " " } else { self.text.as_ref() };
            self.draw_text.draw_walk(cx, walk, self.align, text);
        } else {
            self.draw_links(cx, walk);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::MouseMove(mouse) = event
            && !self.spots.is_empty()
            && self.link_at(cx, mouse.abs).is_some()
        {
            cx.set_cursor(MouseCursor::Hand);
        }
    }

    fn text(&self) -> String {
        self.text.as_ref().to_string()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        if self.text.as_ref() != v {
            self.text.as_mut_empty().push_str(v);
            self.redraw(cx);
        }
    }
}

impl LinkTextRef {
    /// The address of the link at this point of the window.
    pub fn link_at(&self, cx: &Cx, at: DVec2) -> Option<String> {
        self.borrow().and_then(|inner| inner.link_at(cx, at).map(str::to_string))
    }
}
