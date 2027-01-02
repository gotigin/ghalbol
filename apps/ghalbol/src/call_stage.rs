//! The two people of a video call, drawn and moved by one widget.
//!
//! Each side is one quad. The planar YUV frame goes to the GPU as three byte textures and the
//! shader does the rest (colour, soft surround, round corners, shading under the buttons), so the
//! UI thread never converts pixels. A new frame of the same shape only repaints: no widget is laid
//! out again for it.
//!
//! [`Arrange`] decides where the pictures go. It is plain data, so it is tested without a window.

use ghalbol_core::host::CallPictureFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    set_type_default() do #(DrawPerson::script_shader(vm)){
        ..mod.draw.DrawQuad
        tex_y: texture_2d(float)
        tex_u: texture_2d(float)
        tex_v: texture_2d(float)
        tex_soft: texture_2d(float)

        // BT.601 full range, as the cameras deliver it.
        // A picture that is enlarged looks soft. Its edges get some of their contrast back, never more
        // than the neighbours have, so nothing glows.
        light_at: fn(at: vec2) {
            let y = self.tex_y.sample(at).x
            let a = self.tex_y.sample(at + vec2(self.dot.x, 0.0)).x
            let b = self.tex_y.sample(at - vec2(self.dot.x, 0.0)).x
            let c = self.tex_y.sample(at + vec2(0.0, self.dot.y)).x
            let d = self.tex_y.sample(at - vec2(0.0, self.dot.y)).x
            let least = min(y, min(min(a, b), min(c, d)))
            let most = max(y, max(max(a, b), max(c, d)))
            return clamp(y + (y - (a + b + c + d) * 0.25) * self.crisp, least, most)
        }

        picture_at: fn(at: vec2) {
            let y = self.light_at(at)
            let u = self.tex_u.sample(at).x - 0.5
            let v = self.tex_v.sample(at).x - 0.5
            return vec3(
                clamp(y + 1.402 * v, 0.0, 1.0)
                clamp(y - 0.3441 * u - 0.7141 * v, 0.0, 1.0)
                clamp(y + 1.772 * u, 0.0, 1.0)
            )
        }

        pixel: fn() {
            let px = self.pos * self.rect_size
            let half = self.rect_size * 0.5
            let flat = self.pos - vec2(0.5, 0.5)
            let mid = vec2(mix(flat.x, 0.0 - flat.x, self.mirror), flat.y)

            // The picture, and around it a blurred, darker copy of itself.
            let at = mid * self.fit + vec2(0.5, 0.5)
            let inside = step(0.0, at.x) * step(at.x, 1.0) * step(0.0, at.y) * step(at.y, 1.0)
            let grid = (mid * self.cover + vec2(0.5, 0.5)) * 16.0 - vec2(0.5, 0.5)
            let cell = floor(grid)
            let part = grid - cell
            let eased = part * part * (vec2(3.0, 3.0) - 2.0 * part)
            let soft = self.tex_soft.sample((cell + eased + vec2(0.5, 0.5)) / 16.0).xyz * 0.55
            let video = mix(soft, self.picture_at(at), inside)

            // No picture: a disc for the initial.
            let from_mid = px - half
            let disc = clamp(self.disc - length(from_mid) + 0.5, 0.0, 1.0)
            let ground = mix(vec3(0.106, 0.169, 0.271), vec3(0.055, 0.090, 0.157), self.pos.y)
            let plain = mix(ground, vec3(0.004, 0.514, 0.984), disc)

            let top = clamp(1.0 - px.y / max(self.shade.x, 1.0), 0.0, 1.0)
            let low = clamp(1.0 - (self.rect_size.y - px.y) / max(self.shade.y, 1.0), 0.0, 1.0)
            let lit = mix(plain, video, self.live) * (1.0 - max(top, low) * 0.75)

            let q = abs(px - half) - half + vec2(self.radius, self.radius)
            let away = length(max(q, vec2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - self.radius
            let round = step(0.5, self.radius)
            let cover = mix(1.0, clamp(0.5 - away, 0.0, 1.0), round)
            let rim = round * clamp(2.0 + away, 0.0, 1.0) * 0.3
            return vec4(mix(lit, vec3(1.0, 1.0, 1.0), rim) * cover, cover)
        }
    }

    mod.widgets.CallStageBase = #(CallStage::register_widget(vm))

    mod.widgets.CallStage = set_type_default() do mod.widgets.CallStageBase{
        width: Fill
        height: Fill
        draw_back +: { color: #0B1220 }
        draw_mark +: { color: #FFFFFF text_style.font_size: 30 }
        draw_note +: { color: #FFFFFF text_style.font_size: 10 }
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
struct DrawPerson {
    #[deref]
    draw_super: DrawQuad,
    /// Size of the quad in pictures, when the whole picture shows (see [`zoomed`]).
    #[live]
    fit: Vec2f,
    /// The same when the picture covers the quad.
    #[live]
    cover: Vec2f,
    /// Height of the shading at the top and at the bottom.
    #[live]
    shade: Vec2f,
    #[live]
    radius: f32,
    /// 1 when there is a picture, 0 for the plain tile.
    #[live]
    live: f32,
    #[live]
    disc: f32,
    /// 1 turns the picture left to right.
    #[live]
    mirror: f32,
    /// How much contrast the edges get back (see [`crispness`]).
    #[live]
    crisp: f32,
    /// One point of the picture, in pictures.
    #[live]
    dot: Vec2f,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Them,
    Me,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Side::Them => Side::Me,
            Side::Me => Side::Them,
        }
    }
}

/// What a person did to the pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallStageAction {
    #[default]
    None,
    /// Tapped the big picture: show or hide the buttons.
    Tapped,
    /// Moved the mouse over it, swapped or dragged: keep the buttons up.
    Used,
    /// Pulled the big picture down: shrink the call.
    PulledDown,
    /// Tapped the small call window: open the call again.
    Opened,
}

/// Where the small picture (or the small call window) rests: against the left or right side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dock {
    right: bool,
    /// 0 is the top of the free space, 1 the bottom.
    down: f64,
}

/// One picture on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    rect: Rect,
    radius: f64,
    /// 0 shows the whole picture, 1 fills the tile and cuts the edges.
    zoom: f64,
}

