//! A photo in a chat, and the same photo full screen.
//!
//! The file stays in encrypted storage: a worker thread decodes it in memory and the pixels go
//! straight to the GPU. Nothing is kept after the app is locked.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use ghalbol_core::photo::{self, Photo};
use makepad_widgets::makepad_platform::SignalToUI;
use makepad_widgets::*;

use crate::chat_helpers::rgba_to_bgra_texture;

script_mod! {
    use mod.prelude.widgets.*

    mod.widgets.PhotoWordsBase = #(PhotoWords::register_widget(vm))

    mod.widgets.PhotoWords = set_type_default() do mod.widgets.PhotoWordsBase{
        ..mod.widgets.Label
        width: Fit
        height: Fit
    }

    mod.widgets.ChatPhotoBase = #(ChatPhoto::register_widget(vm))

    mod.widgets.ChatPhoto = set_type_default() do mod.widgets.ChatPhotoBase{
        width: Fit
        height: Fit
        path: ""
        full: false
        tile: false
        draw_words.color: #x3B4A5E
        draw_words.text_style: theme.font_regular{font_size: 12}
        draw_bg +: {
            picture: texture_2d(float)
            // The part of the picture that is shown, from its middle.
            part: uniform(vec2(1.0, 1.0))
            // 0 until the picture is there.
            shown: uniform(0.0)
            radius: uniform(9.0)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.radius)
                let color = self.picture.sample((self.pos - vec2(0.5, 0.5)) * self.part + vec2(0.5, 0.5)).xyz
                sdf.fill(vec4(mix(vec3(0.80, 0.84, 0.89), color, self.shown), 1.0))
                return sdf.result
            }
        }
    }
}

/// Longest side in pixels: in the chat, and full screen.
const CHAT_PIXELS: u32 = 640;
const FULL_PIXELS: u32 = 2560;
/// Largest and first (still loading) size in the chat.
const CHAT_SIZE: DVec2 = DVec2 { x: 260.0, y: 320.0 };
const LOADING_SIZE: DVec2 = DVec2 { x: 220.0, y: 165.0 };
const MIN_SIDE: f64 = 72.0;
/// Around the words in place of a broken picture.
const WORDS_BESIDE: f64 = 12.0;
/// Points a finger moves to get to the next photo.
const SWIPE: f64 = 50.0;
/// Photos kept ready; the ones not drawn for longest go first. More than a tall screen shows.
const KEPT: usize = 48;

type Key = (String, bool);

enum State {
    Loading,
    Ready(Texture, DVec2),
    Failed,
}

struct Kept {
    state: State,
    used: u64,
}

struct Photos {
    kept: HashMap<Key, Kept>,
    /// Outlives the pixels, so the chat does not jump when a photo is decoded again.
    sizes: HashMap<String, DVec2>,
    clock: u64,
    jobs: Option<Sender<(u64, Key)>>,
    done: Option<Receiver<(Key, Option<Photo>)>>,
}

thread_local! {
    static PHOTOS: RefCell<Photos> = RefCell::new(Photos {
        kept: HashMap::new(),
        sizes: HashMap::new(),
        clock: 0,
        jobs: None,
        done: None,
    });
}

/// Changes on lock, so that a photo still being decoded then is not kept.
static ROUND: AtomicU64 = AtomicU64::new(0);

fn worker(jobs: Receiver<(u64, Key)>, done: Sender<(Key, Option<Photo>)>) {
    for (round, key) in jobs {
        if round != ROUND.load(Ordering::Acquire) {
            continue;
        }
        let side = if key.1 { FULL_PIXELS } else { CHAT_PIXELS };
        let photo = photo::load(&key.0, side);
        if let Err(e) = &photo {
            log!("a photo could not be shown: {e}");
        }
        if round == ROUND.load(Ordering::Acquire) && done.send((key, photo.ok())).is_ok() {
            SignalToUI::set_ui_signal();
        }
    }
}

impl Photos {
    /// Texture and size in pixels, once decoded. `None` with `Failed` stays `None`.
    fn get(&mut self, key: &Key) -> Option<(Texture, DVec2)> {
        self.clock += 1;
        if let Some(kept) = self.kept.get_mut(key) {
            kept.used = self.clock;
            return match &kept.state {
                State::Ready(texture, size) => Some((texture.clone(), *size)),
                _ => None,
            };
        }
        if self.jobs.is_none() {
            let (jobs, todo) = channel();
            let (finished, done) = channel();
            std::thread::spawn(move || worker(todo, finished));
            self.jobs = Some(jobs);
            self.done = Some(done);
        }
        let job = (ROUND.load(Ordering::Acquire), key.clone());
        let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok());
        let state = if sent { State::Loading } else { State::Failed };
        self.kept.insert(key.clone(), Kept { state, used: self.clock });
        None
    }

    fn failed(&self, key: &Key) -> bool {
        self.kept.get(key).is_some_and(|k| matches!(k.state, State::Failed))
    }

    fn take_done(&mut self, cx: &mut Cx) -> bool {
        let mut any = false;
        while let Some((key, photo)) = self.done.as_ref().and_then(|d| d.try_recv().ok()) {
            // Gone from `kept` when the app was locked in between.
            let Some(kept) = self.kept.get_mut(&key) else {
                continue;
            };
            any = true;
            kept.state = match photo {
                Some(p) => {
                    let size = dvec2(p.width as f64, p.height as f64);
                    if !key.1 {
                        self.sizes.insert(key.0.clone(), size);
                    }
                    State::Ready(rgba_to_bgra_texture(cx, p.width, p.height, &p.rgba), size)
                }
                None => State::Failed,
            };
        }
        while self.kept.len() > KEPT {
            let oldest = self.kept.iter().min_by_key(|(_, k)| k.used).map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                break;
            };
            self.kept.remove(&oldest);
        }
        any
    }
}

