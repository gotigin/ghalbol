//! Android camera capture inside this process, via the NDK Camera2 API.
//! Frames are YUV_420_888 from `AImageReader` and converted to I420 for the encoder.

#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
#[cfg(target_os = "android")]
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "android")]
use tokio::sync::mpsc;

#[cfg(target_os = "android")]
use super::{Captured, RawVideoFrame};
#[cfg(target_os = "android")]
use super::quality::{CAP_HEIGHT, CAP_WIDTH};
#[cfg(target_os = "android")]
use super::session::VideoControls;

#[cfg(target_os = "android")]
static FRAME_TX: OnceLock<Mutex<Option<mpsc::Sender<Captured>>>> = OnceLock::new();
#[cfg(target_os = "android")]
static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Counts openings. What watches an earlier one must not close a later one. Locked while the camera
/// opens or closes.
#[cfg(target_os = "android")]
static OPENING: Mutex<u64> = Mutex::new(0);
#[cfg(target_os = "android")]
static FRAMES_RX: AtomicU64 = AtomicU64::new(0);
/// Clockwise degrees that make the current camera's frames upright on this screen.
#[cfg(target_os = "android")]
static FRAME_ROTATION: AtomicI32 = AtomicI32::new(0);
/// Of the camera that is open now.
#[cfg(target_os = "android")]
static CAMERA_CLOCK: Mutex<CameraClock> = Mutex::new(CameraClock { ahead: None });
/// A camera that gives no picture for this long has stopped. It may take a second to start.
#[cfg(target_os = "android")]
const NO_PICTURE: std::time::Duration = std::time::Duration::from_secs(3);
/// `false` = front (default), `true` = back.
#[cfg(target_os = "android")]
static PREFER_BACK: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
fn frame_tx() -> &'static Mutex<Option<mpsc::Sender<Captured>>> {
    FRAME_TX.get_or_init(|| Mutex::new(None))
}

/// Tells on our clock when the camera took a picture. Its own clock can count from anywhere, and the
/// pictures reach us after a different time each.
#[cfg(any(target_os = "android", test))]
struct CameraClock {
    /// Our clock minus the camera's, in nanoseconds, by the picture that reached us fastest.
    ahead: Option<i64>,
}

#[cfg(any(target_os = "android", test))]
impl CameraClock {
    /// A picture never takes this much longer than another: the clock was set.
    const TOO_LATE: i64 = 500_000_000;

    /// `taken`: on the camera's clock. Returns how long ago that is.
    fn age(&mut self, taken: i64, now: i64) -> std::time::Duration {
        let ahead = now.saturating_sub(taken);
        let late = self.ahead.map_or(0, |best| ahead.saturating_sub(best));
        if !(0..=Self::TOO_LATE).contains(&late) || self.ahead.is_none() {
            self.ahead = Some(ahead);
            return std::time::Duration::ZERO;
        }
        std::time::Duration::from_nanos(late as u64)
    }
}

/// Pack Android `YUV_420_888` planes into I420 (`Y` then `U` then `V`).
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn yuv420888_to_i420(
    width: u32,
    height: u32,
    y: &[u8],
    y_row: usize,
    u: &[u8],
    u_row: usize,
    u_pix: usize,
    v: &[u8],
    v_row: usize,
    v_pix: usize,
) -> Option<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || y_row < w || u_pix == 0 || v_pix == 0 {
        return None;
    }
    let y_need = y_row * (h - 1) + w;
    let uv_h = h / 2;
    let uv_w = w / 2;
    let u_need = u_row * (uv_h - 1) + (uv_w - 1) * u_pix + 1;
    let v_need = v_row * (uv_h - 1) + (uv_w - 1) * v_pix + 1;
    if y.len() < y_need || u.len() < u_need || v.len() < v_need {
        return None;
    }
    let mut out = vec![0u8; w * h + 2 * uv_w * uv_h];
    for row in 0..h {
        let src = row * y_row;
        let dst = row * w;
        out[dst..dst + w].copy_from_slice(&y[src..src + w]);
    }
    let u_off = w * h;
    let v_off = u_off + uv_w * uv_h;
    for row in 0..uv_h {
        for col in 0..uv_w {
            out[u_off + row * uv_w + col] = u[row * u_row + col * u_pix];
            out[v_off + row * uv_w + col] = v[row * v_row + col * v_pix];
        }
    }
    Some(out)
}