impl Pose {
    fn toward(self, end: Pose, t: f64) -> Pose {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        Pose {
            rect: Rect {
                pos: self.rect.pos + (end.rect.pos - self.rect.pos) * t,
                size: self.rect.size + (end.rect.size - self.rect.size) * t,
            },
            radius: mix(self.radius, end.radius),
            zoom: mix(self.zoom, end.zoom),
        }
    }
}

/// The space the pictures may use.
#[derive(Clone, Copy, Debug)]
struct Space {
    area: Rect,
    /// Part of `area` the small picture keeps to: clear of the buttons and the system bars.
    free: Rect,
}

/// How the person has arranged the call. Everything else follows from the screen's size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Arrange {
    big: Side,
    /// Both the same size, side by side or one above the other.
    equal: bool,
    /// That side's picture covers its whole tile (its edges may be cut) when it is a big one.
    fill: [bool; 2],
    /// The call is a small window over the rest of the app.
    small: bool,
    dock: Dock,
    small_dock: Dock,
}

impl Default for Arrange {
    fn default() -> Self {
        Self {
            big: Side::Them,
            equal: false,
            // Nothing is cut unless the person asks for it; the soft surround covers the rest.
            fill: [false; 2],
            small: false,
            dock: Dock { right: true, down: 1.0 },
            small_dock: Dock { right: true, down: 0.0 },
        }
    }
}

const GAP: f64 = 12.0;
const MOVE_SECS: f64 = 0.24;
/// Finger travel before a press on the small picture becomes a drag.
const DRAG_START: f64 = 8.0;
const PULL_DOWN: f64 = 90.0;
/// Header above and composer / tabs below stay usable next to the small call window.
const SMALL_TOP: f64 = 68.0;
const SMALL_BOTTOM: f64 = 88.0;

/// Tile for a picture of shape `aspect` (width / height) in a corner of `space`.
fn small_size(space: Vec2d, aspect: f64) -> Vec2d {
    let long = (space.x.min(space.y) * 0.42).clamp(96.0, 280.0);
    let aspect = aspect.clamp(0.4, 2.5);
    if aspect >= 1.0 {
        dvec2(long, long / aspect)
    } else {
        dvec2(long * aspect, long)
    }
}

fn docked(free: Rect, size: Vec2d, dock: Dock) -> Rect {
    let room = dvec2((free.size.x - size.x).max(0.0), (free.size.y - size.y).max(0.0));
    let x = if dock.right { room.x } else { 0.0 };
    Rect { pos: free.pos + dvec2(x, room.y * dock.down), size }
}

/// The dock a tile let go of at `rect` slides to: the nearest corner on the call screen, as in
/// other call apps. Over the app the small window keeps its height, to stay off what is read.
fn dock_for(free: Rect, rect: Rect, corners: bool) -> Dock {
    let room = (free.size.y - rect.size.y).max(1.0);
    let down = ((rect.pos.y - free.pos.y) / room).clamp(0.0, 1.0);
    Dock {
        right: rect.center().x > free.center().x,
        down: if corners { down.round() } else { down },
    }
}

/// `area` in two equal halves, split the way that shows more of the two pictures.
fn halves(area: Rect, shapes: [f64; 2]) -> [Rect; 2] {
    let split = |across: bool| {
        let step = if across { dvec2(area.size.x / 2.0, 0.0) } else { dvec2(0.0, area.size.y / 2.0) };
        [area.pos, area.pos + step].map(|pos| Rect { pos, size: area.size - step })
    };
    let shown = |rects: &[Rect; 2]| -> f64 {
        rects
            .iter()
            .zip(shapes)
            .map(|(r, aspect)| {
                let h = r.size.y.min(r.size.x / aspect);
                h * h * aspect
            })
            .sum()
    };
    let (across, above) = (split(true), split(false));
    if shown(&across) > shown(&above) { across } else { above }
}