/// Take in photos decoded since the last call. True when a chat needs drawing again.
pub(crate) fn take_decoded(cx: &mut Cx) -> bool {
    PHOTOS.with_borrow_mut(|p| p.take_done(cx))
}

/// Forget every decoded photo: the app is locked or logged out.
pub(crate) fn forget_all() {
    ROUND.fetch_add(1, Ordering::AcqRel);
    PHOTOS.with_borrow_mut(|p| {
        p.kept.clear();
        p.sizes.clear();
    });
}

#[derive(Clone, Debug, Default)]
pub enum ChatPhotoAction {
    Tapped(String),
    /// Swiped sideways on the page before sending: to the next one, or back.
    Swiped { next: bool },
    #[default]
    None,
}

#[derive(Script, ScriptHook, Widget)]
pub struct ChatPhoto {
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
    /// Says in place of a broken picture that it can't be shown.
    #[live]
    draw_words: DrawText,
    #[live]
    path: String,
    /// Fill the screen instead of a chat bubble.
    #[live]
    full: bool,
    /// Fill its own size, cutting off what does not fit: one of several in a row.
    #[live]
    tile: bool,
}

/// `picture` inside `space`, in its own shape and not enlarged past `largest_scale`.
fn fit(picture: DVec2, space: DVec2, largest_scale: f64) -> DVec2 {
    let scale = (space.x / picture.x).min(space.y / picture.y).min(largest_scale);
    picture * scale
}

/// `size` around the middle of `rect`, which can be empty.
fn middle_of(rect: Rect, size: DVec2) -> Rect {
    Rect { pos: rect.pos + (rect.size - size) * 0.5, size }
}

/// The part of `picture` that fills `space` without changing its shape.
fn part_shown(picture: DVec2, space: DVec2) -> DVec2 {
    let (picture, space) = (picture.x / picture.y, space.x / space.y);
    dvec2((space / picture).min(1.0), (picture / space).min(1.0))
}

/// The widest that something inside the frame of the bubble can be.
fn room_in_bubble(cx: &mut Cx2d) -> f64 {
    let frame = cx.turtle().padding();
    (cx.current_turtle_max_width().unwrap_or(CHAT_SIZE.x) - frame.left - frame.right).max(1.0)
}

fn chat_size(picture: Option<DVec2>, widest: f64) -> DVec2 {
    let space = dvec2(CHAT_SIZE.x.min(widest), CHAT_SIZE.y);
    match picture {
        None => fit(LOADING_SIZE, space, 1.0),
        // A tiny or very narrow picture still needs a size a finger can hit.
        Some(p) => {
            let size = fit(p, space, 1.0);
            dvec2(size.x.max(MIN_SIDE.min(space.x)), size.y.max(MIN_SIDE))
        }
    }
}

impl ChatPhoto {
    /// `words` in the middle of `rect`, row by row: a turtle here would be moved along with what the
    /// page around it puts in its middle.
    fn say(&mut self, cx: &mut Cx2d, rect: Rect, words: &str) {
        let room = (rect.size.x - 2.0 * WORDS_BESIDE).max(1.0) as f32;
        let text = self.draw_words.layout(cx, 0.0, 0.0, Some(room), true, Align::default(), words);
        let top = rect.pos.y + (rect.size.y - f64::from(text.size_in_lpxs.height)) * 0.5;
        for row in &text.rows {
            let left = rect.pos.x + (rect.size.x - f64::from(row.width_in_lpxs)) * 0.5;
            let above = f64::from(row.origin_in_lpxs.y - row.ascender_in_lpxs);
            self.draw_words.draw_abs(cx, dvec2(left, top + above), row.text.trim());
        }
    }

    pub fn show(&mut self, cx: &mut Cx, path: &str) {
        self.path = path.to_string();
        self.draw_bg.redraw(cx);
    }
}

