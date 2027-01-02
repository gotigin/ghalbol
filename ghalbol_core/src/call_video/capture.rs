//! Native camera capture → I420 [`RawVideoFrame`] stream feeding the video engine.
//!
//! Android: Camera2 in the app process. Desktop: nokhwa owns the camera; a development build
//! without a usable camera sends a moving test pattern instead ([`super::test_pattern`]).

use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::Captured;
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
use super::RawVideoFrame;
use super::session::VideoControls;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const BACKEND_NONE: u8 = 0;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const BACKEND_NOKHWA: u8 = 1;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const BACKEND_TEST_PATTERN: u8 = 2;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
static DESKTOP_CAPTURE_BACKEND: AtomicU8 = AtomicU8::new(BACKEND_NONE);

/// Which desktop capture path is active (`none`, `nokhwa`, `test_pattern`).
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn desktop_capture_backend() -> &'static str {
    match DESKTOP_CAPTURE_BACKEND.load(Ordering::Relaxed) {
        BACKEND_NOKHWA => "nokhwa",
        BACKEND_TEST_PATTERN => "test_pattern",
        _ => "none",
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn desktop_capture_backend() -> &'static str {
    "none"
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn reset_desktop_capture_backend() {
    DESKTOP_CAPTURE_BACKEND.store(BACKEND_NONE, Ordering::Relaxed);
}

/// Start camera capture, returning a receiver of I420 frames.
#[cfg(target_os = "android")]
pub fn spawn_camera_capture(
    controls: VideoControls,
) -> Result<mpsc::Receiver<Captured>, String> {
    super::android_video::spawn(controls)
}

/// The simulated iPhone has no camera: a development build sends the test pattern there.
#[cfg(target_os = "ios")]
pub fn spawn_camera_capture(
    controls: VideoControls,
) -> Result<mpsc::Receiver<Captured>, String> {
    crate::ios_camera::spawn(controls.clone()).or_else(|e| {
        if cfg!(target_abi = "sim") && super::test_pattern::allowed(crate::endpoint_guard::current()) {
            super::test_pattern::spawn(controls)
        } else {
            Err(e)
        }
    })
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn spawn_camera_capture(
    controls: VideoControls,
) -> Result<mpsc::Receiver<Captured>, String> {
    reset_desktop_capture_backend();
    if let Some(rx) = nokhwa_capture::try_spawn(controls.clone()) {
        DESKTOP_CAPTURE_BACKEND.store(BACKEND_NOKHWA, Ordering::Relaxed);
        crate::p2p::native_log::info(
            "call_video",
            "desktop capture backend=nokhwa".to_string(),
        );
        return Ok(rx);
    }
    // Development builds only (the app's compile-time profile): no camera → test pattern.
    if super::test_pattern::allowed(crate::endpoint_guard::current()) {
        let rx = super::test_pattern::spawn(controls)?;
        DESKTOP_CAPTURE_BACKEND.store(BACKEND_TEST_PATTERN, Ordering::Relaxed);
        crate::p2p::native_log::info(
            "call_video",
            "desktop capture backend=test_pattern (development build, no camera)".to_string(),
        );
        return Ok(rx);
    }
    Err("camera capture unavailable".to_string())
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android",
    target_os = "ios"
)))]
pub fn spawn_camera_capture(
    _controls: VideoControls,
) -> Result<mpsc::Receiver<Captured>, String> {
    Err("camera capture not available on this platform".to_string())
}

/// How often the gate looks at the camera switch.
const CAMERA_GATE_POLL_MS: u64 = 50;
/// How soon a camera that failed or stopped by itself is opened again: another app may hold it for
/// a while. Twice as long after each failure, up to the maximum.
const REOPEN_FIRST: Duration = Duration::from_millis(500);
const REOPEN_MAX: Duration = Duration::from_secs(16);
/// A camera that ran this long worked.
const RAN_WELL: Duration = Duration::from_secs(5);