/// Size of the tile measured in pictures: (whole picture shown, picture covers the tile).
fn zoomed(tile: Vec2d, aspect: f64) -> (Vec2d, Vec2d) {
    let ratio = tile.x / tile.y.max(1.0) / aspect;
    if ratio > 1.0 {
        (dvec2(ratio, 1.0), dvec2(1.0, 1.0 / ratio))
    } else {
        (dvec2(1.0, 1.0 / ratio), dvec2(ratio, 1.0))
    }
}

/// Contrast that edges get back. `enlarged`: pixels on the screen for one of the picture. A picture that
/// is made smaller is sharp already and would only flicker.
fn crispness(enlarged: f64) -> f32 {
    const MOST: f64 = 0.5;
    ((enlarged - 1.0) * 2.0 * MOST).clamp(0.0, MOST) as f32
}

impl Arrange {
    /// Where each side goes ([them, me]). `shapes` are the pictures' width / height.
    fn poses(&self, space: Space, shapes: [f64; 2]) -> [Pose; 2] {
        let full = |side: Side, rect| Pose {
            rect,
            radius: 0.0,
            zoom: if self.fill[side as usize] { 1.0 } else { 0.0 },
        };
        let corner = |side: Side, dock| Pose {
            rect: docked(space.free, small_size(space.area.size, shapes[side as usize]), dock),
            radius: 14.0,
            zoom: 1.0,
        };
        if self.small {
            // Only the other person shows; our own picture waits behind theirs.
            return [corner(Side::Them, self.small_dock); 2];
        }
        if self.equal {
            let [them, me] = halves(space.area, shapes);
            return [full(Side::Them, them), full(Side::Me, me)];
        }
        [Side::Them, Side::Me].map(|side| {
            if side == self.big { full(side, space.area) } else { corner(side, self.dock) }
        })
    }
}

/// Largest side taken from a peer: every GPU we run on has textures this big.
const MAX_SIDE: usize = 4096;
/// The blurred surround is this many cells square; the shader smooths between them.
const SOFT: usize = 16;

struct Planes {
    width: usize,
    height: usize,
    /// Y, U, V.
    textures: [Texture; 3],
    soft: Texture,
    /// Running averages behind `soft`, so the surround does not flicker (RGB 0..255).
    glow: Vec<[f32; 3]>,
}

impl Planes {
    fn new(cx: &mut Cx, width: usize, height: usize) -> Self {
        let sizes = plane_sizes(width, height);
        Self {
            width,
            height,
            textures: sizes.map(|(w, h)| {
                Texture::new_with_format(
                    cx,
                    TextureFormat::VecRu8 {
                        width: w,
                        height: h,
                        data: Some(vec![0; w * h]),
                        unpack_row_length: None,
                        updated: TextureUpdated::Full,
                    },
                )
            }),
            soft: Texture::new_with_format(
                cx,
                TextureFormat::VecBGRAu8_32 {
                    width: SOFT,
                    height: SOFT,
                    data: Some(vec![0xFF00_0000; SOFT * SOFT]),
                    updated: TextureUpdated::Full,
                },
            ),
            glow: Vec::new(),
        }
    }

    fn fill(&mut self, cx: &mut Cx, i420: &[u8]) {
        let mut rest = i420;
        for (texture, (w, h)) in self.textures.iter().zip(plane_sizes(self.width, self.height)) {
            let (plane, tail) = rest.split_at(w * h);
            rest = tail;
            let mut data = texture.take_vec_u8(cx);
            data.clear();
            data.extend_from_slice(plane);
            texture.put_back_vec_u8(cx, data, None);
        }
        let now = blurred(i420, self.width, self.height);
        if self.glow.len() == now.len() {
            for (old, new) in self.glow.iter_mut().zip(&now) {
                for (a, b) in old.iter_mut().zip(new) {
                    *a += (b - *a) * 0.15;
                }
            }
        } else {
            self.glow = now;
        }
        let mut cells = self.soft.take_vec_u32(cx);
        cells.clear();
        cells.extend(self.glow.iter().map(|c| {
            let [r, g, b] = c.map(|v| v.clamp(0.0, 255.0) as u32);
            0xFF00_0000 | r << 16 | g << 8 | b
        }));
        self.soft.put_back_vec_u32(cx, cells, None);
    }
}

fn plane_sizes(w: usize, h: usize) -> [(usize, usize); 3] {
    [(w, h), (w / 2, h / 2), (w / 2, h / 2)]
}

