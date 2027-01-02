//! The iPhone's cameras through AVFoundation: for video calls, photos and scanning an invitation.
//!
//! iOS turns the pictures itself, so they arrive upright on the screen as it is held.

// The newer way to turn them (`videoRotationAngle`) needs iOS 17.
#![allow(deprecated)]

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, mpsc as answers};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureDevicePosition,
    AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureOutput, AVCaptureSession,
    AVCaptureSessionPreset1280x720, AVCaptureSessionPresetInputPriority, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureVideoOrientation, AVMediaTypeVideo,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

/// A picture as the camera gives it: brightness for each point; blue and red color, one after the
/// other, for each four. It lives as long as the call that brings it.
pub(crate) struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub y_row: usize,
    pub color: &'a [u8],
    pub color_row: usize,
    /// When it was taken.
    pub at: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// 1280 × 720, 30 pictures a second in dim light too.
    Video,
    Scan,
    /// The largest of three megapixels or less, in the shape of the sensor if there is one.
    Photo,
}

type Sink = Box<dyn Fn(&Picture) + Send + Sync>;

struct Receiver {
    sink: Sink,
}

define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GhalbolCameraPictures"]
    #[ivars = Receiver]
    struct Pictures;

    unsafe impl NSObjectProtocol for Pictures {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Pictures {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn arrived(&self, _: &AVCaptureOutput, sample: &CMSampleBuffer, _: &AVCaptureConnection) {
            // SAFETY: a whole sample. The memory of the picture is ours between lock and unlock, and
            // the camera has two planes in the format that we asked for.
            unsafe {
                let Some(buffer) = sample.image_buffer() else { return };
                if CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
                    return;
                }
                let plane = |at| {
                    let start = CVPixelBufferGetBaseAddressOfPlane(&buffer, at).cast::<u8>();
                    let row = CVPixelBufferGetBytesPerRowOfPlane(&buffer, at);
                    let bytes = row * CVPixelBufferGetHeightOfPlane(&buffer, at);
                    (!start.is_null()).then(|| (std::slice::from_raw_parts(start, bytes), row))
                };
                if let (Some((y, y_row)), Some((color, color_row))) = (plane(0), plane(1)) {
                    (self.ivars().sink)(&Picture {
                        width: CVPixelBufferGetWidth(&buffer),
                        height: CVPixelBufferGetHeight(&buffer),
                        y,
                        y_row,
                        color,
                        color_row,
                        at: taken_at(sample),
                    });
                }
                CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
            }
        }
    }
);

/// The camera's own time of the picture. iOS hands the pictures over at uneven distances.
fn taken_at(sample: &CMSampleBuffer) -> Instant {
    /// More than this is no delay but another clock.
    const LATEST: f64 = 1.0;
    let now = Instant::now();
    // SAFETY: a whole sample, and the clock that every iPhone has.
    let age = unsafe {
        let taken = sample.presentation_time_stamp();
        CMClock::host_time_clock().time().subtract(taken).seconds()
    };
    // A time that is none gives NaN, which is in no range.
    let age = if (0.0..=LATEST).contains(&age) { Duration::from_secs_f64(age) } else { Duration::ZERO };
    now.checked_sub(age).unwrap_or(now)
}

/// A running camera. Dropping it closes it, after the last picture has gone to the sink: not from
/// inside the sink.
pub(crate) struct Camera {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    queue: DispatchRetained<DispatchQueue>,
    _pictures: Retained<Pictures>,
}

// SAFETY: AVCaptureSession and its outputs may be used from any thread, one at a time, which
// `&mut`/drop and the locks around every `Camera` give.
unsafe impl Send for Camera {}

impl Camera {
    /// Takes up to a second: not on the thread that draws.
    pub(crate) fn open(front: bool, use_: Use, sink: Sink) -> Result<Self, String> {
        autoreleasepool(|_| Self::open_now(front, use_, sink))
    }