/// Capture for one call, with the camera device open only while the user's camera is on.
///
/// A receive-only session (an unanswered ring, or the peer's video in a voice call) must never
/// open the camera. The receiver stays open across camera off/on and ends with the call.
pub fn spawn_gated_camera(controls: VideoControls) -> mpsc::Receiver<Captured> {
    let (tx, rx) = mpsc::channel::<Captured>(4);
    #[cfg(not(test))]
    tokio::spawn(run_camera_gate(controls, tx, spawn_camera_capture));
    // Tests never open a real camera.
    #[cfg(test)]
    tokio::spawn(run_camera_gate(controls, tx, super::test_pattern::spawn));
    rx
}

async fn run_camera_gate<F>(controls: VideoControls, tx: mpsc::Sender<Captured>, mut open: F)
where
    F: FnMut(VideoControls) -> Result<mpsc::Receiver<Captured>, String>,
{
    let poll = || tokio::time::sleep(Duration::from_millis(CAMERA_GATE_POLL_MS));
    let mut reopen = REOPEN_FIRST;
    while !controls.is_stopped() {
        if controls.is_camera_off() {
            reopen = REOPEN_FIRST;
            controls.camera_missing.store(false, Ordering::Relaxed);
            poll().await;
            continue;
        }
        // Each opening gets its own stop switch, so camera off does not end the call's video.
        let capture = VideoControls::new();
        let opened = Instant::now();
        match open(capture.clone()) {
            Ok(mut frames) => {
                while !controls.is_stopped() && !controls.is_camera_off() {
                    tokio::select! {
                        frame = frames.recv() => match frame {
                            Some(frame) => {
                                controls.camera_missing.store(false, Ordering::Relaxed);
                                let _ = tx.try_send(frame);
                            }
                            None => break,
                        },
                        _ = poll() => {}
                    }
                }
                capture.request_stop();
                // Wait for the device to close: a late stop would end the next opening.
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    while frames.recv().await.is_some() {}
                })
                .await;
            }
            Err(e) => {
                crate::p2p::native_log::warn("call_video", format!("camera unavailable: {e}"));
            }
        }
        // Here with the camera still on: it failed or ended by itself.
        if opened.elapsed() >= RAN_WELL {
            reopen = REOPEN_FIRST;
        }
        controls.camera_missing.store(!controls.is_camera_off(), Ordering::Relaxed);
        let failed = Instant::now();
        while !controls.is_stopped() && !controls.is_camera_off() && failed.elapsed() < reopen {
            poll().await;
        }
        reopen = (reopen * 2).min(REOPEN_MAX);
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Fake camera: counts openings, sends frames until its own switch stops it.
    fn fake_camera(
        opened: Arc<AtomicUsize>,
        live: Arc<AtomicUsize>,
    ) -> impl FnMut(VideoControls) -> Result<mpsc::Receiver<Captured>, String> {
        move |capture| {
            opened.fetch_add(1, Ordering::SeqCst);
            live.fetch_add(1, Ordering::SeqCst);
            let live = Arc::clone(&live);
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                while !capture.is_stopped() {
                    let _ = tx.try_send(RawVideoFrame { width: 2, height: 2, data: vec![0; 6] }.into());
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                live.fetch_sub(1, Ordering::SeqCst);
            });
            Ok(rx)
        }
    }

    #[tokio::test]
    async fn camera_opens_only_while_switched_on() {
        let opened = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        let controls = VideoControls::new();
        let (tx, mut rx) = mpsc::channel(4);
        let gate = tokio::spawn(run_camera_gate(
            controls.clone(),
            tx,
            fake_camera(Arc::clone(&opened), Arc::clone(&live)),
        ));
        // Ringing / receive-only: the camera stays shut.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(opened.load(Ordering::SeqCst), 0);

        for round in 1..=2 {
            controls.set_camera_off(false);
            let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
            assert!(frame.expect("frame while on").is_some());
            assert_eq!(opened.load(Ordering::SeqCst), round);
            controls.set_camera_off(true);
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(live.load(Ordering::SeqCst), 0, "camera off closes the device");
            while rx.try_recv().is_ok() {}
        }

        controls.request_stop();
        tokio::time::timeout(Duration::from_secs(2), gate).await.unwrap().unwrap();
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn a_camera_that_stops_is_opened_again() {
        let opened = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&opened);
        let controls = VideoControls::new();
        controls.set_camera_off(false);
        let (tx, mut rx) = mpsc::channel(4);
        // The first opening fails, the second ends after one picture, the third works.
        let gate = tokio::spawn(run_camera_gate(controls.clone(), tx, move |capture| {
            let opening = counter.fetch_add(1, Ordering::SeqCst);
            if opening == 0 {
                return Err(String::new());
            }
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                while !capture.is_stopped() {
                    let _ = tx.try_send(RawVideoFrame { width: 2, height: 2, data: vec![0; 6] }.into());
                    if opening == 1 {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
            Ok(rx)
        }));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(controls.camera_missing.load(Ordering::Relaxed), "the peer has to know");
        for _ in 0..3 {
            let frame = tokio::time::timeout(Duration::from_secs(4), rx.recv()).await;
            assert!(frame.expect("a picture").is_some());
        }
        assert_eq!(opened.load(Ordering::SeqCst), 3);
        assert!(!controls.camera_missing.load(Ordering::Relaxed));
        controls.request_stop();
        tokio::time::timeout(Duration::from_secs(2), gate).await.unwrap().unwrap();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod nokhwa_capture {
    use super::*;
    use std::sync::atomic::Ordering;

    use crate::call_video::quality::{CAP_HEIGHT, CAP_WIDTH};
    const CAP_FPS: u32 = 30;

    const DECODE_FORMATS: &[nokhwa::utils::FrameFormat] = &[
        nokhwa::utils::FrameFormat::YUYV,
        nokhwa::utils::FrameFormat::MJPEG,
        nokhwa::utils::FrameFormat::NV12,
        nokhwa::utils::FrameFormat::RAWRGB,
    ];

    fn try_open_at(
        index: nokhwa::utils::CameraIndex,
        label: &str,
    ) -> Result<nokhwa::Camera, String> {
        use nokhwa::Camera;
        use nokhwa::pixel_format::RgbFormat;
        use nokhwa::utils::{CameraFormat, RequestedFormat, RequestedFormatType, Resolution};

        let attempts: &[(&str, RequestedFormat)] = &[
            (
                "highest_fps",
                RequestedFormat::with_formats(
                    RequestedFormatType::HighestFrameRate(CAP_FPS),
                    DECODE_FORMATS,
                ),
            ),
            (
                "highest_res",
                RequestedFormat::with_formats(
                    RequestedFormatType::HighestResolution(Resolution::new(CAP_WIDTH, CAP_HEIGHT)),
                    DECODE_FORMATS,
                ),
            ),
            (
                "auto",
                RequestedFormat::new::<RgbFormat>(RequestedFormatType::None),
            ),
        ];
        let mut last_err = String::from("no camera attempts");
        for (strategy, requested) in attempts {
            match Camera::new(index.clone(), *requested) {
                Ok(cam) => {
                    let fmt = cam.camera_format();
                    crate::p2p::native_log::info(
                        "call_video",
                        format!(
                            "camera opened {label} strategy={strategy} {}x{} {} {}fps",
                            fmt.width(),
                            fmt.height(),
                            fmt.format(),
                            fmt.frame_rate(),
                        ),
                    );
                    return Ok(cam);
                }
                Err(e) => last_err = format!("{label}/{strategy}: {e}"),
            }
        }
        for fmt in DECODE_FORMATS {
            let requested = RequestedFormat::with_formats(
                RequestedFormatType::Closest(CameraFormat::new(
                    Resolution::new(CAP_WIDTH, CAP_HEIGHT),
                    *fmt,
                    CAP_FPS,
                )),
                DECODE_FORMATS,
            );
            match Camera::new(index.clone(), requested) {
                Ok(cam) => {
                    let picked = cam.camera_format();
                    crate::p2p::native_log::info(
                        "call_video",
                        format!(
                            "camera opened {label} strategy=closest_{fmt} {}x{} {} {}fps",
                            picked.width(),
                            picked.height(),
                            picked.format(),
                            picked.frame_rate(),
                        ),
                    );
                    return Ok(cam);
                }
                Err(e) => last_err = format!("{label}/closest_{fmt}: {e}"),
            }
        }
        Err(last_err)
    }

    fn open_camera() -> Result<nokhwa::Camera, String> {
        use nokhwa::utils::{ApiBackend, CameraIndex};

        let mut indices: Vec<CameraIndex> = Vec::new();
        if let Ok(devices) = nokhwa::query(ApiBackend::Auto) {
            for (i, dev) in devices.iter().enumerate() {
                let index = dev.index().clone();
                crate::p2p::native_log::info(
                    "call_video",
                    format!("camera device[{i}] index={index}: {}", dev.human_name()),
                );
                indices.push(index);
            }
        }
        if indices.is_empty() {
            indices.push(CameraIndex::Index(0));
        }

        let mut last_err = String::from("no camera indices");
        for (i, index) in indices.iter().enumerate() {
            match try_open_at(index.clone(), &format!("index={i}")) {
                Ok(cam) => return Ok(cam),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    /// Probe-open the camera on a worker thread; returns `None` when nokhwa cannot access a device.
    pub fn try_spawn(controls: VideoControls) -> Option<mpsc::Receiver<Captured>> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let (tx, rx) = mpsc::channel::<Captured>(4);
        std::thread::Builder::new()
            .name("ghalbol-camera".to_string())
            .spawn(move || {
                use nokhwa::pixel_format::RgbFormat;
                let mut camera = match open_camera() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                if let Err(e) = camera.open_stream() {
                    let _ = ready_tx.send(Err(format!("stream: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                crate::p2p::native_log::info(
                    "call_video",
                    "nokhwa camera capture started".to_string(),
                );
                while !controls.stop.load(Ordering::Relaxed) {
                    let frame = match camera.frame() {
                        Ok(f) => f,
                        Err(e) => {
                            crate::p2p::native_log::warn(
                                "call_video",
                                format!("camera frame: {e}"),
                            );
                            break;
                        }
                    };
                    let at = Instant::now();
                    let decoded = match frame.decode_image::<RgbFormat>() {
                        Ok(img) => img,
                        Err(e) => {
                            crate::p2p::native_log::warn(
                                "call_video",
                                format!("camera decode failed: {e}"),
                            );
                            continue;
                        }
                    };
                    let (w, h) = (decoded.width(), decoded.height());
                    let (w, h) = (w & !1, h & !1);
                    if w == 0 || h == 0 {
                        continue;
                    }
                    let i420 = rgb_to_i420(
                        decoded.as_raw(),
                        decoded.width() as usize,
                        w as usize,
                        h as usize,
                    );
                    let frame = RawVideoFrame { width: w, height: h, data: i420 };
                    let _ = tx.try_send(Captured { frame, at });
                }
                let _ = camera.stop_stream();
                crate::p2p::native_log::info(
                    "call_video",
                    "nokhwa camera capture ended".to_string(),
                );
            })
            .ok()?;
        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => Some(rx),
            Ok(Err(e)) => {
                crate::p2p::native_log::warn(
                    "call_video",
                    format!("nokhwa camera probe failed: {e}"),
                );
                None
            }
            _ => {
                crate::p2p::native_log::warn(
                    "call_video",
                    "nokhwa camera probe timed out".to_string(),
                );
                None
            }
        }
    }

    fn rgb_to_i420(rgb: &[u8], src_w: usize, w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; w * h + 2 * ((w / 2) * (h / 2))];
        let (y_plane, uv) = out.split_at_mut(w * h);
        let (u_plane, v_plane) = uv.split_at_mut((w / 2) * (h / 2));
        for y in 0..h {
            for x in 0..w {
                let p = (y * src_w + x) * 3;
                let r = rgb[p] as f32;
                let g = rgb[p + 1] as f32;
                let b = rgb[p + 2] as f32;
                y_plane[y * w + x] = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 255.0) as u8;
                if y % 2 == 0 && x % 2 == 0 {
                    let cx = x / 2;
                    let cy = y / 2;
                    let u = (-0.169 * r - 0.331 * g + 0.5 * b + 128.0).clamp(0.0, 255.0) as u8;
                    let v = (0.5 * r - 0.419 * g - 0.081 * b + 128.0).clamp(0.0, 255.0) as u8;
                    u_plane[cy * (w / 2) + cx] = u;
                    v_plane[cy * (w / 2) + cx] = v;
                }
            }
        }
        out
    }
}
