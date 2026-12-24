//! In-process snapshot of the active voice/video call for UI re-sync after process restart.
//!
//! `:p2p` / the daemon may outlive the Makepad UI on Android; this registry lets the
//! shell restore the call screen instead of leaving the user unaware of an ongoing call.

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone)]
pub struct ActiveCallSnapshot {
    pub call_id: String,
    pub peer_public_key_hex: String,
    pub voice_active: bool,
    pub video_active: bool,
    pub camera_on: bool,
    pub remote_video_on: bool,
    /// Either camera was on at some point in this call.
    pub had_video: bool,
    /// Wall-clock ms when this call first became active (voice or video).
    pub started_at_ms: i64,
    /// Nothing has arrived from the peer for a moment.
    pub quiet: bool,
}

pub fn set_quiet(call_id: &str, quiet: bool) {
    if let Ok(mut g) = slot().lock() {
        if let Some(snap) = g.as_mut().filter(|s| s.call_id == call_id) {
            snap.quiet = quiet;
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn slot() -> &'static Mutex<Option<ActiveCallSnapshot>> {
    static REG: OnceLock<Mutex<Option<ActiveCallSnapshot>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(None))
}

pub fn snapshot() -> Option<ActiveCallSnapshot> {
    slot().lock().ok().and_then(|g| g.clone())
}

/// The other side of `call_id`, or `None` when that call is no longer the active one.
pub fn peer_of(call_id: &str) -> Option<String> {
    snapshot()
        .filter(|s| s.call_id == call_id)
        .map(|s| s.peer_public_key_hex)
}

pub fn clear() {
    if let Ok(mut g) = slot().lock() {
        *g = None;
    }
}

/// Remove the active call when `call_id` is the one in the snapshot.
/// A second caller sees nothing, so two media pumps cannot both end the same call.
pub fn take_if_call(call_id: &str) -> Option<ActiveCallSnapshot> {
    let Ok(mut g) = slot().lock() else {
        return None;
    };
    match g.as_ref() {
        Some(snap) if snap.call_id == call_id => g.take(),
        _ => None,
    }
}

pub fn on_voice_start(call_id: &str, peer_public_key_hex: &str) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let mut snap = g.clone().unwrap_or(ActiveCallSnapshot {
        call_id: call_id.to_string(),
        peer_public_key_hex: peer_public_key_hex.to_string(),
        voice_active: false,
        video_active: false,
        camera_on: false,
        remote_video_on: false,
        had_video: false,
        started_at_ms: now_ms(),
        quiet: false,
    });
    snap.had_video &= snap.call_id == call_id;
    snap.call_id = call_id.to_string();
    snap.peer_public_key_hex = peer_public_key_hex.to_string();
    snap.voice_active = true;
    if snap.started_at_ms <= 0 {
        snap.started_at_ms = now_ms();
    }
    *g = Some(snap);
}

pub fn on_voice_stop(call_id: &str) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let Some(snap) = g.as_mut() else {
        return;
    };
    if snap.call_id != call_id {
        return;
    }
    snap.voice_active = false;
    if !snap.video_active {
        *g = None;
    }
}

pub fn on_video_start(call_id: &str, peer_public_key_hex: &str, camera_enabled: bool) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let mut snap = g.clone().unwrap_or(ActiveCallSnapshot {
        call_id: call_id.to_string(),
        peer_public_key_hex: peer_public_key_hex.to_string(),
        voice_active: false,
        video_active: false,
        camera_on: false,
        remote_video_on: false,
        had_video: false,
        started_at_ms: now_ms(),
        quiet: false,
    });
    snap.had_video &= snap.call_id == call_id;
    snap.call_id = call_id.to_string();
    snap.peer_public_key_hex = peer_public_key_hex.to_string();
    snap.video_active = true;
    snap.camera_on = camera_enabled;
    snap.had_video |= camera_enabled;
    if snap.started_at_ms <= 0 {
        snap.started_at_ms = now_ms();
    }
    *g = Some(snap);
}

pub fn on_video_stop(call_id: &str) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let Some(snap) = g.as_mut() else {
        return;
    };
    if snap.call_id != call_id {
        return;
    }
    snap.video_active = false;
    snap.camera_on = false;
    snap.remote_video_on = false;
    if !snap.voice_active {
        *g = None;
    }
}

pub fn set_camera_on(call_id: &str, on: bool) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let Some(snap) = g.as_mut() else {
        return;
    };
    if snap.call_id == call_id {
        snap.camera_on = on;
        snap.had_video |= on;
    }
}

pub fn set_remote_video_on(call_id: &str, on: bool) {
    let Ok(mut g) = slot().lock() else {
        return;
    };
    let Some(snap) = g.as_mut() else {
        return;
    };
    if snap.call_id == call_id {
        snap.remote_video_on = on;
        snap.had_video |= on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_remembers_that_it_had_video() {
        let had = || snapshot().map(|s| s.had_video);
        clear();
        on_voice_start("one", "peer");
        assert_eq!(had(), Some(false));
        // Only watching is not video yet; the other side's camera is.
        on_video_start("one", "peer", false);
        assert_eq!(had(), Some(false));
        set_remote_video_on("one", true);
        set_remote_video_on("one", false);
        on_video_stop("one");
        assert_eq!(had(), Some(true));
        // The next call starts afresh.
        on_voice_start("two", "peer");
        assert_eq!(had(), Some(false));
        set_camera_on("two", true);
        set_camera_on("two", false);
        assert_eq!(had(), Some(true));
        clear();
    }
}