    fn open_now(front: bool, use_: Use, sink: Sink) -> Result<Self, String> {
        let side = if front { AVCaptureDevicePosition::Front } else { AVCaptureDevicePosition::Back };
        // SAFETY: constants of AVFoundation, and whole objects that are used here alone until the
        // session runs. The dictionary holds the kind of value that the key wants.
        unsafe {
            let device = AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
                AVCaptureDeviceTypeBuiltInWideAngleCamera,
                AVMediaTypeVideo,
                side,
            )
            .ok_or("no camera")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|e| e.localizedDescription().to_string())?;
            let session = AVCaptureSession::new();
            let output = AVCaptureVideoDataOutput::new();
            let key: &NSString = &*std::ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast();
            let kind = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
            let kind: Retained<AnyObject> = kind.into();
            output.setVideoSettings(Some(&NSDictionary::from_retained_objects(&[key], &[kind])));
            output.setAlwaysDiscardsLateVideoFrames(true);

            let pictures = Pictures::alloc().set_ivars(Receiver { sink });
            let pictures: Retained<Pictures> = msg_send![super(pictures), init];
            let queue = DispatchQueue::new("com.ghalbol.camera", None);
            output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*pictures)), Some(&queue));

            session.beginConfiguration();
            if !session.canAddInput(&input) || !session.canAddOutput(&output) {
                session.commitConfiguration();
                return Err("could not use the camera".into());
            }
            session.addInput(&input);
            session.addOutput(&output);
            if use_ == Use::Photo {
                session.setSessionPreset(AVCaptureSessionPresetInputPriority);
                choose_photo_size(&device);
            } else {
                session.setSessionPreset(AVCaptureSessionPreset1280x720);
            }
            session.commitConfiguration();
            if use_ == Use::Video && device.lockForConfiguration().is_ok() {
                let thirtieth = CMTime::new(1, 30);
                device.setActiveVideoMinFrameDuration(thirtieth);
                device.setActiveVideoMaxFrameDuration(thirtieth);
                device.unlockForConfiguration();
            }
            let camera = Self { session, output, queue, _pictures: pictures };
            camera.turn_with_screen();
            camera.session.startRunning();
            if camera.session.isRunning() { Ok(camera) } else { Err("the camera did not start".into()) }
        }
    }

    /// Again when the screen may have turned: the next pictures are upright on it.
    pub(crate) fn turn_with_screen(&self) {
        let upright = match screen() {
            // Named by the side of the home button, for the screen and for the camera alike.
            3 => AVCaptureVideoOrientation::LandscapeRight,
            4 => AVCaptureVideoOrientation::LandscapeLeft,
            2 => AVCaptureVideoOrientation::PortraitUpsideDown,
            _ => AVCaptureVideoOrientation::Portrait,
        };
        // SAFETY: a constant, and a whole object.
        unsafe {
            let connection = AVMediaTypeVideo.and_then(|kind| self.output.connectionWithMediaType(kind));
            if let Some(connection) = connection
                && connection.isVideoOrientationSupported()
                && connection.videoOrientation() != upright
            {
                connection.setVideoOrientation(upright);
            }
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // SAFETY: whole objects. After the empty task no picture is on its way any more.
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
        self.queue.exec_sync(|| {});
    }
}

/// # Safety
/// `device` belongs to a session that is being set up.
unsafe fn choose_photo_size(device: &AVCaptureDevice) {
    const MOST_POINTS: i64 = 3_200_000;
    // SAFETY: whole objects; every format of a camera has a description of video.
    unsafe {
        let best = device
            .formats()
            .iter()
            .filter(|format| {
                format.formatDescription().media_sub_type() == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
            })
            .map(|format| {
                let size = CMVideoFormatDescriptionGetDimensions(&format.formatDescription());
                (i64::from(size.width), i64::from(size.height), format)
            })
            .filter(|(w, h, _)| w * h <= MOST_POINTS)
            .max_by_key(|(w, h, _)| (w * 3 == h * 4, w * h));
        if let Some((.., format)) = best
            && device.lockForConfiguration().is_ok()
        {
            device.setActiveFormat(&format);
            device.unlockForConfiguration();
        }
    }
}