/// Clockwise rotation that makes a sensor image upright on a screen turned by `display` degrees.
#[cfg(any(target_os = "android", test))]
pub(crate) fn upright_rotation(front: bool, sensor: i32, display: i32) -> i32 {
    let turn = if front { sensor + display } else { sensor - display };
    turn.rem_euclid(360)
}

/// Rotate a tight I420 image clockwise by 0, 90, 180 or 270 degrees.
#[cfg(any(target_os = "android", test))]
fn rotate_i420(width: u32, height: u32, data: Vec<u8>, degrees: i32) -> (u32, u32, Vec<u8>) {
    fn plane(src: &[u8], w: usize, h: usize, degrees: i32, dst: &mut [u8]) {
        // Small tiles keep both sides in the CPU cache; whole rows would miss on every pixel.
        const TILE: usize = 16;
        for ty in (0..h).step_by(TILE) {
            for tx in (0..w).step_by(TILE) {
                for y in ty..(ty + TILE).min(h) {
                    for x in tx..(tx + TILE).min(w) {
                        let at = match degrees {
                            90 => x * h + (h - 1 - y),
                            180 => (h - 1 - y) * w + (w - 1 - x),
                            _ => (w - 1 - x) * h + y,
                        };
                        dst[at] = src[y * w + x];
                    }
                }
            }
        }
    }
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (w / 2, h / 2);
    if !matches!(degrees, 90 | 180 | 270) || data.len() != w * h + 2 * cw * ch {
        return (width, height, data);
    }
    let mut out = vec![0u8; data.len()];
    let (u, v) = (w * h, w * h + cw * ch);
    plane(&data[..u], w, h, degrees, &mut out[..u]);
    plane(&data[u..v], cw, ch, degrees, &mut out[u..v]);
    plane(&data[v..], cw, ch, degrees, &mut out[v..]);
    if degrees == 180 {
        (width, height, out)
    } else {
        (height, width, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_i420_clockwise() {
        let src = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 10, 11, 20, 21];
        let (w, h, out) = rotate_i420(4, 2, src.clone(), 90);
        assert_eq!((w, h), (2, 4));
        assert_eq!(out, [5, 1, 6, 2, 7, 3, 8, 4, 10, 11, 20, 21]);
        let (w, h, out) = rotate_i420(4, 2, src.clone(), 270);
        assert_eq!((w, h), (2, 4));
        assert_eq!(out, [4, 8, 3, 7, 2, 6, 1, 5, 11, 10, 21, 20]);
        let (w, h, out) = rotate_i420(4, 2, src.clone(), 180);
        assert_eq!((w, h), (4, 2));
        assert_eq!(out, [8, 7, 6, 5, 4, 3, 2, 1, 11, 10, 21, 20]);
        assert_eq!(rotate_i420(4, 2, src.clone(), 0), (4, 2, src));
    }

    #[test]
    fn upright_rotation_follows_lens_and_screen() {
        // Typical phone, held upright then turned to landscape.
        assert_eq!(upright_rotation(true, 270, 0), 270);
        assert_eq!(upright_rotation(false, 90, 0), 90);
        assert_eq!(upright_rotation(true, 270, 90), 0);
        assert_eq!(upright_rotation(false, 90, 90), 0);
        assert_eq!(upright_rotation(false, 90, 270), 180);
    }

    #[test]
    fn camera_clock_ignores_how_late_a_picture_reached_us() {
        let mut clock = CameraClock { ahead: None };
        let ms = 1_000_000;
        let start = 7_000_000 * ms;
        for i in 0..50 {
            let taken = start + 33 * ms * i;
            let late = (i * 7 % 20) * ms;
            let age = clock.age(taken, 1_000 * ms + 33 * ms * i + late);
            assert_eq!(age.as_nanos() as i64, late);
        }
        // Another camera, or the clock was set.
        assert!(clock.age(5, 9_000 * ms).is_zero());
        assert!(clock.age(start * 2, 9_033 * ms).is_zero());
    }

    #[test]
    fn planar_yuv_packs_to_i420() {
        let y = [1u8, 2, 3, 4];
        let u = [5u8];
        let v = [6u8];
        let out = yuv420888_to_i420(2, 2, &y, 2, &u, 1, 1, &v, 1, 1).unwrap();
        assert_eq!(&out[..4], &[1, 2, 3, 4]);
        assert_eq!(out[4], 5);
        assert_eq!(out[5], 6);
    }

    #[test]
    fn semi_planar_chroma_uses_pixel_stride() {
        let y = [9u8, 8, 7, 6];
        let uv = [1u8, 2];
        let out = yuv420888_to_i420(2, 2, &y, 2, &uv, 2, 2, &uv[1..], 2, 2).unwrap();
        assert_eq!(out[4], 1);
        assert_eq!(out[5], 2);
    }
}

#[cfg(target_os = "android")]
mod ndk_camera {
    use std::os::raw::c_void;
    use std::sync::{Mutex, OnceLock};

    use crate::android_camera::{
        AImage, AImage_delete, AImage_getPlaneData, AImage_getPlanePixelStride,
        AImage_getPlaneRowStride, AImage_getTimestamp, AImageReader, AImageReader_acquireLatestImage, Camera, Facing,
    };

    use super::*;

    static LIVE: OnceLock<Mutex<Option<Camera>>> = OnceLock::new();

    fn live() -> &'static Mutex<Option<Camera>> {
        LIVE.get_or_init(|| Mutex::new(None))
    }

    unsafe extern "C" fn on_image(_ctx: *mut c_void, reader: *mut AImageReader) {
        unsafe {
        if !CAPTURE_ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let mut image = std::ptr::null_mut();
        if AImageReader_acquireLatestImage(reader, &mut image) != 0 || image.is_null() {
            return;
        }
        let arrived = std::time::Instant::now();
        let mut taken = 0i64;
        let age = if AImage_getTimestamp(image, &mut taken) == 0 && taken > 0 {
            let now = arrived.saturating_duration_since(crate::call_video::playout::app_clock_start());
            CAMERA_CLOCK.lock().unwrap_or_else(|e| e.into_inner()).age(taken, now.as_nanos() as i64)
        } else {
            std::time::Duration::ZERO
        };
        let frame = read_i420(image);
        AImage_delete(image);
        let Some(frame) = frame else {
            return;
        };
        if let Ok(guard) = frame_tx().lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.try_send(Captured { frame, at: arrived.checked_sub(age).unwrap_or(arrived) });
                let n = FRAMES_RX.fetch_add(1, Ordering::Relaxed) + 1;
                if n == 1 {
                    crate::p2p::native_log::info("call_video", "android camera first frame");
                }
            }
        }
        }
    }

    fn read_i420(image: *mut AImage) -> Option<RawVideoFrame> {
        unsafe {
        let mut y_ptr = std::ptr::null_mut();
        let mut u_ptr = std::ptr::null_mut();
        let mut v_ptr = std::ptr::null_mut();
        let mut y_len = 0;
        let mut u_len = 0;
        let mut v_len = 0;
        let mut y_row = 0;
        let mut u_row = 0;
        let mut v_row = 0;
        let mut u_pix = 0;
        let mut v_pix = 0;
        if AImage_getPlaneData(image, 0, &mut y_ptr, &mut y_len) != 0
            || AImage_getPlaneData(image, 1, &mut u_ptr, &mut u_len) != 0
            || AImage_getPlaneData(image, 2, &mut v_ptr, &mut v_len) != 0
            || AImage_getPlaneRowStride(image, 0, &mut y_row) != 0
            || AImage_getPlaneRowStride(image, 1, &mut u_row) != 0
            || AImage_getPlaneRowStride(image, 2, &mut v_row) != 0
            || AImage_getPlanePixelStride(image, 1, &mut u_pix) != 0
            || AImage_getPlanePixelStride(image, 2, &mut v_pix) != 0
        {
            return None;
        }
        if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() {
            return None;
        }
        let y = std::slice::from_raw_parts(y_ptr, y_len.max(0) as usize);
        let u = std::slice::from_raw_parts(u_ptr, u_len.max(0) as usize);
        let v = std::slice::from_raw_parts(v_ptr, v_len.max(0) as usize);
        let data = yuv420888_to_i420(
            CAP_WIDTH,
            CAP_HEIGHT,
            y,
            y_row.max(0) as usize,
            u,
            u_row.max(0) as usize,
            u_pix.max(1) as usize,
            v,
            v_row.max(0) as usize,
            v_pix.max(1) as usize,
        )?;
        let (width, height, data) = rotate_i420(
            CAP_WIDTH,
            CAP_HEIGHT,
            data,
            FRAME_ROTATION.load(Ordering::Relaxed),
        );
        Some(RawVideoFrame {
            width,
            height,
            data,
        })
        }
    }

    pub fn start() -> Result<(), String> {
        stop();
        CAMERA_CLOCK.lock().unwrap_or_else(|e| e.into_inner()).ahead = None;
        let facing = if PREFER_BACK.load(Ordering::Relaxed) {
            Facing::Back
        } else {
            Facing::Front
        };
        let camera = Camera::open(facing, CAP_WIDTH as i32, CAP_HEIGHT as i32, true, on_image)?;
        if let Ok(mut g) = live().lock() {
            *g = Some(camera);
        }
        update_rotation();
        Ok(())
    }

    /// Match frame rotation to how the screen is turned now.
    pub fn update_rotation() {
        let lens = live()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|c| (c.front, c.sensor_orientation)));
        if let Some((front, sensor)) = lens {
            // Keep the last rotation when the screen cannot be asked.
            if let Some(display) = crate::android_camera::display_rotation_degrees() {
                FRAME_ROTATION.store(upright_rotation(front, sensor, display), Ordering::Relaxed);
            }
        }
    }

    pub fn is_lost() -> bool {
        live().lock().is_ok_and(|g| g.as_ref().is_none_or(Camera::is_lost))
    }

    pub fn stop() {
        // Take under the lock; the camera tears down when dropped outside it.
        let camera = live().lock().ok().and_then(|mut g| g.take());
        drop(camera);
    }
}

