//! The camera of the page that takes a photo for a chat.
//!
//! One stream serves both: a small copy of its pictures for the screen, and at a press of the button
//! the next whole one as the photo. The photo goes straight into the app's encrypted storage, never
//! into the gallery, and says nothing about the place or the device.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use image::codecs::jpeg::JpegEncoder;

/// Pictures for the screen are at most this long.
const SCREEN_SIDE: usize = 1024;
/// Of a photo. At this quality one of three megapixels fits into the mailbox.
const QUALITY: u8 = 88;

/// A picture for the screen, upright, and mirrored when the lens faces the person.
pub struct CameraPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Changes with every opening and closing, so that nothing late of an earlier one is used.
static ROUND: AtomicU64 = AtomicU64::new(0);
static PICTURE: Mutex<Option<Result<CameraPicture, String>>> = Mutex::new(None);
/// The namespace a photo is wanted for.
static WANTED: Mutex<Option<String>> = Mutex::new(None);
/// The namespace and the path of the photo.
static TAKEN: Mutex<Option<(String, Result<String, String>)>> = Mutex::new(None);
static LIVE: Mutex<Option<device::Stream>> = Mutex::new(None);

fn lock<T>(slot: &'static Mutex<T>) -> MutexGuard<'static, T> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

/// Open the camera, or change to the other one. Returns at once; [`picture`] says how it went.
pub fn open(front: bool) {
    let round = forget();
    run(move || {
        let mut live = lock(&LIVE);
        // The earlier one is closed first: most devices run one camera at a time.
        *live = None;
        if ROUND.load(Ordering::SeqCst) != round {
            return;
        }
        match device::Stream::open(front, round) {
            Ok(stream) => *live = Some(stream),
            Err(e) => *lock(&PICTURE) = Some(Err(e)),
        }
    });
}

/// Close the camera. A photo that nobody asked for with [`taken`] is removed.
pub fn close() {
    let round = forget();
    run(move || {
        let mut live = lock(&LIVE);
        if ROUND.load(Ordering::SeqCst) == round {
            *live = None;
        }
    });
}

fn forget() -> u64 {
    let round = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&WANTED) = None;
    if let Some((ns, Ok(path))) = lock(&TAKEN).take() {
        drop_photo(&ns, &path);
    }
    *lock(&PICTURE) = None;
    round
}

fn run(work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name("ghalbol-photo-camera".into()).spawn(work) {
        *lock(&PICTURE) = Some(Err(format!("camera thread: {e}")));
    }
}

/// The newest picture for the screen, once, or why there is none.
pub fn picture() -> Option<Result<CameraPicture, String>> {
    lock(&PICTURE).take()
}

/// Take the next picture as a photo. [`taken`] gives it.
pub fn take(app_namespace: &str) {
    *lock(&WANTED) = Some(app_namespace.to_string());
}

/// The photo, once: its path for `send_attachment`.
pub fn taken() -> Option<Result<String, String>> {
    lock(&TAKEN).take().map(|(_, photo)| photo)
}

fn drop_photo(ns: &str, path: &str) {
    if let Err(e) = crate::attach_v1::drop_staged_file(ns, path) {
        crate::host::log_warning("Camera", &format!("a photo that was not sent is still kept: {e}"));
    }
}

/// A picture as cameras give it: brightness for each point, color for each four, full range.
struct Planes<'a> {
    width: usize,
    height: usize,
    y: &'a [u8],
    y_row: usize,
    u: &'a [u8],
    v: &'a [u8],
    color_row: usize,
    color_step: usize,
}

