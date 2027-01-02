//! **Development builds only:** a moving test pattern that stands in for the camera when none
//! can be opened (no camera, or a sandbox without `/dev/video*` such as
//! `scripts/dev-two-window-proof.sh --call video`), so two dev apps can hold a video call.
//!
//! [`super::capture::spawn_camera_capture`] picks it only after the real camera failed, and
//! only when [`allowed`] says the app's compile-time build profile is development
//! (`GHALBOL_ENV`, handed to core once via `host::install_build_profile` — not a run-time
//! switch). Production builds never send it: they report that capture is unavailable.
//!
//! The picture: eight colour bars, rotated by a per-process seed so the two sides of a call
//! send different pictures, and a white square that moves every frame. No text.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::{Captured, RawVideoFrame};
use super::quality::{CAP_HEIGHT, CAP_WIDTH};
use super::session::VideoControls;
use crate::endpoint_policy::BuildProfile;

/// Frames per second the pattern is produced at.
const FPS: u64 = 15;
/// Edge of the moving square (even, so it covers whole chroma samples).
const SQUARE: usize = 192; // wider than a bar, so it shows on the white one too
/// Colour bars as (Y, U, V), BT.601 limited range: white, yellow, cyan, green, magenta, red,
/// blue, black.
const BARS: [(u8, u8, u8); 8] = [
    (235, 128, 128),
    (210, 16, 146),
    (170, 166, 16),
    (145, 54, 34),
    (106, 202, 222),
    (81, 90, 240),
    (41, 240, 110),
    (16, 128, 128),
];

/// The pattern may stand in for the camera only in a development build.
pub(super) fn allowed(profile: Option<BuildProfile>) -> bool {
    profile == Some(BuildProfile::Development)
}

/// Frame `index` of the pattern for `seed`: I420, `CAP_WIDTH` x `CAP_HEIGHT`.
pub(super) fn frame(index: u64, seed: u8) -> RawVideoFrame {
    let (w, h) = (CAP_WIDTH as usize, CAP_HEIGHT as usize);
    let (cw, ch) = (w / 2, h / 2);
    let mut data = vec![0u8; w * h + 2 * cw * ch];
    let (y_plane, uv) = data.split_at_mut(w * h);
    let (u_plane, v_plane) = uv.split_at_mut(cw * ch);
    let bar_of = |x: usize| BARS[(x * BARS.len() / w + seed as usize) % BARS.len()];
    for row in y_plane.chunks_exact_mut(w) {
        for (x, px) in row.iter_mut().enumerate() {
            *px = bar_of(x).0;
        }
    }
    for (u_row, v_row) in u_plane.chunks_exact_mut(cw).zip(v_plane.chunks_exact_mut(cw)) {
        for (cx, (u, v)) in u_row.iter_mut().zip(v_row.iter_mut()).enumerate() {
            let (_, bu, bv) = bar_of(cx * 2);
            *u = bu;
            *v = bv;
        }
    }
    // The square bounces across the picture: a different position on every frame.
    let bounce = |step: u64, span: usize| {
        let period = 2 * span as u64;
        let p = step % period;
        (if p < span as u64 { p } else { period - p }) as usize & !1
    };
    let sx = bounce(index * 12, w - SQUARE);
    let sy = bounce(index * 8, h - SQUARE);
    for row in y_plane.chunks_exact_mut(w).skip(sy).take(SQUARE) {
        row[sx..sx + SQUARE].fill(235);
    }
    for row in (sy / 2)..(sy + SQUARE) / 2 {
        let start = row * cw + sx / 2;
        u_plane[start..start + SQUARE / 2].fill(128);
        v_plane[start..start + SQUARE / 2].fill(128);
    }
    RawVideoFrame {
        width: CAP_WIDTH,
        height: CAP_HEIGHT,
        data,
    }
}

/// Produce the pattern at [`FPS`] on its own thread until `controls.stop` is set or the
/// receiver is dropped.
pub(super) fn spawn(controls: VideoControls) -> Result<mpsc::Receiver<Captured>, String> {
    let seed = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
        % BARS.len() as u32) as u8;
    let (tx, rx) = mpsc::channel::<Captured>(4);
    std::thread::Builder::new()
        .name("ghalbol-test-pattern".into())
        .spawn(move || {
            crate::p2p::native_log::info(
                "call_video",
                format!(
                    "test pattern started (development build, no camera) {CAP_WIDTH}x{CAP_HEIGHT} {FPS}fps seed={seed}"
                ),
            );
            let start = Instant::now();
            let mut index = 0u64;
            while !controls.stop.load(Ordering::Relaxed) && !tx.is_closed() {
                // A full queue drops the frame, as a busy encoder drops camera frames.
                let _ = tx.try_send(frame(index, seed).into());
                index += 1;
                let due = start + Duration::from_millis(index * 1000 / FPS);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            crate::p2p::native_log::info(
                "call_video",
                format!("test pattern ended after {index} frames"),
            );
        })
        .map_err(|e| format!("test pattern thread: {e}"))?;
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_development_build_may_use_the_pattern() {
        assert!(allowed(Some(BuildProfile::Development)));
        assert!(!allowed(Some(BuildProfile::Production)));
        assert!(!allowed(None));
    }

    #[test]
    fn frame_is_i420_at_capture_size() {
        let f = frame(0, 0);
        assert_eq!((f.width, f.height), (CAP_WIDTH, CAP_HEIGHT));
        let (w, h) = (CAP_WIDTH as usize, CAP_HEIGHT as usize);
        assert_eq!(f.data.len(), w * h + 2 * (w / 2) * (h / 2));
    }

    #[test]
    fn frames_are_not_blank_and_change_every_frame() {
        let a = frame(0, 3);
        let y = &a.data[..(CAP_WIDTH * CAP_HEIGHT) as usize];
        let (lo, hi) = (y.iter().min().copied(), y.iter().max().copied());
        assert_eq!((lo, hi), (Some(16), Some(235)), "bars span black to white");
        for i in 0..40 {
            assert_ne!(frame(i, 3), frame(i + 1, 3), "frame {i} equals the next one");
        }
    }

    #[test]
    fn same_index_and_seed_give_the_same_frame_and_seeds_differ() {
        assert_eq!(frame(7, 2), frame(7, 2));
        assert_ne!(frame(7, 2), frame(7, 5));
    }

    #[test]
    fn square_stays_inside_the_picture() {
        // Bounces cover every position class: any index must not panic or go out of range.
        for i in (0..2_000u64).step_by(7) {
            let _ = frame(i, (i % 8) as u8);
        }
    }

    #[test]
    fn spawned_pattern_delivers_frames_and_stops() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let controls = VideoControls::new();
            let mut rx = spawn(controls.clone()).unwrap();
            let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("a frame within 2 s")
                .expect("frame");
            let second = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("a second frame within 2 s")
                .expect("frame");
            assert_ne!(first.frame, second.frame);
            controls.request_stop();
            let closed = tokio::time::timeout(Duration::from_secs(2), async {
                while rx.recv().await.is_some() {}
            })
            .await;
            assert!(closed.is_ok(), "the pattern thread did not stop");
        });
    }
}
