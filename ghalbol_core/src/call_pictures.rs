//! Call video pictures for the UI: the latest local and remote camera frames.
//! Desktop and Android share this; capture and decode live in `call_video`.

use std::sync::{Mutex, OnceLock};

/// One planar I420 frame (`Y`, then `U` and `V` at half width and height).
pub struct CallPictureFrame {
    pub width: u32,
    pub height: u32,
    pub i420: Vec<u8>,
}

#[derive(Default)]
struct Pictures {
    /// Frame numbers restart with every call.
    call_id: String,
    local_gen: u64,
    remote_gen: u64,
}

fn pictures() -> &'static Mutex<Pictures> {
    static P: OnceLock<Mutex<Pictures>> = OnceLock::new();
    P.get_or_init(Mutex::default)
}

static ON_PICTURE: OnceLock<fn()> = OnceLock::new();

/// `wake` runs on a media thread each time a new picture is ready. The first call wins.
pub fn on_call_picture(wake: fn()) {
    let _ = ON_PICTURE.set(wake);
}

pub(crate) fn picture_ready() {
    if let Some(wake) = ON_PICTURE.get() {
        wake();
    }
}

/// Latest local / remote frame, or `None` when that side has no new one.
pub fn call_pictures(call_id: &str) -> (Option<CallPictureFrame>, Option<CallPictureFrame>) {
    let Ok(mut slot) = pictures().lock() else {
        return (None, None);
    };
    if slot.call_id != call_id {
        // However the last call ended, its numbers must not hide this call's first pictures.
        *slot = Pictures {
            call_id: call_id.to_string(),
            ..Pictures::default()
        };
    }
    let take = |latest: Option<(crate::call_video::RawVideoFrame, u64)>, seen: &mut u64| {
        latest.map(|(frame, generation)| {
            *seen = generation;
            CallPictureFrame {
                width: frame.width,
                height: frame.height,
                i420: frame.data,
            }
        })
    };
    let local = crate::call_video::latest_local_preview(call_id, slot.local_gen);
    let remote = crate::call_video::latest_decoded_frame(call_id, slot.remote_gen);
    (
        take(local, &mut slot.local_gen),
        take(remote, &mut slot.remote_gen),
    )
}

pub fn clear_call_pictures() {
    if let Ok(mut slot) = pictures().lock() {
        *slot = Pictures::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_call_shows_its_first_picture() {
        let frame = || crate::call_video::RawVideoFrame {
            width: 2,
            height: 2,
            data: vec![128; 6],
        };
        for _ in 0..5 {
            crate::call_video::publish_local_preview("pictures-1", frame());
        }
        assert!(call_pictures("pictures-1").0.is_some());
        crate::call_video::publish_local_preview("pictures-2", frame());
        assert!(call_pictures("pictures-2").0.is_some());
        assert!(call_pictures("pictures-2").0.is_none());
    }
}