impl Planes<'_> {
    fn is_whole(&self) -> bool {
        let (cw, ch) = (self.width / 2, self.height / 2);
        let color = (ch.max(1) - 1) * self.color_row + (cw.max(1) - 1) * self.color_step + 1;
        cw > 0
            && ch > 0
            && self.y_row >= self.width
            && self.y.len() >= (self.height - 1) * self.y_row + self.width
            && self.u.len() >= color
            && self.v.len() >= color
    }

    /// Every `step`th point, turned clockwise by `turn` degrees and then mirrored, with `N` bytes
    /// a point: red, green, blue, and 255 if there is a fourth.
    fn points<const N: usize>(&self, step: usize, turn: i32, mirror: bool) -> (u32, u32, Vec<u8>) {
        // Even, so that every four points still have their color.
        let (w, h) = ((self.width & !1) / step, (self.height & !1) / step);
        let (out_w, out_h) = if matches!(turn, 90 | 270) { (h, w) } else { (w, h) };
        let mut out = vec![255u8; out_w * out_h * N];
        for (row, line) in out.chunks_exact_mut(out_w * N).enumerate() {
            for (col, point) in line.chunks_exact_mut(N).enumerate() {
                let col = if mirror { out_w - 1 - col } else { col };
                let (x, y) = match turn {
                    90 => (row, h - 1 - col),
                    180 => (w - 1 - col, h - 1 - row),
                    270 => (w - 1 - row, col),
                    _ => (col, row),
                };
                let (x, y) = (x * step, y * step);
                let color = (y / 2) * self.color_row + (x / 2) * self.color_step;
                let luma = i32::from(self.y[y * self.y_row + x]) << 10;
                let (u, v) = (i32::from(self.u[color]) - 128, i32::from(self.v[color]) - 128);
                // BT.601 in 1/1024.
                point[0] = ((luma + 1436 * v) >> 10).clamp(0, 255) as u8;
                point[1] = ((luma - 352 * u - 731 * v) >> 10).clamp(0, 255) as u8;
                point[2] = ((luma + 1815 * u) >> 10).clamp(0, 255) as u8;
            }
        }
        (out_w as u32, out_h as u32, out)
    }
}

/// A picture came from the camera of `round`. `turn` brings it upright on the screen, `photo_turn`
/// in a photo: the screen may stay as it is while the phone is held sideways.
fn arrived(round: u64, planes: &Planes, turn: i32, photo_turn: i32, front: bool) {
    if ROUND.load(Ordering::SeqCst) != round || !planes.is_whole() {
        return;
    }
    if let Some(ns) = lock(&WANTED).take() {
        // Not mirrored: writing in the photo can be read.
        let (width, height, rgb) = planes.points::<3>(1, photo_turn, false);
        let started = std::thread::Builder::new()
            .name("ghalbol-photo".into())
            .spawn(move || keep(round, ns, width, height, &rgb));
        if let Err(e) = started {
            *lock(&TAKEN) = Some((String::new(), Err(e.to_string())));
        }
    }
    // The screen has not shown the last one yet: it would only cost work.
    if lock(&PICTURE).is_some() {
        return;
    }
    let step = planes.width.max(planes.height).div_ceil(SCREEN_SIDE);
    let (width, height, rgba) = planes.points::<4>(step, turn, front);
    let mut picture = lock(&PICTURE);
    if ROUND.load(Ordering::SeqCst) == round {
        *picture = Some(Ok(CameraPicture { width, height, rgba }));
    }
}

fn keep(round: u64, ns: String, width: u32, height: u32, rgb: &[u8]) {
    let mut jpeg = Vec::new();
    let photo = JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
        .encode(rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("camera picture: {e}"))
        .and_then(|()| {
            let name = chrono::Local::now().format("photo-%Y%m%d-%H%M%S.jpg").to_string();
            crate::attach_v1::keep_to_send(&ns, &name, &mut jpeg.as_slice())
        })
        .map(|path| path.display().to_string());
    let mut taken = lock(&TAKEN);
    if ROUND.load(Ordering::SeqCst) == round {
        *taken = Some((ns, photo));
    } else if let Ok(path) = photo {
        drop_photo(&ns, &path);
    }
}

#[cfg(target_os = "android")]
mod device {
    use std::os::raw::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

    use super::Planes;
    use crate::android_camera::{
        AImage, AImage_delete, AImage_getPlaneData, AImage_getPlanePixelStride, AImage_getPlaneRowStride,
        AImageReader, AImageReader_acquireLatestImage, Camera, Facing, photo_size,
    };
    use crate::android_held::Watch;

    // The camera's callback gets no word from us, and there is one stream at a time.
    static ROUND: AtomicU64 = AtomicU64::new(0);
    static FRONT: AtomicBool = AtomicBool::new(false);
    static SENSOR: AtomicI32 = AtomicI32::new(0);
    static WIDTH: AtomicI32 = AtomicI32::new(0);
    static HEIGHT: AtomicI32 = AtomicI32::new(0);
    static SCREEN: AtomicI32 = AtomicI32::new(0);
    static HELD: Mutex<Option<Watch>> = Mutex::new(None);

    pub(super) struct Stream {
        _camera: Camera,
    }

