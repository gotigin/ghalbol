//! Local call-history lines in the chat transcript (optional GHALBOL_VOICE_V1 follow-up).

use crate::call_state::{CallFacts, call_facts, now_ms};
use crate::dm_transcript_store::StoredChatLine;
use crate::p2p::call_active::ActiveCallSnapshot;

fn format_duration(ms: i64) -> String {
    let secs = (ms / 1000).max(0) as u32;
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}

const VIDEO_CALL: &str = "Video call";
const VOICE_CALL: &str = "Voice call";

/// A call that had video stays a video call, also when both cameras were off at the end.
fn call_kind(snap: &ActiveCallSnapshot) -> &'static str {
    if snap.had_video || snap.video_active {
        VIDEO_CALL
    } else {
        VOICE_CALL
    }
}

/// How a call ended, and whose call it was: the line stands on the caller's side of the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    outgoing: bool,
    end: End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Talked for this many milliseconds, counted from the answer.
    Answered(i64),
    Missed,
    NoAnswer,
    Declined,
    Cancelled,
    /// Our own sound broke before the answer.
    NoSound,
}

fn outcome(facts: Option<CallFacts>, reason: &str, now_ms: i64) -> Outcome {
    let dialed = facts.map(|f| f.dialed);
    if let Some(at) = facts.and_then(|f| f.answered_at_ms) {
        let end = End::Answered(now_ms.saturating_sub(at).max(0));
        return Outcome { outgoing: dialed == Some(true), end };
    }
    let (outgoing, end) = match reason {
        "rejected" => (false, End::Declined),
        "remote_reject" => (true, End::Declined),
        "ui_hangup" => (true, End::Cancelled),
        "no_answer" => (true, End::NoAnswer),
        "missed" => (false, End::Missed),
        "media_failed" if dialed == Some(true) => (true, End::NoSound),
        // They hung up, or the connection went, while it rang.
        _ if dialed == Some(true) => (true, End::NoAnswer),
        _ => (false, End::Missed),
    };
    Outcome { outgoing, end }
}

fn summary_text(kind: &str, end: End) -> String {
    match end {
        End::Answered(ms) => format!("{kind} · {}", format_duration(ms)),
        End::Missed => format!("Missed {}", kind.to_lowercase()),
        End::NoAnswer => format!("{kind} · no answer"),
        End::Declined => format!("{kind} · declined"),
        End::Cancelled => format!("{kind} · cancelled"),
        End::NoSound => format!("{kind} · no sound"),
    }
}

/// Whether a chat's newest line is a call that nobody answered on this device.
pub fn is_missed_call(preview: &str) -> bool {
    [VOICE_CALL, VIDEO_CALL].iter().any(|kind| {
        // Chats from older versions have it with a capital letter.
        preview == summary_text(kind, End::Missed) || preview == format!("Missed {kind}")
    })
}

/// Nobody hears of a missed call later than this. Something older is a wrong clock.
const LATEST_NEWS_MS: i64 = 30 * 24 * 3600 * 1000;

/// When a call ended. This device may learn of a missed one only afterwards, for example when the
/// password is typed, so there it is the time that the caller signed (`told_ms`), as with a message.
fn ended_at(end: End, told_ms: Option<i64>, now_ms: i64) -> i64 {
    match told_ms {
        Some(told) if end == End::Missed && now_ms.saturating_sub(told) <= LATEST_NEWS_MS => {
            told.min(now_ms)
        }
        _ => now_ms,
    }
}

/// Append a local-only call summary to the peer transcript (no wire send).
pub fn record_call_ended(snap: &ActiveCallSnapshot, reason: &str) {
    record_end(snap, reason, None);
}

fn record_end(snap: &ActiveCallSnapshot, reason: &str, told_ms: Option<i64>) {
    let now = now_ms();
    let Outcome { outgoing, end } = outcome(call_facts(&snap.call_id), reason, now);
    let ended = ended_at(end, told_ms, now);
    if outgoing && matches!(end, End::Declined | End::NoAnswer) {
        crate::call_dial::ended(&snap.call_id, end == End::Declined);
    }
    let Some(ns) = crate::dm_event_handler::active_app_namespace() else {
        return;
    };
    let peer = snap.peer_public_key_hex.trim();
    if peer.is_empty() {
        return;
    }
    let kind = call_kind(snap);
    let text = summary_text(kind, end);
    let talked = if let End::Answered(ms) = end { ms } else { 0 };
    let line = StoredChatLine {
        local_id: format!("call-{}-{}", snap.call_id, now),
        text,
        outgoing,
        from: if outgoing {
            None
        } else {
            Some(peer.to_string())
        },
        message_id: Some(format!("call-{}", snap.call_id)),
        delivery: "read".into(),
        created_at_ms: Some(ended),
        received_at_ms: if outgoing { None } else { Some(now) },
        read_ack_sent: true,
        played_ack_sent: false,
        no_proof: false,
        proof: None,
        receipt: None,
        about: None,
        msg_kind: "call_event".into(),
        duration_ms: Some(u32::try_from(talked).unwrap_or(u32::MAX)),
        audio_path: None,
        file_name: None,
        caption: None,
        mime_type: None,
        size_bytes: None,
        local_path: None,
    };
    let added = crate::dm_transcript_store::append_if_new(&ns, peer, line);
    // The same end can come twice, and a declined call is no news when the caller hangs up.
    if matches!(added, Ok(true)) && !crate::contacts_v1::is_shut_out(&ns, peer) {
        // Not when the chat is open in front of the person, as with a message.
        let unread = end == End::Missed
            && !crate::connect::ui_session::inbound_suppresses_hub_unread(peer, peer);
        crate::dm_event_handler::restore_preview(&ns, peer, unread);
        if end == End::Missed {
            crate::message_notify::notify_missed_call(peer, kind == VIDEO_CALL, ended);
        }
    }
}