/// The picture as `SOFT` x `SOFT` colours, each averaged from a few samples and its neighbours.
/// The cost does not grow with the picture.
fn blurred(i420: &[u8], width: usize, height: usize) -> Vec<[f32; 3]> {
    const TAPS: usize = 4;
    let (cw, ch) = (width / 2, height / 2);
    let (u_at, v_at) = (width * height, width * height + cw * ch);
    let mut cells = vec![[0.0f32; 3]; SOFT * SOFT];
    for (i, cell) in cells.iter_mut().enumerate() {
        for tap in 0..TAPS * TAPS {
            let at = |cell: usize, tap: usize, len: usize| {
                (cell * TAPS + tap) * len / (SOFT * TAPS)
            };
            let x = at(i % SOFT, tap % TAPS, cw);
            let y = at(i / SOFT, tap / TAPS, ch);
            let luma = f32::from(i420[y * 2 * width + x * 2]);
            let u = f32::from(i420[u_at + y * cw + x]) - 128.0;
            let v = f32::from(i420[v_at + y * cw + x]) - 128.0;
            let rgb = [luma + 1.402 * v, luma - 0.3441 * u - 0.7141 * v, luma + 1.772 * u];
            for (sum, c) in cell.iter_mut().zip(rgb) {
                *sum += c / (TAPS * TAPS) as f32;
            }
        }
    }
    (0..SOFT * SOFT)
        .map(|i| {
            let (x, y) = ((i % SOFT) as isize, (i / SOFT) as isize);
            let mut sum = [0.0f32; 3];
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let edge = SOFT as isize - 1;
                    let near = (y + dy).clamp(0, edge) * SOFT as isize + (x + dx).clamp(0, edge);
                    for (s, c) in sum.iter_mut().zip(cells[near as usize]) {
                        *s += c / 9.0;
                    }
                }
            }
            sum
        })
        .collect()
}

struct Drag {
    side: Side,
    /// Finger position inside the tile.
    grip: Vec2d,
    /// Where the tile is, once the finger has moved far enough.
    at: Option<Vec2d>,
}

struct Moving {
    from: [Pose; 2],
    to: [Pose; 2],
    since: f64,
}

#[derive(Script, ScriptHook, Widget)]
pub struct CallStage {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    /// Its padding is the screen's safe area.
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_back: DrawColor,
    #[live]
    draw_them: DrawPerson,
    #[live]
    draw_me: DrawPerson,
    #[live]
    draw_mark: DrawText,
    #[live]
    draw_note: DrawText,
    /// The picture on top has its own list: its text must not join the one below it.
    #[new]
    top_list: DrawList2d,
    #[rust]
    arrange: Arrange,
    #[rust]
    planes: [Option<Planes>; 2],
    /// Bound while a side has no picture yet; never shown.
    #[rust]
    blank: Option<Planes>,
    /// That side's camera is on.
    #[rust]
    camera: [bool; 2],
    /// Pictures are shown at all (not on a voice call).
    #[rust]
    video: bool,
    /// Nobody has answered yet: our own picture has the screen to itself.
    #[rust]
    alone: bool,
    /// Our own picture is shown as in a mirror. Only here: the other side gets it unturned.
    #[rust]
    mirror: bool,
    #[rust]
    initial: String,
    /// Shown on the small call window.
    #[rust]
    note: String,
    /// Height of the button bars, and how much of them shows (0..1).
    #[rust]
    bars: Vec2d,
    #[rust]
    bars_shown: f64,
    #[rust]
    drag: Option<Drag>,
    #[rust]
    moving: Option<Moving>,
    #[rust]
    drawn_area: Rect,
    #[rust]
    drawn_free: Rect,
    #[rust]
    next_frame: NextFrame,
}

impl CallStage {
    /// Forget the last call: its pictures and how it was arranged.
    pub fn reset(&mut self, cx: &mut Cx) {
        self.arrange = Arrange::default();
        self.planes = [None, None];
        self.moving = None;
        self.drag = None;
        self.redraw(cx);
    }

    pub fn show(&mut self, cx: &mut Cx, side: Side, frame: &CallPictureFrame) {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let bytes: usize = plane_sizes(w, h).iter().map(|(w, h)| w * h).sum();
        if w < 2 || h < 2 || w.max(h) > MAX_SIDE || frame.i420.len() < bytes {
            return;
        }
        let slot = &mut self.planes[side as usize];
        let same = slot.as_ref().is_some_and(|p| (p.width, p.height) == (w, h));
        if !same {
            *slot = Some(Planes::new(cx, w, h));
        }
        if let Some(planes) = slot {
            planes.fill(cx, &frame.i420);
        }
        // The quads already point at these textures: painting them again is enough.
        let pass = self
            .draw_them
            .area()
            .draw_list_id()
            .and_then(|list| cx.draw_lists[list].draw_pass_id);
        match pass {
            Some(pass) if same => cx.repaint_pass(pass),
            _ => self.redraw(cx),
        }
    }