    impl Stream {
        pub(super) fn open(front: bool, round: u64) -> Result<Self, String> {
            let facing = if front { Facing::Front } else { Facing::Back };
            let (width, height) = photo_size(facing);
            WIDTH.store(width, Ordering::SeqCst);
            HEIGHT.store(height, Ordering::SeqCst);
            ROUND.store(0, Ordering::SeqCst);
            let camera = Camera::open(facing, width, height, false, on_image)?;
            FRONT.store(camera.front, Ordering::SeqCst);
            SENSOR.store(camera.sensor_orientation, Ordering::SeqCst);
            look_at_screen();
            *super::lock(&HELD) = Some(Watch::start());
            ROUND.store(round, Ordering::SeqCst);
            Ok(Self { _camera: camera })
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            *super::lock(&HELD) = None;
        }
    }

    /// How the screen is turned now; the last answer stays when it cannot be asked.
    pub(super) fn look_at_screen() {
        if let Some(turned) = crate::android_camera::display_rotation_degrees() {
            SCREEN.store(turned, Ordering::SeqCst);
        }
    }

    unsafe extern "C" fn on_image(_: *mut c_void, reader: *mut AImageReader) {
        let mut image = std::ptr::null_mut();
        unsafe {
            if AImageReader_acquireLatestImage(reader, &mut image) != 0 || image.is_null() {
                return;
            }
            if let Some(planes) = planes(image) {
                let front = FRONT.load(Ordering::SeqCst);
                let screen = SCREEN.load(Ordering::SeqCst);
                let held = super::lock(&HELD).as_ref().and_then(Watch::degrees).unwrap_or(screen);
                let upright = |turned| crate::call_video::upright_rotation(front, SENSOR.load(Ordering::SeqCst), turned);
                super::arrived(ROUND.load(Ordering::SeqCst), &planes, upright(screen), upright(held), front);
            }
            AImage_delete(image);
        }
    }

    /// The parts of `image`, valid until it is deleted.
    unsafe fn planes<'a>(image: *mut AImage) -> Option<Planes<'a>> {
        let part = |at| unsafe {
            let (mut data, mut len, mut row, mut step) = (std::ptr::null_mut(), 0, 0, 0);
            let there = AImage_getPlaneData(image, at, &mut data, &mut len) == 0
                && AImage_getPlaneRowStride(image, at, &mut row) == 0
                && AImage_getPlanePixelStride(image, at, &mut step) == 0
                && !data.is_null()
                && len > 0;
            there.then(|| (std::slice::from_raw_parts(data, len as usize), row.max(0) as usize, step.max(1) as usize))
        };
        let (y, y_row, _) = part(0)?;
        let (u, color_row, color_step) = part(1)?;
        let (v, ..) = part(2)?;
        Some(Planes {
            width: WIDTH.load(Ordering::SeqCst) as usize,
            height: HEIGHT.load(Ordering::SeqCst) as usize,
            y,
            y_row,
            u,
            v,
            color_row,
            color_step,
        })
    }
}

#[cfg(target_os = "ios")]
mod device {
    use super::Planes;
    use crate::ios_camera::{Camera, Picture, Use};

    pub(super) struct Stream(Camera);

    impl Stream {
        pub(super) fn open(front: bool, round: u64) -> Result<Self, String> {
            let arrived = move |picture: &Picture| {
                let planes = Planes {
                    width: picture.width,
                    height: picture.height,
                    y: picture.y,
                    y_row: picture.y_row,
                    u: picture.color,
                    v: &picture.color[1..],
                    color_row: picture.color_row,
                    color_step: 2,
                };
                super::arrived(round, &planes, 0, 0, front);
            };
            Camera::open(front, Use::Photo, Box::new(arrived)).map(Self)
        }
    }