/// How the app's page is turned, as `UIInterfaceOrientation` counts. The main thread answers a
/// moment later, so this is the answer to an earlier question, except the first time.
fn screen() -> isize {
    static LAST: AtomicU8 = AtomicU8::new(0);
    let (tell, answer) = answers::channel();
    crate::ios_app::screen_turn(move |turn| {
        LAST.store(turn as u8, Ordering::Relaxed);
        let _ = tell.send(());
    });
    if LAST.load(Ordering::Relaxed) == 0 {
        let _ = answer.recv_timeout(Duration::from_millis(500));
    }
    LAST.load(Ordering::Relaxed).into()
}

// --- Video calls ---------------------------------------------------------------------------------

/// The camera of the call. Locked while it opens or closes.
static CALL: Mutex<Option<Camera>> = Mutex::new(None);
/// The other one than the camera that faces the person.
static BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// When the last picture came; a camera that is silent for this long has stopped.
static LAST_PICTURE: Mutex<Option<Instant>> = Mutex::new(None);
const NO_PICTURE: Duration = Duration::from_secs(3);

use crate::call_video::{Captured, RawVideoFrame, VideoControls};
use tokio::sync::mpsc;

/// Where the pictures of the call go, also after a change of cameras.
static CALL_PICTURES: Mutex<Option<mpsc::Sender<Captured>>> = Mutex::new(None);

