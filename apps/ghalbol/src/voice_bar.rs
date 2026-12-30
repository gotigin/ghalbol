//! A voice note in the chat: play and pause, a bar to drag along, and how fast it plays. While it
//! plays on a phone, a button moves it from the loudspeaker to the ear and back.

use ghalbol_core::host;
use makepad_widgets::*;

use crate::chat_helpers::{format_mmss, voice_length};

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look

    set_type_default() do #(DrawVoiceTrack::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: uniform(look.track)
        color_on: uniform(look.played)
        pixel: fn() {
            let size = self.rect_size
            let at = self.pos * size
            let middle = size.y * 0.5
            // The knob stays whole at both ends.
            let knob = 6.0
            let x = knob + (size.x - 2.0 * knob) * self.part
            let along = clamp(at.x, knob, size.x - knob)
            let line = clamp(2.0 - length(at - vec2(along, middle)), 0.0, 1.0)
            let dot = clamp(knob + 0.5 - length(at - vec2(x, middle)), 0.0, 1.0)
            let line_color = mix(self.color_on, self.color, step(x, at.x))
            let color = mix(line_color, self.color_on, dot)
            let a = max(line, dot) * color.w
            return vec4(color.xyz * a, a)
        }
    }

    mod.widgets.VoiceBarBase = #(VoiceBar::register_widget(vm))

    mod.widgets.VoiceBar = set_type_default() do mod.widgets.VoiceBarBase{
        width: 236
        height: 48
        draw_play +: {
            color: #0B6FD6
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let r = self.rect_size.x * 0.5
                sdf.circle(r, r, r - 0.5)
                sdf.fill(self.color)
                return sdf.result
            }
        }
        draw_sign +: { color: #FFFFFF text_style.font_size: 12 }
        draw_time +: { color: look.soft text_style.font_size: 11 }
        draw_way +: { color: look.link text_style.font_size: 14 }
        draw_speed +: { color: look.link text_style.font_size: 12 }
    }
}

const PLAY: &str = "\u{f04b}";
const PAUSE: &str = "\u{f04c}";
/// The round button, and the room for "1.5×" at the other end.
const BUTTON: f64 = 38.0;
const SPEED_WIDTH: f64 = 44.0;
/// The same signs as on the call screen, and an ear.
const LOUD: &str = "\u{f028}";
const AT_EAR: &str = "\u{f2a2}";
const WAY_WIDTH: f64 = 40.0;
/// The time stands below the track and needs this much too.
const SHORTEST_TRACK: f64 = 56.0;
const GAP: f64 = 8.0;
const TRACK_HEIGHT: f64 = 28.0;
/// What `VoiceBubble` leaves free at the left and right, which the widest width still counts.
const BUBBLE_SIDES: f64 = 18.0;
/// Seconds between two pictures of a note that plays.
const TICK: f64 = 0.1;

#[derive(Script, ScriptHook)]
#[repr(C)]
struct DrawVoiceTrack {
    #[deref]
    draw_super: DrawQuad,
    /// How much is behind, 0 to 1.
    #[live]
    part: f32,
}

#[derive(Clone, Debug, Default)]
pub enum VoiceBarAction {
    #[default]
    None,
    /// Play this file, or pause it: path and message id.
    Toggle(String, String),
    /// The person chose another place or speed.
    Changed,
}

/// Where a finger came down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Button,
    Track,
    /// Ear or loudspeaker.
    Way,
    Speed,
}

#[derive(Script, ScriptHook, Widget)]
pub struct VoiceBar {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    draw_track: DrawVoiceTrack,
    #[live]
    draw_play: DrawColor,
    #[live]
    draw_sign: DrawText,
    #[live]
    draw_time: DrawText,
    #[live]
    draw_speed: DrawText,
    #[live]
    draw_way: DrawText,
    /// The button for ear or loudspeaker is there.
    #[rust]
    has_way: bool,
    #[live]
    path: String,
    #[live]
    message_id: String,
    #[live]
    duration_ms: f64,
    #[redraw]
    #[rust]
    area: Area,
    #[rust]
    tick: Timer,
    #[rust]
    pressed: Option<Part>,
    /// Place under the finger that drags, 0 to 1.
    #[rust]
    dragged: Option<f32>,
}

/// Room for the speed. On a very narrow screen it gives way to the button for ear or loudspeaker,
/// so that the time and the bar stay.
fn speed_width(size: DVec2, has_way: bool) -> f64 {
    let track = size.x - BUTTON - GAP - GAP - SPEED_WIDTH - WAY_WIDTH;
    if has_way && track < SHORTEST_TRACK { 0.0 } else { SPEED_WIDTH }
}

