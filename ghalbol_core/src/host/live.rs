//! "Live" in a chat: see [`crate::file_transfer::live`].

use std::sync::Mutex;

pub use crate::file_transfer::live::{LiveStanding, LiveView, Why as LiveEnd, on_live_change};
pub use crate::live_voice::LiveMicrophone;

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
    static LAST: Mutex<u64> = Mutex::new(0);
    // Also higher than before the app was started again.
    let now = crate::attach_v1::now_ms() as u64;
    let number = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        *last = now.max(*last + 1);
        *last
    };
    live::send(peer, &LiveSay::Words { number, text: text.to_string() })
}

/// What `peer` has seen went as a message.
pub fn live_sent(peer: &str) {
    live::send(peer, &LiveSay::Sent);
}

/// Open the microphone for `peer`. It stays open until [`live_stop_talking`], and only for as long
/// as [`live_still_held`] is called.
pub fn live_talk(peer: &str) {
    if live::view(peer).is_on() {
        crate::live_voice::talk(peer);
    }
}

/// The finger is known to be on the button. To be called more than once a second.
pub fn live_still_held() {
    crate::live_voice::still_held();
}

pub fn live_microphone() -> LiveMicrophone {
    crate::live_voice::microphone()
}

/// Why the microphone did not open, once.
pub fn take_live_refused() -> Option<String> {
    crate::live_voice::take_refused()
}

pub fn live_stop_talking() {
    crate::live_voice::stop_talking();
}

/// How many times Android has taken the fingers away from the app for a gesture of its own. For
/// widgets that is a finger lifted far away; whoever has to tell the two apart asks this count.
pub fn touches_lost() -> i32 {
    #[cfg(target_os = "android")]
    {
        crate::android_biometric::touches_lost().unwrap_or(0)
    }
    #[cfg(not(target_os = "android"))]
    {
        0
    }
}