    pub fn has_picture(&self, side: Side) -> bool {
        self.planes[side as usize].is_some()
    }

    /// Who is there. Redraws only on a change.
    pub fn set_call(&mut self, cx: &mut Cx, video: bool, alone: bool, camera: [bool; 2], initial: &str) {
        if (self.video, self.alone, self.camera) != (video, alone, camera) || self.initial != initial {
            for i in 0..2 {
                if self.camera[i] != camera[i] {
                    // A camera that comes back must not start with its old picture.
                    self.planes[i] = None;
                }
            }
            self.video = video;
            self.alone = alone;
            self.camera = camera;
            self.initial = initial.to_string();
            self.redraw(cx);
        }
    }

    pub fn set_mirror(&mut self, cx: &mut Cx, mirror: bool) {
        if self.mirror != mirror {
            self.mirror = mirror;
            self.redraw(cx);
        }
    }

    pub fn set_note(&mut self, cx: &mut Cx, note: &str) {
        if self.note != note {
            self.note = note.to_string();
            if self.arrange.small {
                self.redraw(cx);
            }
        }
    }

    pub fn set_bars(&mut self, cx: &mut Cx, bars: Vec2d, shown: f64) {
        if self.bars != bars || self.bars_shown != shown {
            self.bars = bars;
            self.bars_shown = shown;
            self.redraw(cx);
        }
    }

    pub fn set_small(&mut self, cx: &mut Cx, small: bool) {
        if self.arrange.small != small {
            self.arrange.small = small;
            self.drag = None;
            self.redraw(cx);
        }
    }

    pub fn is_equal(&self) -> bool {
        self.arrange.equal
    }

    /// The side that has the screen to itself, if one has.
    fn big_side(&self) -> Option<Side> {
        if self.arrange.equal || self.arrange.small {
            None
        } else if self.alone {
            Some(Side::Me)
        } else {
            Some(self.arrange.big)
        }
    }

    /// The big picture covers the screen; `None` when no picture is the big one.
    pub fn is_filled(&self) -> Option<bool> {
        self.big_side().map(|side| self.arrange.fill[side as usize])
    }

    /// Cover the screen with the big picture, or show all of it. Each side keeps its own choice.
    pub fn toggle_fill(&mut self, cx: &mut Cx) {
        if let Some(side) = self.big_side() {
            let fill = &mut self.arrange.fill[side as usize];
            *fill = !*fill;
            self.redraw(cx);
        }
    }

    pub fn toggle_equal(&mut self, cx: &mut Cx) {
        self.arrange.equal = !self.arrange.equal;
        self.redraw(cx);
    }

    /// A finger here moves a picture, so it is not a swipe from the screen's edge.
    pub fn holds(&self, cx: &Cx, abs: Vec2d) -> bool {
        self.top_side().is_some_and(|side| self.person(side).area().rect(cx).contains(abs))
    }

    fn person(&self, side: Side) -> &DrawPerson {
        match side {
            Side::Them => &self.draw_them,
            Side::Me => &self.draw_me,
        }
    }

    /// The small picture that lies over everything else, if there is one.
    fn top_side(&self) -> Option<Side> {
        if self.arrange.small {
            Some(Side::Them)
        } else if !self.video || self.alone || self.arrange.equal {
            None
        } else {
            Some(self.arrange.big.other())
        }
    }

    fn shape(&self, side: Side) -> f64 {
        match &self.planes[side as usize] {
            Some(p) if self.video && self.camera[side as usize] => p.width as f64 / p.height as f64,
            _ if self.arrange.small => 1.0,
            _ => 0.75,
        }
    }

    fn space(&self, area: Rect) -> Space {
        let safe = self.layout.padding;
        let (top, bottom) = if self.arrange.small {
            (safe.top + SMALL_TOP, safe.bottom + SMALL_BOTTOM)
        } else {
            (
                (self.bars.x * self.bars_shown).max(safe.top) + GAP,
                (self.bars.y * self.bars_shown).max(safe.bottom) + GAP,
            )
        };
        let pos = area.pos + dvec2(safe.left + GAP, top);
        let size = area.size - dvec2(safe.left + safe.right + 2.0 * GAP, top + bottom);
        Space { area, free: Rect { pos, size: dvec2(size.x.max(1.0), size.y.max(1.0)) } }
    }