fn track_of(size: DVec2, has_way: bool) -> Rect {
    let from = BUTTON + GAP;
    let right = GAP + speed_width(size, has_way) + if has_way { WAY_WIDTH } else { 0.0 };
    Rect { pos: dvec2(from, 0.0), size: dvec2((size.x - from - right).max(1.0), TRACK_HEIGHT) }
}

fn part_at(at: DVec2, size: DVec2, has_way: bool) -> Part {
    let track = track_of(size, has_way);
    if at.x < track.pos.x - GAP * 0.5 {
        Part::Button
    } else if at.x < track.pos.x + track.size.x + GAP * 0.5 {
        Part::Track
    } else if at.x < size.x - speed_width(size, has_way) {
        Part::Way
    } else {
        Part::Speed
    }
}

fn place_at(x: f64, size: DVec2, has_way: bool) -> f32 {
    let track = track_of(size, has_way);
    // The middle of the knob runs between the two ends of the line.
    let knob = 6.0;
    (((x - track.pos.x - knob) / (track.size.x - 2.0 * knob).max(1.0)) as f32).clamp(0.0, 1.0)
}

/// "1×", "1.5×", "2×".
fn speed_words(percent: u32) -> String {
    format!("{}×", f64::from(percent) / 100.0)
}

impl VoiceBar {
    fn let_go(&mut self, cx: &mut Cx, up: &FingerUpEvent, rect: Rect) {
        let uid = self.widget_uid();
        let dragged = self.dragged.take();
        // `page_drag` ends a press far away when the page scrolls instead.
        let kept = (up.abs.y - up.abs_start.y).abs() < 1000.0;
        match self.pressed.take() {
            Some(Part::Track) if kept => {
                if let Some(part) = dragged {
                    host::voice_play_seek(&self.path, part);
                    cx.widget_action(uid, VoiceBarAction::Changed);
                }
            }
            Some(part) if up.is_over && up.was_tap() && part_at(up.abs - rect.pos, rect.size, self.has_way) == part => {
                let action = match part {
                    Part::Button => VoiceBarAction::Toggle(self.path.clone(), self.message_id.clone()),
                    Part::Way => {
                        host::voice_play_switch_ear();
                        VoiceBarAction::Changed
                    }
                    Part::Speed | Part::Track => {
                        host::voice_speed_next();
                        VoiceBarAction::Changed
                    }
                };
                cx.widget_action(uid, action);
            }
            _ => {}
        }
        self.redraw(cx);
    }
}

