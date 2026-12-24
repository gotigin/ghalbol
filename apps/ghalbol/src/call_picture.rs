//! One live camera picture on the call screen.
//!
//! The planar YUV frame goes to the GPU as three byte textures and the shader turns it into
//! colour, so the UI thread never converts pixels. The whole picture is always shown in its true
//! shape: fitted inside the widget, never cropped or stretched.

use ghalbol_core::host::CallPictureFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    mod.widgets.CallPictureBase = #(CallPicture::register_widget(vm))

    mod.widgets.CallPicture = set_type_default() do mod.widgets.CallPictureBase{
        width: Fill
        height: Fill
        draw_bg +: {
            tex_y: texture_2d(float)
            tex_u: texture_2d(float)
            tex_v: texture_2d(float)
            // BT.601 full range, as the cameras deliver it.
            pixel: fn() {
                let y = self.tex_y.sample(self.pos).x
                let u = self.tex_u.sample(self.pos).x - 0.5
                let v = self.tex_v.sample(self.pos).x - 0.5
                let r = clamp(y + 1.402 * v, 0.0, 1.0)
                let g = clamp(y - 0.3441 * u - 0.7141 * v, 0.0, 1.0)
                let b = clamp(y + 1.772 * u, 0.0, 1.0)
                return vec4(r, g, b, 1.0)
            }
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct CallPicture {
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
    /// Where the picture sits when it is smaller than the widget (0..1).
    #[live(vec2(0.5, 0.5))]
    place: Vec2f,
    #[rust]
    planes: Option<Planes>,
}

/// Largest side taken from a peer: every GPU we run on has textures this big.
const MAX_SIDE: usize = 4096;

struct Planes {
    width: usize,
    height: usize,
    /// Y, U, V.
    textures: [Texture; 3],
}

impl CallPicture {
    pub fn clear(&mut self, cx: &mut Cx) {
        self.planes = None;
        self.draw_bg.redraw(cx);
    }

    pub fn show(&mut self, cx: &mut Cx, frame: &CallPictureFrame) {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let sizes = [(w, h), (w / 2, h / 2), (w / 2, h / 2)];
        if w < 2 || h < 2 || w.max(h) > MAX_SIDE
            || frame.i420.len() < sizes.iter().map(|(w, h)| w * h).sum() {
            return;
        }
        if !self.planes.as_ref().is_some_and(|p| (p.width, p.height) == (w, h)) {
            self.planes = Some(Planes {
                width: w,
                height: h,
                textures: sizes.map(|(w, h)| {
                    Texture::new_with_format(
                        cx,
                        TextureFormat::VecRu8 {
                            width: w,
                            height: h,
                            data: Some(Vec::new()),
                            unpack_row_length: None,
                            updated: TextureUpdated::Empty,
                        },
                    )
                }),
            });
        }
        if let Some(planes) = &self.planes {
            let mut rest = frame.i420.as_slice();
            for (texture, (w, h)) in planes.textures.iter().zip(sizes) {
                let (plane, tail) = rest.split_at(w * h);
                rest = tail;
                let mut data = texture.take_vec_u8(cx);
                data.clear();
                data.extend_from_slice(plane);
                texture.put_back_vec_u8(cx, data, None);
            }
        }
        self.draw_bg.redraw(cx);
    }
}

/// Largest rectangle of the picture's shape inside `area`, at `place` in the space left over.
fn fitted(area: Rect, width: usize, height: usize, place: DVec2) -> Rect {
    let picture = dvec2(width as f64, height as f64);
    let scale = (area.size.x / picture.x).min(area.size.y / picture.y);
    let size = picture * scale;
    let left = area.size - size;
    Rect {
        pos: area.pos + dvec2(left.x * place.x, left.y * place.y),
        size,
    }
}

impl Widget for CallPicture {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let area = cx.walk_turtle(walk);
        if let Some(p) = &self.planes {
            for (i, texture) in p.textures.iter().enumerate() {
                self.draw_bg.draw_vars.set_texture(i, texture);
            }
            let place = dvec2(self.place.x as f64, self.place.y as f64);
            self.draw_bg.draw_abs(cx, fitted(area, p.width, p.height, place));
        }
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_is_never_cropped_or_stretched() {
        let area = Rect {
            pos: dvec2(10.0, 20.0),
            size: dvec2(400.0, 800.0),
        };
        let wide = fitted(area, 640, 480, dvec2(0.5, 0.5));
        assert_eq!(wide.size, dvec2(400.0, 300.0));
        assert_eq!(wide.pos, dvec2(10.0, 270.0));
        let tall = fitted(area, 480, 1920, dvec2(1.0, 0.0));
        assert_eq!(tall.size, dvec2(200.0, 800.0));
        assert_eq!(tall.pos, dvec2(210.0, 20.0));
    }
}