/// The camera that faces the person is the one in use.
#[cfg(target_os = "android")]
pub fn front_camera() -> bool {
    !PREFER_BACK.load(Ordering::Relaxed)
}

/// Toggle front/back camera while a video call capture is active.
#[cfg(target_os = "android")]
pub fn flip_camera() -> Result<(), String> {
    if !CAPTURE_ACTIVE.load(Ordering::Relaxed) {
        return Err("No active video camera to flip".into());
    }
    let _opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    let next = !PREFER_BACK.load(Ordering::Relaxed);
    PREFER_BACK.store(next, Ordering::Relaxed);
    ndk_camera::start().map_err(|e| {
        // Go on with the camera that worked. Should that fail too, the watch in `spawn` sees it.
        PREFER_BACK.store(!next, Ordering::Relaxed);
        if let Err(e) = ndk_camera::start() {
            crate::p2p::native_log::warn("call_video", format!("camera after a failed flip: {e}"));
        }
        e
    })
}

/// Start camera capture. Desktop uses nokhwa; Android uses the NDK camera.
#[cfg(target_os = "android")]
pub fn spawn(controls: VideoControls) -> Result<mpsc::Receiver<Captured>, String> {
    let (tx, rx) = mpsc::channel::<Captured>(4);
    let mut opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    *opening += 1;
    let mine = *opening;
    FRAMES_RX.store(0, Ordering::Relaxed);
    if let Ok(mut g) = frame_tx().lock() {
        *g = Some(tx);
    }
    CAPTURE_ACTIVE.store(true, Ordering::Relaxed);
    if let Err(e) = ndk_camera::start() {
        CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
        return Err(e);
    }
    drop(opening);
    tokio::spawn(async move {
        let (mut seen, mut seen_at) = (0, std::time::Instant::now());
        while !controls.is_stopped() {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let frames = FRAMES_RX.load(Ordering::Relaxed);
            if frames != seen {
                (seen, seen_at) = (frames, std::time::Instant::now());
            }
            // A flip closes one camera before the other opens: look only between flips.
            let lost = {
                let _opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
                ndk_camera::is_lost()
            };
            if lost || seen_at.elapsed() > NO_PICTURE {
                crate::p2p::native_log::warn("call_video", format!("camera stopped after {frames} pictures"));
                // The receiver sees the end and opens the camera again, the same one.
                close_capture(mine);
                return;
            }
            ndk_camera::update_rotation();
        }
        // The next time starts with the front camera again.
        if close_capture(mine) {
            PREFER_BACK.store(false, Ordering::Relaxed);
        }
    });
    Ok(rx)
}

#[cfg(target_os = "android")]
fn close_capture(opened: u64) -> bool {
    let opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    if *opening != opened {
        return false;
    }
    CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
    FRAMES_RX.store(0, Ordering::Relaxed);
    ndk_camera::stop();
    if let Ok(mut g) = frame_tx().lock() {
        g.take();
    }
    true
}