    /// The poses to draw now: `to`, or on the way there after a change.
    fn step(&mut self, cx: &mut Cx, area: Rect, to: [Pose; 2]) -> [Pose; 2] {
        let now = cx.seconds_since_app_start();
        let resized = std::mem::replace(&mut self.drawn_area, area) != area;
        let at = |m: &Moving| -> [Pose; 2] {
            let t = ((now - m.since) / MOVE_SECS).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            [0, 1].map(|i| m.from[i].toward(m.to[i], eased))
        };
        match &mut self.moving {
            Some(m) if resized => {
                m.from = to;
                m.to = to;
            }
            Some(m) if m.to != to => {
                *m = Moving { from: at(m), to, since: now };
            }
            Some(_) => {}
            None => self.moving = Some(Moving { from: to, to, since: now - MOVE_SECS }),
        }
        let Some(m) = &mut self.moving else { return to };
        let mut poses = at(m);
        if let Some(Drag { side, at: Some(pos), .. }) = &self.drag {
            // Under the finger. Letting go starts the slide from here.
            let i = *side as usize;
            poses[i] = m.to[i];
            poses[i].rect.pos = *pos;
            m.from[i] = poses[i];
            m.since = now - MOVE_SECS;
        }
        if now - m.since < MOVE_SECS {
            self.next_frame = cx.new_next_frame();
        }
        poses
    }

    fn draw_person(&mut self, cx: &mut Cx2d, side: Side, pose: Pose) {
        let i = side as usize;
        let live = self.video && self.camera[i] && self.planes[i].is_some();
        let aspect = self.shape(side);
        let small = self.arrange.small;
        let bars = self.bars;
        let shown = self.bars_shown;
        let mirror = self.mirror && side == Side::Me;
        let area = self.drawn_area;
        if !live && self.blank.is_none() {
            self.blank = Some(Planes::new(cx, 2, 2));
        }
        let picture = if live { &self.planes[i] } else { &self.blank };
        let Some(planes) = picture else { return };
        let draw = match side {
            Side::Them => &mut self.draw_them,
            Side::Me => &mut self.draw_me,
        };
        for (slot, texture) in planes.textures.iter().chain([&planes.soft]).enumerate() {
            draw.draw_vars.set_texture(slot, texture);
        }
        let (whole, cover) = zoomed(pose.rect.size, aspect);
        let fit = whole + (cover - whole) * pose.zoom;
        draw.fit = fit.into();
        let (w, h) = (planes.width as f64, planes.height as f64);
        draw.dot = dvec2(1.0 / w, 1.0 / h).into();
        draw.crisp = crispness(pose.rect.size.x * cx.current_dpi_factor() / (fit.x * w).max(1.0));
        draw.cover = cover.into();
        draw.radius = pose.radius as f32;
        draw.mirror = if mirror { 1.0 } else { 0.0 };
        draw.live = if live { 1.0 } else { 0.0 };
        let disc = (pose.rect.size.x.min(pose.rect.size.y) * 0.24).min(64.0);
        draw.disc = disc as f32;
        // Shade only where the picture runs under the buttons.
        let under_top = pose.rect.pos.y <= area.pos.y + 1.0;
        let under_low = pose.rect.pos.y + pose.rect.size.y >= area.pos.y + area.size.y - 1.0;
        let note = small && !self.note.is_empty();
        draw.shade = if small {
            vec2(0.0, if note { 40.0 } else { 0.0 })
        } else {
            vec2(
                if under_top { (bars.x * 1.5 * shown) as f32 } else { 0.0 },
                if under_low { (bars.y * 1.4 * shown) as f32 } else { 0.0 },
            )
        };
        draw.draw_abs(cx, pose.rect);

        let walk = Walk {
            abs_pos: Some(pose.rect.pos),
            ..Walk::fixed(pose.rect.size.x, pose.rect.size.y)
        };
        if !live {
            let mark = match side {
                Side::Them => self.initial.as_str(),
                Side::Me => "\u{f007}",
            };
            self.draw_mark.font_scale = (disc / 40.0) as f32;
            cx.begin_turtle(walk, Layout { align: Align { x: 0.5, y: 0.5 }, ..Layout::default() });
            self.draw_mark.draw_walk(cx, Walk::fit(), Align::default(), mark);
            cx.end_turtle();
        }
        if note {
            let layout = Layout {
                align: Align { x: 0.5, y: 1.0 },
                padding: Inset { bottom: 7.0, ..Inset::default() },
                ..Layout::default()
            };
            cx.begin_turtle(walk, layout);
            self.draw_note.draw_walk(cx, Walk::fit(), Align::default(), &self.note);
            cx.end_turtle();
        }
    }

    fn emit(&self, cx: &mut Cx, action: CallStageAction) {
        cx.widget_action(self.uid, action);
    }