impl Widget for VoiceBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if self.tick.is_event(event).is_some() {
            self.tick = Timer::empty();
            self.redraw(cx);
        }
        let rect = self.area.rect(cx);
        match event.hits(cx, self.area) {
            Hit::FingerHoverIn(_) => cx.set_cursor(MouseCursor::Hand),
            Hit::FingerDown(down) if down.is_primary_hit() => {
                let part = part_at(down.abs - rect.pos, rect.size, self.has_way);
                self.pressed = Some(part);
                if part == Part::Track {
                    self.dragged = Some(place_at(down.abs.x - rect.pos.x, rect.size, self.has_way));
                    self.redraw(cx);
                }
            }
            Hit::FingerMove(moved) if self.pressed == Some(Part::Track) => {
                self.dragged = Some(place_at(moved.abs.x - rect.pos.x, rect.size, self.has_way));
                self.redraw(cx);
            }
            Hit::FingerLongPress(_) => {
                // The options of the message open.
                self.pressed = None;
                self.dragged = None;
                self.redraw(cx);
            }
            Hit::FingerUp(up) => self.let_go(cx, &up, rect),
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let widest = cx.current_turtle_max_width().unwrap_or(f64::MAX) - BUBBLE_SIDES;
        let walk = match walk.width {
            Size::Fixed(w) => Walk { width: Size::Fixed(w.min(widest.max(BUTTON * 3.0))), ..walk },
            _ => walk,
        };
        cx.begin_turtle(walk, Layout::default());
        let rect = cx.turtle().rect();
        let (part, playing) = host::voice_play_place(&self.path);
        let part = self.dragged.unwrap_or(part);
        let at_ear = host::voice_play_at_ear().filter(|_| playing);
        // Not under a finger: what it touches stays where it is.
        if self.pressed.is_none() {
            self.has_way = at_ear.is_some();
        }

        let button = Rect { pos: rect.pos + dvec2(0.0, (rect.size.y - BUTTON) * 0.5), size: dvec2(BUTTON, BUTTON) };
        self.draw_play.draw_abs(cx, button);
        let centred = |cx: &mut Cx2d, draw: &mut DrawText, room: Rect, words: &str| {
            let place = Walk { abs_pos: Some(room.pos), ..Walk::fixed(room.size.x, room.size.y) };
            cx.begin_turtle(place, Layout { align: Align { x: 0.5, y: 0.5 }, ..Layout::default() });
            draw.draw_walk(cx, Walk::fit(), Align::default(), words);
            cx.end_turtle();
        };
        // The triangle looks centred a little to the right.
        let nudge = dvec2(if playing { 0.0 } else { 1.5 }, 0.0);
        let sign = Rect { pos: button.pos + nudge, size: button.size };
        centred(cx, &mut self.draw_sign, sign, if playing { PAUSE } else { PLAY });

        let track = track_of(rect.size, self.has_way);
        let track = Rect { pos: rect.pos + track.pos, size: track.size };
        self.draw_track.part = part;
        self.draw_track.draw_abs(cx, track);
        let time = if part > 0.0 {
            format_mmss((self.duration_ms * f64::from(part)) as u32)
        } else {
            voice_length(self.duration_ms as u32)
        };
        self.draw_time.draw_abs(cx, track.pos + dvec2(5.0, TRACK_HEIGHT - 2.0), &time);

        let speed_width = speed_width(rect.size, self.has_way);
        let speed = Rect {
            pos: dvec2(rect.pos.x + rect.size.x - speed_width, rect.pos.y),
            size: dvec2(speed_width, rect.size.y),
        };
        if let Some(at_ear) = at_ear.filter(|_| self.has_way) {
            let way = Rect { pos: speed.pos - dvec2(WAY_WIDTH, 0.0), size: dvec2(WAY_WIDTH, rect.size.y) };
            centred(cx, &mut self.draw_way, way, if at_ear { AT_EAR } else { LOUD });
        }
        if speed_width > 0.0 {
            centred(cx, &mut self.draw_speed, speed, &speed_words(host::voice_speed()));
        }
        cx.end_turtle_with_area(&mut self.area);
        if playing && self.tick.is_empty() {
            self.tick = cx.start_timeout(TICK);
        }
        DrawStep::done()
    }
}

impl VoiceBarRef {
    /// This point is on the bar, where a finger drags along the note.
    pub fn drags_at(&self, cx: &Cx, at: DVec2) -> bool {
        self.borrow().is_some_and(|inner| {
            let rect = inner.area.rect(cx);
            rect.contains(at) && part_at(at - rect.pos, rect.size, inner.has_way) == Part::Track
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: DVec2 = DVec2 { x: 236.0, y: 48.0 };

    #[test]
    fn button_bar_and_speed_have_their_own_room() {
        assert_eq!(part_at(dvec2(10.0, 20.0), SIZE, false), Part::Button);
        assert_eq!(part_at(dvec2(100.0, 20.0), SIZE, false), Part::Track);
        assert_eq!(part_at(dvec2(220.0, 20.0), SIZE, false), Part::Speed);
    }

    #[test]
    fn ear_and_loudspeaker_take_their_room_from_the_bar() {
        assert_eq!(part_at(dvec2(100.0, 20.0), SIZE, true), Part::Track);
        assert_eq!(part_at(dvec2(170.0, 20.0), SIZE, true), Part::Way);
        assert_eq!(part_at(dvec2(220.0, 20.0), SIZE, true), Part::Speed);
        let (with, without) = (track_of(SIZE, true), track_of(SIZE, false));
        assert_eq!(without.size.x - with.size.x, WAY_WIDTH);
    }

    #[test]
    fn on_a_very_narrow_screen_the_speed_gives_way() {
        let narrow = dvec2(170.0, 48.0);
        assert!(track_of(narrow, true).size.x >= SHORTEST_TRACK);
        assert_eq!(part_at(dvec2(160.0, 20.0), narrow, true), Part::Way);
        assert_eq!(part_at(dvec2(160.0, 20.0), narrow, false), Part::Speed);
    }

    #[test]
    fn the_bar_reaches_both_ends_of_the_note() {
        let track = track_of(SIZE, false);
        assert_eq!(place_at(track.pos.x, SIZE, false), 0.0);
        assert_eq!(place_at(track.pos.x + track.size.x, SIZE, false), 1.0);
        assert!((place_at(track.pos.x + track.size.x * 0.5, SIZE, false) - 0.5).abs() < 0.001);
        assert_eq!(place_at(-50.0, SIZE, false), 0.0);
    }

    #[test]
    fn speeds_read_as_people_write_them() {
        assert_eq!([100, 150, 200].map(speed_words), ["1×", "1.5×", "2×"]);
    }
}