fn lock<T>(slot: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

fn picture_of_call(picture: &Picture) {
    let frame = crate::call_video::yuv420888_to_i420(
        picture.width as u32,
        picture.height as u32,
        picture.y,
        picture.y_row,
        picture.color,
        picture.color_row,
        2,
        &picture.color[1..],
        picture.color_row,
        2,
    );
    *lock(&LAST_PICTURE) = Some(Instant::now());
    if let (Some(data), Some(to)) = (frame, &*lock(&CALL_PICTURES)) {
        let frame = RawVideoFrame { width: picture.width as u32, height: picture.height as u32, data };
        let _ = to.try_send(Captured { frame, at: picture.at });
    }
}

fn open_for_call(live: &mut Option<Camera>) -> Result<(), String> {
    // One camera at a time.
    *live = None;
    *live = Some(Camera::open(front_camera(), Use::Video, Box::new(picture_of_call))?);
    *lock(&LAST_PICTURE) = Some(Instant::now());
    Ok(())
}

pub(crate) fn spawn(controls: VideoControls) -> Result<mpsc::Receiver<Captured>, String> {
    let (to, pictures) = mpsc::channel(4);
    *lock(&CALL_PICTURES) = Some(to.clone());
    open_for_call(&mut lock(&CALL)).inspect_err(|_| *lock(&CALL_PICTURES) = None)?;
    let watch = std::thread::Builder::new().name("ghalbol-camera".into()).spawn(move || {
        while !controls.is_stopped() {
            std::thread::sleep(Duration::from_millis(200));
            let live = lock(&CALL);
            // A later opening has taken over.
            if !lock(&CALL_PICTURES).as_ref().is_some_and(|now| now.same_channel(&to)) {
                return;
            }
            let silent = lock(&LAST_PICTURE).is_none_or(|at| at.elapsed() > NO_PICTURE);
            if silent {
                crate::p2p::native_log::warn("call_video", "camera stopped".to_string());
                break;
            }
            if let Some(camera) = &*live {
                camera.turn_with_screen();
            }
        }
        let mut live = lock(&CALL);
        let mut pictures = lock(&CALL_PICTURES);
        if pictures.as_ref().is_some_and(|now| now.same_channel(&to)) {
            // The receiver sees the end, and opens the camera again if it is still wanted.
            *pictures = None;
            drop(pictures);
            *live = None;
            if controls.is_stopped() {
                BACK.store(false, Ordering::Relaxed);
            }
        }
    });
    watch.map_err(|e| format!("camera thread: {e}"))?;
    Ok(pictures)
}

pub fn front_camera() -> bool {
    !BACK.load(Ordering::Relaxed)
}

pub fn flip_camera() -> Result<(), String> {
    let mut live = lock(&CALL);
    if live.is_none() {
        return Err("No active video camera to flip".into());
    }
    BACK.fetch_xor(true, Ordering::Relaxed);
    open_for_call(&mut live).inspect_err(|_| {
        // Go on with the camera that worked.
        BACK.fetch_xor(true, Ordering::Relaxed);
        let _ = open_for_call(&mut live);
    })
}

// --- Scanning an invitation ----------------------------------------------------------------------

pub(crate) mod scan {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Mutex;

    use super::{Camera, Picture, Use, lock};

    static CAMERA: Mutex<Option<Camera>> = Mutex::new(None);
    static FOUND: Mutex<Option<Result<String, String>>> = Mutex::new(None);
    static PREVIEW: Mutex<Option<(u32, u32, Vec<u8>)>> = Mutex::new(None);
    static READING: AtomicBool = AtomicBool::new(false);
    /// Counts starts and stops, so that nothing late of an earlier scan is used.
    static ROUND: AtomicU64 = AtomicU64::new(0);

    fn next_round() -> u64 {
        let round = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&FOUND) = None;
        *lock(&PREVIEW) = None;
        round
    }

    /// Returns at once; [`result`] says how it went.
    pub(crate) fn start() -> Result<(), String> {
        let round = next_round();
        std::thread::Builder::new()
            .name("ghalbol-scan".into())
            .spawn(move || {
                let mut camera = lock(&CAMERA);
                *camera = None;
                if ROUND.load(Ordering::SeqCst) != round {
                    return;
                }
                match Camera::open(false, Use::Scan, Box::new(move |picture| seen(round, picture))) {
                    Ok(open) => *camera = Some(open),
                    Err(e) => *lock(&FOUND) = Some(Err(e)),
                }
            })
            .map(|_| ())
            .map_err(|e| format!("camera thread: {e}"))
    }

    pub(crate) fn stop() {
        let round = next_round();
        let _ = std::thread::Builder::new().name("ghalbol-scan-end".into()).spawn(move || {
            let mut camera = lock(&CAMERA);
            if ROUND.load(Ordering::SeqCst) == round {
                *camera = None;
            }
        });
    }

    pub(crate) fn result() -> Option<Result<String, String>> {
        let found = lock(&FOUND).take()?;
        stop();
        Some(found)
    }

    /// The newest picture for the screen, once: width, height and four bytes a point.
    pub(crate) fn preview() -> Option<(u32, u32, Vec<u8>)> {
        if let Ok(camera) = CAMERA.try_lock()
            && let Some(camera) = &*camera
        {
            camera.turn_with_screen();
        }
        lock(&PREVIEW).take()
    }

    fn seen(round: u64, picture: &Picture) {
        if ROUND.load(Ordering::SeqCst) != round {
            return;
        }
        let (w, h) = (picture.width, picture.height);
        let gray = |x: usize, y: usize| picture.y[y * picture.y_row + x];
        if lock(&PREVIEW).is_none() {
            // As coarse as on the other systems.
            let step = w.max(h).div_ceil(480);
            let (small_w, small_h) = (w / step, h / step);
            let mut rgba = Vec::with_capacity(small_w * small_h * 4);
            for y in 0..small_h {
                for x in 0..small_w {
                    let g = gray(x * step, y * step);
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            *lock(&PREVIEW) = Some((small_w as u32, small_h as u32, rgba));
        }
        // One at a time, and never while the camera waits.
        if READING.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut points = Vec::with_capacity(w * h);
        (0..h).for_each(|y| points.extend_from_slice(&picture.y[y * picture.y_row..][..w]));
        let read = std::thread::Builder::new().name("ghalbol-qr-decode".into()).spawn(move || {
            if let Ok(text) = crate::qr_luma::decode_luma(w, h, &points)
                && crate::qr_luma::is_ghalbol_invite(&text)
                && ROUND.load(Ordering::SeqCst) == round
            {
                *lock(&FOUND) = Some(Ok(text));
            }
            READING.store(false, Ordering::Release);
        });
        if read.is_err() {
            READING.store(false, Ordering::Release);
        }
    }
}