/// Snapshot-based record when ending from UI / remote hangup.
pub fn record_from_active(reason: &str) {
    if let Some(snap) = crate::p2p::call_active::snapshot() {
        record_call_ended(&snap, reason);
    }
}

/// Record a ring that never reached active media (Decline, miss, or remote reject).
pub fn record_ring_outcome(call_id: &str, peer_public_key_hex: &str, video: bool, reason: &str) {
    record_ring_told(call_id, peer_public_key_hex, video, reason, None);
}

/// [`record_ring_outcome`] for an end that the peer signed at `told_ms`, by their clock.
pub(crate) fn record_ring_told(
    call_id: &str,
    peer_public_key_hex: &str,
    video: bool,
    reason: &str,
    told_ms: Option<i64>,
) {
    let call_id = call_id.trim();
    let peer = peer_public_key_hex.trim();
    // Match call_state / media ceilings — refuse pathological ids before transcript write.
    if call_id.is_empty() || call_id.len() > 128 || peer.is_empty() || peer.len() > 192 {
        return;
    }
    let snap = ActiveCallSnapshot {
        call_id: call_id.to_string(),
        peer_public_key_hex: peer.to_string(),
        voice_active: false,
        video_active: video,
        camera_on: false,
        remote_video_on: false,
        had_video: video,
        quiet_since: None,
    };
    record_end(&snap, reason, told_ms);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(dialed: bool, answered_at_ms: Option<i64>) -> Option<CallFacts> {
        Some(CallFacts { dialed, video: false, answered_at_ms })
    }

    #[test]
    fn an_answered_call_counts_from_the_answer_on_both_sides() {
        for dialed in [true, false] {
            for reason in ["ui_hangup", "remote_hangup", "peer_session_lost"] {
                let o = outcome(facts(dialed, Some(100_000)), reason, 123_400);
                assert_eq!(o, Outcome { outgoing: dialed, end: End::Answered(23_400) });
                assert_eq!(summary_text("Video call", o.end), "Video call · 0:23");
            }
        }
        // A short call that was answered is not a missed one.
        let o = outcome(facts(false, Some(100_000)), "remote_hangup", 101_000);
        assert_eq!(summary_text("Voice call", o.end), "Voice call · 0:01");
    }

    #[test]
    fn an_unanswered_call_says_why_and_has_no_length() {
        let line = |facts, reason| {
            let o = outcome(facts, reason, 999_000);
            (o.outgoing, summary_text("Voice call", o.end))
        };
        let caller = facts(true, None);
        assert_eq!(line(caller, "no_answer"), (true, "Voice call · no answer".into()));
        assert_eq!(line(caller, "peer_session_lost"), (true, "Voice call · no answer".into()));
        assert_eq!(line(caller, "remote_reject"), (true, "Voice call · declined".into()));
        assert_eq!(line(caller, "ui_hangup"), (true, "Voice call · cancelled".into()));
        // Our own sound that broke says nothing about the other side.
        assert_eq!(line(caller, "media_failed"), (true, "Voice call · no sound".into()));
        let called = facts(false, None);
        assert_eq!(line(called, "missed"), (false, "Missed voice call".into()));
        assert_eq!(line(called, "remote_hangup"), (false, "Missed voice call".into()));
        assert_eq!(line(called, "rejected"), (false, "Voice call · declined".into()));
        // Nothing known of the call, for example after a restart.
        assert_eq!(line(None, "remote_hangup"), (false, "Missed voice call".into()));
    }

    #[test]
    fn a_missed_call_has_the_time_of_the_caller() {
        let (now, told) = (10_000_000_000, Some(9_999_000_000));
        assert_eq!(ended_at(End::Missed, told, now), 9_999_000_000);
        assert_eq!(ended_at(End::Declined, told, now), now);
        assert_eq!(ended_at(End::Missed, None, now), now);
        // Clocks that are wrong, or messages of long ago.
        assert_eq!(ended_at(End::Missed, Some(now + 60_000), now), now);
        for wrong in [0, i64::MIN, now - LATEST_NEWS_MS - 1] {
            assert_eq!(ended_at(End::Missed, Some(wrong), now), now);
        }
    }

    #[test]
    fn record_ring_outcome_ignores_pathological_ids() {
        // Must not panic or attempt a transcript write with absurd keys.
        record_ring_outcome(&"c".repeat(200), &"aa".repeat(33), false, "missed");
        record_ring_outcome("ok-call", &"p".repeat(300), true, "missed");
        record_ring_outcome("", &"aa".repeat(33), false, "missed");
    }
}