    pub(super) fn look_at_screen() {
        // Not while a camera opens: this comes from the thread that draws.
        if let Ok(live) = super::LIVE.try_lock()
            && let Some(Stream(camera)) = &*live
        {
            camera.turn_with_screen();
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod device {
    use super::Planes;
    use crate::call_video::{RawVideoFrame, VideoControls, spawn_camera_capture};

    pub(super) struct Stream {
        controls: VideoControls,
        reader: Option<std::thread::JoinHandle<()>>,
    }

    impl Stream {
        /// A computer has one camera, and it faces the person.
        pub(super) fn open(_front: bool, round: u64) -> Result<Self, String> {
            let controls = VideoControls::new();
            let mut frames = spawn_camera_capture(controls.clone())?;
            let reader = std::thread::Builder::new()
                .name("ghalbol-photo-frames".into())
                .spawn(move || {
                    while let Some(frame) = frames.blocking_recv() {
                        super::arrived(round, &planes(&frame.frame), 0, 0, true);
                    }
                })
                .map_err(|e| format!("camera thread: {e}"))?;
            Ok(Self { controls, reader: Some(reader) })
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            self.controls.request_stop();
            // The frames end when the camera is closed.
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    pub(super) fn planes(frame: &RawVideoFrame) -> Planes<'_> {
        let (width, height) = (frame.width as usize, frame.height as usize);
        let color = (width / 2) * (height / 2);
        let at = |n: usize| &frame.data[(width * height + n * color).min(frame.data.len())..];
        Planes { width, height, y: &frame.data, y_row: width, u: at(0), v: at(1), color_row: width / 2, color_step: 1 }
    }
}

/// The screen may have been turned. Cheap enough to be asked a few times a second.
pub fn look_at_screen() {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    device::look_at_screen();
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use crate::call_video::RawVideoFrame;

    fn frame(width: u32, height: u32, data: &[u8]) -> RawVideoFrame {
        RawVideoFrame { width, height, data: data.to_vec() }
    }

    #[test]
    fn a_picture_is_turned_upright_and_mirrored() {
        // Four by two, without color.
        let gray = frame(4, 2, &[1, 2, 3, 4, 5, 6, 7, 8, 128, 128, 128, 128]);
        let reds = |turn, mirror| {
            let (w, h, rgb) = device::planes(&gray).points::<3>(1, turn, mirror);
            (w, h, rgb.chunks(3).map(|p| p[0]).collect::<Vec<_>>())
        };
        assert_eq!(reds(0, false), (4, 2, vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(reds(90, false), (2, 4, vec![5, 1, 6, 2, 7, 3, 8, 4]));
        assert_eq!(reds(180, false), (4, 2, vec![8, 7, 6, 5, 4, 3, 2, 1]));
        assert_eq!(reds(270, false), (2, 4, vec![4, 8, 3, 7, 2, 6, 1, 5]));
        assert_eq!(reds(90, true), (2, 4, vec![1, 5, 2, 6, 3, 7, 4, 8]));
    }

    #[test]
    fn colors_come_out_right_and_smaller_pictures_keep_them() {
        // Red in full-range BT.601.
        let mut red = vec![76u8; 64];
        red.extend([85u8; 16]);
        red.extend([255u8; 16]);
        let red = frame(8, 8, &red);
        let (w, h, rgba) = device::planes(&red).points::<4>(3, 0, false);
        assert_eq!((w, h, rgba.len()), (2, 2, 16));
        for point in rgba.chunks(4) {
            assert!(point[0] > 250 && point[1] < 5 && point[2] < 5 && point[3] == 255, "{point:?}");
        }
    }

    #[test]
    fn a_picture_with_a_part_missing_is_left_out() {
        let full = vec![0u8; 4 * 4 + 8];
        assert!(device::planes(&frame(4, 4, &full)).is_whole());
        assert!(!device::planes(&frame(4, 4, &full[..20])).is_whole());
        assert!(!device::planes(&frame(0, 0, &[])).is_whole());
    }

    #[test]
    fn a_photo_is_kept_encrypted_and_one_that_comes_too_late_is_removed() {
        let _serial = crate::app_paths::test_storage_isolation_lock().lock().unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.camera";
        let cfg = crate::app_paths::storage_config_for_namespace(ns);
        let rgb = [200u8; 16 * 8 * 3];
        let round = forget();
        keep(round, ns.into(), 16, 8, &rgb);
        let path = taken().unwrap().unwrap();
        assert!(path.ends_with(".jpg"));
        assert!(crate::local_media::is_own(&cfg, &path));
        let jpeg = crate::local_media::read(&cfg, &path).unwrap();
        let photo = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((photo.width(), photo.height()), (16, 8));
        assert!(!jpeg.windows(4).any(|w| w == b"Exif"));

        keep(round, ns.into(), 16, 8, &rgb);
        let left = lock(&TAKEN).as_ref().unwrap().1.clone().unwrap();
        forget();
        keep(round, ns.into(), 16, 8, &rgb);
        assert!(taken().is_none());
        assert!(crate::local_media::len(&cfg, &left).is_none());
        crate::app_paths::clear_test_data_directory();
    }
}