    /// Presses on `side`, the picture on top when `top`.
    fn handle_side(&mut self, cx: &mut Cx, event: &Event, side: Side, top: bool) {
        match event.hits(cx, self.person(side).area()) {
            Hit::FingerDown(fe) if fe.is_primary_hit() && top => {
                self.drag = Some(Drag { side, grip: fe.abs - fe.rect.pos, at: None });
            }
            Hit::FingerMove(fe) => {
                let Some(drag) = &mut self.drag else { return };
                if drag.at.is_some() || fe.move_distance() > DRAG_START {
                    let free = self.drawn_free;
                    let limit = free.pos + free.size - fe.rect.size;
                    let to = fe.abs - drag.grip;
                    drag.at = Some(dvec2(
                        to.x.min(limit.x).max(free.pos.x),
                        to.y.min(limit.y).max(free.pos.y),
                    ));
                    self.redraw(cx);
                }
            }
            Hit::FingerUp(fe) => {
                let dragged = self.drag.take().and_then(|d| d.at);
                let small = self.arrange.small;
                if let Some(pos) = dragged {
                    let dock = dock_for(self.drawn_free, Rect { pos, size: fe.rect.size }, !small);
                    if small {
                        self.arrange.small_dock = dock;
                    } else {
                        self.arrange.dock = dock;
                        self.emit(cx, CallStageAction::Used);
                    }
                    if let Some(m) = &mut self.moving {
                        // Start the slide even when it ends where the last one did.
                        m.from[side as usize].rect.pos = pos;
                        m.since = cx.seconds_since_app_start();
                    }
                } else if fe.move_distance_up() > DRAG_START {
                    let pull = fe.abs - fe.abs_start;
                    if !small && pull.y > PULL_DOWN && pull.y > pull.x.abs() * 1.5 {
                        self.emit(cx, CallStageAction::PulledDown);
                    }
                    return;
                } else if small {
                    self.emit(cx, CallStageAction::Opened);
                } else if top {
                    self.arrange.big = side;
                    self.emit(cx, CallStageAction::Used);
                } else if self.arrange.equal {
                    self.arrange.equal = false;
                    self.arrange.big = side;
                    self.emit(cx, CallStageAction::Used);
                } else {
                    if fe.tap_count == 2 && self.video {
                        self.toggle_fill(cx);
                    }
                    self.emit(cx, CallStageAction::Tapped);
                }
                self.redraw(cx);
            }
            Hit::FingerHoverIn(_) | Hit::FingerHoverOver(_) => {
                if top {
                    cx.set_cursor(MouseCursor::Hand);
                } else {
                    cx.set_cursor(MouseCursor::Default);
                }
                if !self.arrange.small {
                    self.emit(cx, CallStageAction::Used);
                }
            }
            _ => {}
        }
    }
}

trait UpTravel {
    fn move_distance_up(&self) -> f64;
}

impl UpTravel for FingerUpEvent {
    fn move_distance_up(&self) -> f64 {
        (self.abs - self.abs_start).length()
    }
}