impl Widget for ChatPhoto {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.draw_bg.area()) {
            Hit::FingerHoverIn(_) if !self.full => cx.set_cursor(MouseCursor::Hand),
            Hit::FingerUp(up) if up.is_over && up.was_tap() && up.is_primary_hit() => {
                cx.widget_action(self.widget_uid(), ChatPhotoAction::Tapped(self.path.clone()));
            }
            Hit::FingerUp(up) if self.full && up.is_primary_hit() => {
                let moved = up.abs - up.abs_start;
                if moved.x.abs() > SWIPE && moved.x.abs() > 2.0 * moved.y.abs() {
                    cx.widget_action(self.widget_uid(), ChatPhotoAction::Swiped { next: moved.x < 0.0 });
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.path.is_empty() {
            return DrawStep::done();
        }
        let get = |full| PHOTOS.with_borrow_mut(|p| p.get(&(self.path.clone(), full)));
        let (rect, ready) = if self.full {
            // Starts with the small one while the sharp one is decoded.
            let ready = get(true).or_else(|| get(false));
            let area = cx.walk_turtle(walk);
            let size = ready.as_ref().map_or(dvec2(0.0, 0.0), |(_, s)| fit(*s, area.size, f64::MAX));
            (Rect { pos: area.pos + (area.size - size) * 0.5, size }, ready)
        } else if self.tile {
            let rect = cx.walk_turtle(walk);
            // Of a long row only those on screen.
            let near = rect.pos.x < cx.current_pass_size().x && rect.pos.x + rect.size.x > 0.0;
            (rect, if near { get(false) } else { None })
        } else {
            let widest = room_in_bubble(cx);
            let size = chat_size(PHOTOS.with_borrow(|p| p.sizes.get(&self.path).copied()), widest);
            let rect = cx.walk_turtle(Walk {
                width: Size::Fixed(size.x),
                height: Size::Fixed(size.y),
                ..walk
            });
            // Decode what is on screen or one screen away, not the whole history.
            let screen = cx.current_pass_size().y;
            let near = rect.pos.y < 2.0 * screen && rect.pos.y + rect.size.y > -screen;
            (rect, if near { get(false) } else { None })
        };
        let shown = if let Some((texture, _)) = &ready {
            self.draw_bg.draw_vars.set_texture(0, texture);
            1.0
        } else {
            0.0
        };
        self.draw_bg.set_uniform(cx, live_id!(shown), &[shown]);
        let part = match &ready {
            Some((_, size)) if self.tile => part_shown(*size, rect.size),
            _ => dvec2(1.0, 1.0),
        };
        self.draw_bg.set_uniform(cx, live_id!(part), &[part.x as f32, part.y as f32]);
        if self.full {
            self.draw_bg.set_uniform(cx, live_id!(radius), &[0.0]);
        }
        // A picture that can't be read has no size of its own to fill the screen with.
        let failed = ready.is_none() && PHOTOS.with_borrow(|p| p.failed(&(self.path.clone(), self.full)));
        let rect = if failed && self.full { middle_of(rect, LOADING_SIZE) } else { rect };
        self.draw_bg.draw_abs(cx, rect);
        if failed && !self.tile {
            self.say(cx, rect, &crate::i18n::tr("err_picture"));
        }
        DrawStep::done()
    }
}

/// The caption of a photo: no wider than the widest photo, and never wider than the room.
#[derive(Script, ScriptHook, Widget)]
pub struct PhotoWords {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    label: Label,
}

impl Widget for PhotoWords {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.label.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let room = room_in_bubble(cx).min(CHAT_SIZE.x);
        // Around the label, because its own margin would cut off the ends of its lines.
        let beside = walk.margin;
        cx.begin_turtle(Walk::fit(), Layout { padding: beside, ..Layout::flow_down() });
        let most = (room - beside.left - beside.right).max(1.0);
        let width = Size::Fit { min: None, max: Some(FitBound::Abs(most)) };
        let step = self.label.draw_walk(cx, scope, Walk { width, margin: Inset::default(), ..walk });
        cx.end_turtle();
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_fits_the_bubble_in_its_own_shape() {
        assert_eq!(chat_size(Some(dvec2(640.0, 480.0)), 400.0), dvec2(260.0, 195.0));
        assert_eq!(chat_size(Some(dvec2(300.0, 640.0)), 400.0), dvec2(150.0, 320.0));
        // Narrow phone: never wider than the room.
        assert_eq!(chat_size(Some(dvec2(640.0, 480.0)), 200.0).x, 200.0);
        assert_eq!(chat_size(None, 110.0), dvec2(110.0, 82.5));
    }

    #[test]
    fn a_tile_shows_the_middle_in_its_own_shape() {
        assert_eq!(part_shown(dvec2(400.0, 200.0), dvec2(50.0, 50.0)), dvec2(0.5, 1.0));
        assert_eq!(part_shown(dvec2(200.0, 400.0), dvec2(50.0, 50.0)), dvec2(1.0, 0.5));
    }

    #[test]
    fn small_picture_is_not_blown_up_but_can_be_tapped() {
        assert_eq!(chat_size(Some(dvec2(100.0, 90.0)), 400.0), dvec2(100.0, 90.0));
        assert_eq!(chat_size(Some(dvec2(8.0, 8.0)), 400.0), dvec2(72.0, 72.0));
    }
}
