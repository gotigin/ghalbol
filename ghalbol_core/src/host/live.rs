//! "Live" in a chat: see [`crate::file_transfer::live`].

use std::sync::atomic::{AtomicU64, Ordering};

pub use crate::file_transfer::live::{LiveStanding, LiveView, Why as LiveEnd, on_live_change};

use crate::file_transfer::live::{self, LiveSay};

/// Turn it on with `peer`, or agree to it.
pub fn start_live(peer: &str) -> Result<(), String> {
    live::start(peer)
}

/// Turn it off, say no to an invitation, or put away how it ended.
pub fn end_live(peer: &str) {
    crate::live_voice::stop_talking();
    live::end(peer);
}

pub fn live_view(peer: &str) -> LiveView {
    live::view(peer)
}

/// Who would like to go live with us.
pub fn live_invitations() -> Vec<String> {
    live::invitations()
}

/// Show `peer` all that stands in the message field. False when it did not go out: to be said again.
pub fn live_words(peer: &str, text: &str) -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    // Also higher than before the app was started again.
    let now = crate::attach_v1::now_ms() as u64;
    let next = |last: u64| now.max(last + 1);
    let last = LAST.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(next(last)));
    let number = next(last.unwrap_or_default());
    live::send(peer, &LiveSay::Words { number, text: text.to_string() })
}

/// What `peer` has seen went as a message.
pub fn live_sent(peer: &str) {
    live::send(peer, &LiveSay::Sent);
}

/// Speak to `peer` until [`live_stop_talking`].
pub fn live_talk(peer: &str) -> Result<(), String> {
    if !live::view(peer).is_on() {
        return Err("Live is not on".into());
    }
    crate::live_voice::talk(peer)
}

pub fn live_stop_talking() {
    crate::live_voice::stop_talking();
}