impl Widget for CallStage {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if self.next_frame.is_event(event).is_some() {
            self.redraw(cx);
        }
        let top = self.top_side();
        if let Some(side) = top {
            self.handle_side(cx, event, side, true);
        }
        if self.arrange.small || !self.video {
            return;
        }
        for side in [Side::Them, Side::Me] {
            if top != Some(side) && !(self.alone && side == Side::Them) {
                self.handle_side(cx, event, side, false);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let area = cx.walk_turtle(walk);
        let space = self.space(area);
        self.drawn_free = space.free;
        if !self.arrange.small {
            self.draw_back.draw_abs(cx, area);
            if !self.video {
                self.moving = None;
                return DrawStep::done();
            }
        }
        let mut arrange = self.arrange;
        if self.alone && !arrange.small {
            arrange.big = Side::Me;
            arrange.equal = false;
        }
        let to = arrange.poses(space, [self.shape(Side::Them), self.shape(Side::Me)]);
        let poses = self.step(cx, area, to);
        let top = self.top_side();
        for side in [Side::Them, Side::Me] {
            let hidden = if arrange.small { side == Side::Me } else { self.alone && side == Side::Them };
            if top != Some(side) && !hidden {
                self.draw_person(cx, side, poses[side as usize]);
            }
        }
        if let Some(side) = top {
            self.top_list.begin_always(cx);
            self.draw_person(cx, side, poses[side as usize]);
            self.top_list.end(cx);
        }
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPES: [f64; 2] = [0.75, 4.0 / 3.0];

    fn space(w: f64, h: f64) -> Space {
        Space {
            area: Rect { pos: dvec2(0.0, 0.0), size: dvec2(w, h) },
            free: Rect { pos: dvec2(12.0, 90.0), size: dvec2(w - 24.0, h - 240.0) },
        }
    }

    fn within(outer: Rect, inner: Rect) -> bool {
        let (a, b) = (outer.pos + outer.size, inner.pos + inner.size);
        inner.pos.x >= outer.pos.x - 0.01
            && inner.pos.y >= outer.pos.y - 0.01
            && b.x <= a.x + 0.01
            && b.y <= a.y + 0.01
    }

    #[test]
    fn small_picture_stays_clear_of_the_buttons_on_every_screen() {
        for (w, h) in [(320.0, 568.0), (390.0, 844.0), (800.0, 1280.0), (1280.0, 800.0), (1920.0, 1080.0)] {
            let space = space(w, h);
            for right in [false, true] {
                for down in [0.0, 0.4, 1.0] {
                    let arrange = Arrange { dock: Dock { right, down }, ..Arrange::default() };
                    let [them, me] = arrange.poses(space, SHAPES);
                    assert_eq!(them.rect, space.area);
                    assert!(within(space.free, me.rect), "{w}x{h} {right} {down}: {me:?}");
                    assert!(me.rect.size.x <= w * 0.45);
                }
            }
        }
    }

    #[test]
    fn only_enlarged_pictures_are_sharpened() {
        assert_eq!(crispness(0.3), 0.0);
        assert_eq!(crispness(1.0), 0.0);
        assert!(crispness(1.2) > 0.0);
        assert_eq!(crispness(3.0), 0.5);
    }

    #[test]
    fn swapping_exchanges_the_two_pictures() {
        let space = space(390.0, 844.0);
        let arrange = Arrange { big: Side::Me, ..Arrange::default() };
        let [them, me] = arrange.poses(space, SHAPES);
        assert_eq!(me.rect, space.area);
        assert!(within(space.free, them.rect));
        // The small tile takes the picture's own shape, so nothing of it is cut.
        assert!((them.rect.size.x / them.rect.size.y - 0.75).abs() < 0.001);
    }

    #[test]
    fn either_picture_can_cover_the_screen_and_keeps_its_own_choice() {
        for (w, h) in [(390.0, 844.0), (844.0, 390.0), (800.0, 1280.0), (1280.0, 800.0)] {
            let space = space(w, h);
            for big in [Side::Them, Side::Me] {
                // From the start all of it shows, and the quad still covers the screen.
                let pose = Arrange { big, ..Arrange::default() }.poses(space, SHAPES)[big as usize];
                assert_eq!((pose.rect, pose.zoom), (space.area, 0.0));
                let mut arrange = Arrange { big, fill: [true; 2], ..Arrange::default() };
                let pose = arrange.poses(space, SHAPES)[big as usize];
                assert_eq!((pose.rect, pose.zoom), (space.area, 1.0));
                // Covered: the screen never reaches past the picture's edge.
                let (_, cover) = zoomed(pose.rect.size, SHAPES[big as usize]);
                assert!(cover.x <= 1.0 && cover.y <= 1.0);
                arrange.fill[big.other() as usize] = false;
                assert_eq!(arrange.poses(space, SHAPES)[big as usize].zoom, 1.0);
            }
        }
    }

    #[test]
    fn equal_pictures_split_the_long_side() {
        let arrange = Arrange { equal: true, ..Arrange::default() };
        let [a, b] = arrange.poses(space(390.0, 844.0), [1.0, 1.0]);
        assert_eq!(a.rect.size, dvec2(390.0, 422.0));
        assert_eq!(b.rect.pos, dvec2(0.0, 422.0));
        let [a, b] = arrange.poses(space(1280.0, 800.0), [1.0, 1.0]);
        assert_eq!(a.rect.size, dvec2(640.0, 800.0));
        assert_eq!(b.rect.pos, dvec2(640.0, 0.0));
    }

    #[test]
    fn whole_picture_shows_unless_filled() {
        // A wide picture on a tall tile: the tile is as wide as the picture, and taller.
        let (whole, cover) = zoomed(dvec2(400.0, 800.0), 4.0 / 3.0);
        assert_eq!(whole.x, 1.0);
        assert!((whole.y - 800.0 / 300.0).abs() < 0.001);
        assert_eq!(cover.y, 1.0);
        assert!(cover.x < 1.0);
        // Same shape: both agree.
        let (whole, cover) = zoomed(dvec2(300.0, 400.0), 0.75);
        assert!((whole - cover).length() < 0.001);
    }

    #[test]
    fn a_dropped_picture_goes_to_the_nearest_corner() {
        let free = Rect { pos: dvec2(10.0, 100.0), size: dvec2(380.0, 500.0) };
        let size = dvec2(100.0, 100.0);
        let let_go = |x, y, corners| dock_for(free, Rect { pos: dvec2(x, y), size }, corners);
        assert_eq!(let_go(60.0, 250.0, true), Dock { right: false, down: 0.0 });
        assert_eq!(let_go(250.0, 400.0, true), Dock { right: true, down: 1.0 });
        // The small window over the app stays at the height it was left at.
        let dock = let_go(60.0, 300.0, false);
        assert_eq!(dock, Dock { right: false, down: 0.5 });
        assert_eq!(docked(free, size, dock).pos, dvec2(10.0, 300.0));
    }

    #[test]
    fn surround_takes_the_colour_of_the_picture() {
        let (w, h) = (64, 48);
        let mut frame = vec![200u8; w * h];
        frame.extend(vec![128u8; w * h / 2]);
        for [r, g, b] in blurred(&frame, w, h) {
            for c in [r, g, b] {
                assert!((c - 200.0).abs() < 0.5);
            }
        }
        // The smallest picture taken has one chroma sample.
        assert_eq!(blurred(&[10, 10, 10, 10, 128, 128], 2, 2).len(), SOFT * SOFT);
    }
}
