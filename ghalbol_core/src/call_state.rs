//! In-memory voice-call state (one active call per remote pubkey).

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::call_sig_v1::CallSigKind;

/// Match Makepad `CallController._maxLiveInviteAgeMs` — invites and ringing UI must not outlive this.
pub const MAX_LIVE_CALL_INVITE_AGE_MS: i64 = 45_000;
/// A call rings this long, and an invitation counts as fresh, while calls go through Tor's slowest
/// entrance on our side or the peer's: there the invitation alone may take most of the usual time.
const SLOWEST_RING_MS: i64 = 90_000;

pub(crate) fn longest_ring_ms() -> i64 {
    match crate::reachability::slowest_pace() {
        crate::reachability::Pace::Slowest => SLOWEST_RING_MS,
        _ => MAX_LIVE_CALL_INVITE_AGE_MS,
    }
}
/// Match transport/call_media call_id ceiling — reject before HashMap insert.
const MAX_CALL_ID_CHARS: usize = 128;
/// Bound concurrent peer call rows under invite storms.
const MAX_PEER_CALL_ROWS: usize = 256;

fn validate_call_id(call_id: &str) -> Result<(), String> {
    let t = call_id.trim();
    if t.is_empty() || t.len() > MAX_CALL_ID_CHARS {
        return Err("call_id invalid".into());
    }
    Ok(())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn call_invite_is_live(created_at_ms: i64, now_ms: i64) -> bool {
    if created_at_ms <= 0 {
        return false;
    }
    // Two devices' clocks differ, often by more than an invite takes to arrive, so a fresh
    // invite can look like it comes from the future.
    now_ms.saturating_sub(created_at_ms).saturating_abs() <= longest_ring_ms()
}

/// True while our own dial with this id is not answered yet.
pub fn is_dialing(call_id: &str) -> bool {
    store().lock().is_ok_and(|g| {
        g.values()
            .any(|c| c.call_id == call_id && c.phase == CallPhase::OutgoingRinging)
    })
}

/// True when a different call with this peer is ringing or connected.
pub fn peer_in_other_call(peer_pk_hex: &str, call_id: &str) -> bool {
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    store()
        .lock()
        .is_ok_and(|g| g.get(&key).is_some_and(|c| c.call_id != call_id))
}

/// True when we know this call with this peer: ringing either way, or connected.
pub fn peer_in_call(peer_pk_hex: &str, call_id: &str) -> bool {
    store().lock().is_ok_and(|g| {
        g.iter().any(|(pk, c)| {
            c.call_id == call_id && crate::public_key_util::same_contact_pk(pk, peer_pk_hex)
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    Idle,
    OutgoingRinging,
    IncomingRinging,
    Connected,
}

#[derive(Clone, Debug)]
struct PeerCall {
    call_id: String,
    phase: CallPhase,
    video_enabled: bool,
    /// When [phase] last changed — used to expire stuck ringing after hangup loss.
    phase_at_ms: i64,
}

fn store() -> &'static Mutex<HashMap<String, PeerCall>> {
    static S: OnceLock<Mutex<HashMap<String, PeerCall>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the chat's line about a call needs. Kept apart from the call rows, which are gone by the
/// time the line is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallFacts {
    /// We called them.
    pub dialed: bool,
    /// The invite asked for video.
    pub video: bool,
    /// When it was answered, by our own clock.
    pub answered_at_ms: Option<i64>,
}

const MAX_CALL_FACTS: usize = 64;

fn facts() -> &'static Mutex<VecDeque<(String, CallFacts)>> {
    static F: OnceLock<Mutex<VecDeque<(String, CallFacts)>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// The first note about a call id stays: another invite with the same id changes nothing.
fn note_ringing(call_id: &str, dialed: bool, video: bool) {
    let Ok(mut f) = facts().lock() else { return };
    if f.iter().any(|(id, _)| id == call_id) {
        return;
    }
    if f.len() >= MAX_CALL_FACTS {
        f.pop_front();
    }
    f.push_back((call_id.to_string(), CallFacts { dialed, video, answered_at_ms: None }));
}

/// An invite that came too late to ring. The hangup behind it does not say what kind of call it was.
pub fn note_late_invite(call_id: &str, video: bool) {
    note_ringing(call_id, false, video);
}

fn note_answered(call_id: &str) {
    let Ok(mut f) = facts().lock() else { return };
    if let Some((_, c)) = f.iter_mut().find(|(id, _)| id == call_id) {
        c.answered_at_ms.get_or_insert(now_ms());
    }
}

/// How this call began, also after it has ended.
pub fn call_facts(call_id: &str) -> Option<CallFacts> {
    let f = facts().lock().ok()?;
    f.iter().find(|(id, _)| id == call_id).map(|(_, c)| *c)
}

pub fn clear_all_calls() {
    if let Ok(mut g) = store().lock() {
        g.clear();
    }
}

/// Active `(peer_pk_hex, call_id)` pairs for privacy teardown when the UI session ends.
pub fn store_for_teardown() -> Result<Vec<(String, String)>, ()> {
    let Ok(g) = store().lock() else {
        return Err(());
    };
    Ok(g.iter()
        .map(|(pk, c)| (pk.clone(), c.call_id.clone()))
        .collect())
}

/// One ring dropped by [expire_stale_ringing] (peer wire, call id, was inbound).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpiredRing {
    pub peer_public_key_hex: String,
    pub call_id: String,
    pub incoming: bool,
    pub video_enabled: bool,
}

/// Drop [CallPhase::IncomingRinging] / [CallPhase::OutgoingRinging] older than [longest_ring_ms].
/// Returns each expired ring so callers can record missed / cancelled history.
pub fn expire_stale_ringing(now_ms: i64) -> Vec<ExpiredRing> {
    let Ok(mut g) = store().lock() else {
        return Vec::new();
    };
    let mut expired = Vec::new();
    let longest = longest_ring_ms();
    g.retain(|pk, c| {
        let ringing = matches!(
            c.phase,
            CallPhase::IncomingRinging | CallPhase::OutgoingRinging
        );
        if !ringing || now_ms.saturating_sub(c.phase_at_ms) <= longest {
            return true;
        }
        expired.push(ExpiredRing {
            peer_public_key_hex: pk.clone(),
            call_id: c.call_id.clone(),
            incoming: c.phase == CallPhase::IncomingRinging,
            video_enabled: c.video_enabled,
        });
        false
    });
    expired
}

/// What a ringing call says of itself: whoever answers wants to know before if it is a video call.
pub fn incoming_title(video: bool) -> String {
    let kind = crate::i18n::tc(if video { "video_call" } else { "voice_call" });
    format!("{} · {kind}", crate::i18n::tc("notify_incoming_call"))
}

/// Whether the live call for `peer` was started as video (invite / connected).
pub fn peer_call_video_enabled(peer_pk_hex: &str) -> bool {
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    store()
        .lock()
        .ok()
        .and_then(|g| g.get(&key).map(|c| c.video_enabled))
        .unwrap_or(false)
}

pub fn clear_peer(peer_pk_hex: &str) {
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    if let Ok(mut g) = store().lock() {
        g.remove(&key);
    }
}

pub fn peer_call_phase(peer_pk_hex: &str) -> CallPhase {
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    store()
        .lock()
        .ok()
        .and_then(|g| g.get(&key).map(|c| c.phase))
        .unwrap_or(CallPhase::Idle)
}

/// First inbound ring waiting for the user (for UI restore when the app was killed).
/// Callers that care about TTL must run [expire_stale_ringing] first so history can be recorded.
pub fn first_incoming_ringing() -> Option<(String, String)> {
    let Ok(g) = store().lock() else {
        return None;
    };
    for (pk, call) in g.iter() {
        if call.phase == CallPhase::IncomingRinging {
            return Some((pk.clone(), call.call_id.clone()));
        }
    }
    None
}

/// Answered on this device a moment ago: the sound of the call may not have started yet, and until
/// then `p2p_call_status` knows no call. Bounded, so that sound that never starts ends this too.
#[cfg(any(test, target_os = "android"))]
pub fn just_answered(now: i64) -> bool {
    store().lock().is_ok_and(|g| {
        g.values()
            .any(|c| c.phase == CallPhase::Connected && (0..5_000).contains(&(now - c.phase_at_ms)))
    })
}

/// First outbound ring (caller waiting for peer accept) — never show Accept here.
pub fn first_outgoing_ringing() -> Option<(String, String)> {
    let Ok(g) = store().lock() else {
        return None;
    };
    for (pk, call) in g.iter() {
        if call.phase == CallPhase::OutgoingRinging {
            return Some((pk.clone(), call.call_id.clone()));
        }
    }
    None
}

/// Age of the current inbound ring, for UI stale checks.
pub fn incoming_ring_age_ms(now_ms: i64) -> Option<i64> {
    let Ok(g) = store().lock() else {
        return None;
    };
    for call in g.values() {
        if call.phase == CallPhase::IncomingRinging {
            return Some(now_ms.saturating_sub(call.phase_at_ms));
        }
    }
    None
}

#[cfg(test)]
pub fn phase_for_peer(peer_pk_hex: &str) -> CallPhase {
    snapshot_for_peer(peer_pk_hex).phase
}

#[cfg(any(target_os = "ios", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSnapshot {
    pub phase: CallPhase,
    pub call_id: Option<String>,
    pub video_enabled: bool,
}

#[cfg(any(target_os = "ios", test))]
pub fn snapshot_for_peer(peer_pk_hex: &str) -> CallSnapshot {
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    store()
        .lock()
        .ok()
        .and_then(|g| g.get(&key).cloned())
        .map(|c| CallSnapshot {
            phase: c.phase,
            call_id: Some(c.call_id),
            video_enabled: c.video_enabled,
        })
        .unwrap_or(CallSnapshot {
            phase: CallPhase::Idle,
            call_id: None,
            video_enabled: false,
        })
}

fn fresh_call(call_id: String, phase: CallPhase, video_enabled: bool) -> PeerCall {
    PeerCall {
        call_id,
        phase,
        video_enabled,
        phase_at_ms: now_ms(),
    }
}

/// True when invite/accept payload advertises audio+video (or video-only).
pub fn invite_payload_wants_video(payload: &serde_json::Value) -> bool {
    matches!(
        payload
            .get("media")
            .and_then(|v| v.as_str())
            .map(str::trim),
        Some("audio_video" | "video")
    )
}

/// Apply an **outbound** signal before enqueueing to the network.
/// `invite_video` is honored for [CallSigKind::Invite] only.
pub fn apply_outbound_ex(
    peer_pk_hex: &str,
    call_id: &str,
    kind: CallSigKind,
    invite_video: bool,
) -> Result<(), String> {
    validate_call_id(call_id)?;
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    let mut g = store().lock().map_err(|_| "call state lock".to_string())?;
    let cur = g.get(&key).cloned();
    match kind {
        CallSigKind::Invite => {
            match cur {
                None => {
                    if g.len() >= MAX_PEER_CALL_ROWS {
                        return Err("too many active calls".into());
                    }
                    g.insert(
                        key,
                        fresh_call(
                            call_id.to_string(),
                            CallPhase::OutgoingRinging,
                            invite_video,
                        ),
                    );
                    note_ringing(call_id, true, invite_video);
                    crate::call_dial::begin(call_id);
                }
                // Idempotent: host applies before enqueue; the outbound worker applies again.
                Some(c)
                    if c.phase == CallPhase::OutgoingRinging && c.call_id == call_id =>
                {
                    if invite_video && !c.video_enabled {
                        g.insert(
                            key,
                            PeerCall {
                                video_enabled: true,
                                ..c
                            },
                        );
                    }
                }
                Some(_) => {
                    return Err("call already active with this contact".to_string());
                }
            }
        }
        CallSigKind::Ringing => {
            if !cur.is_some_and(|c| c.call_id == call_id && c.phase == CallPhase::IncomingRinging) {
                return Err("does not ring here".to_string());
            }
        }
        CallSigKind::Accept => {
            let Some(c) = cur else {
                return Err("no call to accept".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            match c.phase {
                CallPhase::IncomingRinging => {
                    g.insert(
                        key,
                        fresh_call(call_id.to_string(), CallPhase::Connected, c.video_enabled),
                    );
                    note_answered(call_id);
                }
                CallPhase::Connected => {}
                _ => return Err("call not in incoming_ringing".to_string()),
            }
        }
        CallSigKind::Reject | CallSigKind::Hangup => {
            g.remove(&key);
        }
        CallSigKind::VideoOn => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            if c.phase != CallPhase::Connected {
                return Err("video_on only when connected".to_string());
            }
            g.insert(
                key,
                fresh_call(call_id.to_string(), CallPhase::Connected, true),
            );
        }
        CallSigKind::VideoOff => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            g.insert(
                key,
                PeerCall {
                    call_id: call_id.to_string(),
                    phase: c.phase,
                    video_enabled: false,
                    phase_at_ms: c.phase_at_ms,
                },
            );
        }
        CallSigKind::SdpOffer | CallSigKind::SdpAnswer | CallSigKind::Ice => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
        }
        CallSigKind::KeyRequest => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            if c.phase != CallPhase::Connected {
                return Err("key_request only when connected".to_string());
            }
        }
    }
    Ok(())
}

/// Apply an **inbound** signal after cryptographic verify.
/// `invite_video` is honored for [CallSigKind::Invite] only.
pub fn apply_inbound_ex(
    peer_pk_hex: &str,
    call_id: &str,
    kind: CallSigKind,
    invite_video: bool,
) -> Result<(), String> {
    validate_call_id(call_id)?;
    let key = peer_pk_hex.trim().to_ascii_lowercase();
    let mut g = store().lock().map_err(|_| "call state lock".to_string())?;
    let cur = g.get(&key).cloned();
    match kind {
        CallSigKind::Invite => {
            match cur {
                None => {
                    if g.len() >= MAX_PEER_CALL_ROWS {
                        return Err("too many active calls".into());
                    }
                    g.insert(
                        key,
                        fresh_call(
                            call_id.to_string(),
                            CallPhase::IncomingRinging,
                            invite_video,
                        ),
                    );
                    note_ringing(call_id, false, invite_video);
                }
                Some(c) if c.phase == CallPhase::OutgoingRinging => {
                    // Glare: both sides tapped Call — lower call_id is the canonical call.
                    if call_id < c.call_id.as_str() {
                        g.insert(
                            key,
                            fresh_call(
                                call_id.to_string(),
                                CallPhase::IncomingRinging,
                                invite_video,
                            ),
                        );
                        note_ringing(call_id, false, invite_video);
                    } else {
                        return Err("busy".to_string());
                    }
                }
                Some(_) => return Err("busy".to_string()),
            }
        }
        CallSigKind::Ringing => {
            if !cur.is_some_and(|c| c.call_id == call_id && c.phase == CallPhase::OutgoingRinging) {
                return Err("not dialing".to_string());
            }
        }
        CallSigKind::Accept => {
            let Some(c) = cur else {
                return Err("no outgoing call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            match c.phase {
                CallPhase::OutgoingRinging => {
                    g.insert(
                        key,
                        fresh_call(call_id.to_string(), CallPhase::Connected, c.video_enabled),
                    );
                    note_answered(call_id);
                }
                CallPhase::Connected => {}
                _ => return Err("accept on unexpected phase".to_string()),
            }
        }
        CallSigKind::Reject | CallSigKind::Hangup => {
            // One that is late, from an earlier call, must not end the present one.
            if cur.is_some_and(|c| c.call_id == call_id) {
                g.remove(&key);
            }
        }
        CallSigKind::VideoOn => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            g.insert(
                key,
                PeerCall {
                    call_id: call_id.to_string(),
                    phase: c.phase,
                    video_enabled: true,
                    phase_at_ms: c.phase_at_ms,
                },
            );
        }
        CallSigKind::VideoOff => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            g.insert(
                key,
                PeerCall {
                    call_id: call_id.to_string(),
                    phase: c.phase,
                    video_enabled: false,
                    phase_at_ms: c.phase_at_ms,
                },
            );
        }
        CallSigKind::SdpOffer | CallSigKind::SdpAnswer | CallSigKind::Ice => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
        }
        CallSigKind::KeyRequest => {
            let Some(c) = cur else {
                return Err("no active call".to_string());
            };
            if c.call_id != call_id {
                return Err("call_id mismatch".to_string());
            }
            // No phase change — peer asked us to emit a video keyframe.
        }
    }
    Ok(())
}

/// These tests share the one call table and the one active call of the process.
#[cfg(test)]
pub(crate) fn lock_call_state_tests() -> std::sync::MutexGuard<'static, ()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    // A failed test must not fail the ones waiting behind it.
    L.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|failed| failed.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_sig_v1::CallSigKind;

    #[test]
    fn invite_is_live_when_our_clock_is_behind() {
        let now = 1_800_000_000_000;
        assert!(call_invite_is_live(now + 1_000, now));
        assert!(call_invite_is_live(now - 1_000, now));
        assert!(!call_invite_is_live(now - MAX_LIVE_CALL_INVITE_AGE_MS - 1, now));
        assert!(!call_invite_is_live(now + MAX_LIVE_CALL_INVITE_AGE_MS + 1, now));
        assert!(!call_invite_is_live(0, now));
    }

    #[test]
    fn a_late_video_invite_is_remembered_as_video() {
        let _lock = lock_call_state_tests();
        note_late_invite("late-video", true);
        note_late_invite("late-voice", false);
        assert_eq!(call_facts("late-video"), Some(CallFacts { dialed: false, video: true, answered_at_ms: None }));
        assert!(!call_facts("late-voice").unwrap().video);
    }

    #[test]
    fn facts_outlive_the_call_and_keep_the_first_answer() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0335b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "facts-1", CallSigKind::Invite, false).unwrap();
        assert_eq!(call_facts("facts-1"), Some(CallFacts { dialed: true, video: false, answered_at_ms: None }));
        apply_inbound_ex(PK, "facts-1", CallSigKind::Accept, false).unwrap();
        let answered = call_facts("facts-1").unwrap();
        assert!(answered.answered_at_ms.is_some());
        // Turning the camera on renews the call row, not the answer.
        std::thread::sleep(std::time::Duration::from_millis(5));
        apply_outbound_ex(PK, "facts-1", CallSigKind::VideoOn, false).unwrap();
        apply_inbound_ex(PK, "facts-1", CallSigKind::Hangup, false).unwrap();
        assert_eq!(call_facts("facts-1"), Some(answered));
        apply_inbound_ex(PK, "facts-1", CallSigKind::Invite, false).unwrap();
        assert_eq!(call_facts("facts-1"), Some(answered));
        apply_inbound_ex(PK, "facts-1", CallSigKind::Hangup, false).unwrap();

        apply_inbound_ex(PK, "facts-2", CallSigKind::Invite, false).unwrap();
        apply_outbound_ex(PK, "facts-2", CallSigKind::Accept, false).unwrap();
        let answered = call_facts("facts-2").unwrap();
        assert!(!answered.dialed && answered.answered_at_ms.is_some());
        clear_all_calls();
    }

    #[test]
    fn an_answered_call_is_known_before_its_sound_starts() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0345b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_inbound_ex(PK, "gap", CallSigKind::Invite, false).unwrap();
        assert!(!just_answered(now_ms()), "it still rings");
        apply_outbound_ex(PK, "gap", CallSigKind::Accept, false).unwrap();
        assert!(just_answered(now_ms()));
        assert!(!just_answered(now_ms() + 6_000));
        apply_inbound_ex(PK, "gap", CallSigKind::Hangup, false).unwrap();
        assert!(!just_answered(now_ms()), "the other side has hung up");
        clear_all_calls();
    }

    #[test]
    fn a_late_end_of_an_earlier_call_leaves_the_present_one() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0345b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "now", CallSigKind::Invite, false).unwrap();
        for kind in [CallSigKind::Reject, CallSigKind::Hangup] {
            assert!(peer_in_other_call(PK, "earlier"));
            apply_inbound_ex(PK, "earlier", kind, false).unwrap();
            assert_eq!(phase_for_peer(PK), CallPhase::OutgoingRinging);
        }
        assert!(!peer_in_other_call(PK, "now"));
        apply_inbound_ex(PK, "now", CallSigKind::Reject, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::Idle);
    }

    #[test]
    fn peer_in_call_needs_the_same_call() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0325b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        assert!(!peer_in_call(PK, "call-1"));
        apply_inbound_ex(PK, "call-1", CallSigKind::Invite, true).unwrap();
        assert!(peer_in_call(PK, "call-1"));
        assert!(!peer_in_call(PK, "call-2"));
        clear_all_calls();
        assert!(!peer_in_call(PK, "call-1"));
    }

    #[test]
    fn glare_simultaneous_outbound_invites() {
        let _lock = lock_call_state_tests();
        // Each test must use a unique key because `call_state` is global process state and
        // lib tests run concurrently.
        const PK: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "call-bbb", CallSigKind::Invite, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::OutgoingRinging);
        apply_inbound_ex(PK, "call-aaa", CallSigKind::Invite, false).unwrap();
        let snap = snapshot_for_peer(PK);
        assert_eq!(snap.phase, CallPhase::IncomingRinging);
        assert_eq!(snap.call_id.as_deref(), Some("call-aaa"));

        clear_all_calls();
        apply_outbound_ex(PK, "call-aaa", CallSigKind::Invite, false).unwrap();
        assert!(apply_inbound_ex(PK, "call-bbb", CallSigKind::Invite, false).is_err());
        assert_eq!(phase_for_peer(PK), CallPhase::OutgoingRinging);
        assert_eq!(snapshot_for_peer(PK).call_id.as_deref(), Some("call-aaa"));
    }

    #[test]
    fn expire_stale_ringing_clears_old_inbound() {
        let _lock = lock_call_state_tests();
        const PK: &str = "03f1b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        let t0 = now_ms();
        apply_inbound_ex(PK, "call-stale", CallSigKind::Invite, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::IncomingRinging);
        let expired = expire_stale_ringing(t0 + MAX_LIVE_CALL_INVITE_AGE_MS + 1_000);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].call_id, "call-stale");
        assert!(expired[0].incoming);
        assert!(!expired[0].video_enabled);
        assert_eq!(phase_for_peer(PK), CallPhase::Idle);
        assert!(first_incoming_ringing().is_none());
    }

    #[test]
    fn expire_stale_video_invite_preserves_video_flag() {
        let _lock = lock_call_state_tests();
        const PK: &str = "03a1b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        let t0 = now_ms();
        apply_inbound_ex(PK, "call-vid", CallSigKind::Invite, true).unwrap();
        assert!(peer_call_video_enabled(PK));
        let expired = expire_stale_ringing(t0 + MAX_LIVE_CALL_INVITE_AGE_MS + 1_000);
        assert_eq!(expired.len(), 1);
        assert!(expired[0].video_enabled);
    }

    #[test]
    fn invite_payload_wants_video_parses_media() {
        assert!(invite_payload_wants_video(&serde_json::json!({
            "media": "audio_video"
        })));
        assert!(invite_payload_wants_video(&serde_json::json!({ "media": "video" })));
        assert!(!invite_payload_wants_video(&serde_json::json!({ "media": "audio" })));
        assert!(!invite_payload_wants_video(&serde_json::json!({})));
    }

    #[test]
    fn duplicate_outbound_invite_same_call_id_is_idempotent() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0365b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "call-dup", CallSigKind::Invite, false).unwrap();
        apply_outbound_ex(PK, "call-dup", CallSigKind::Invite, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::OutgoingRinging);
    }

    #[test]
    fn accept_rejects_wrong_call_id_while_ringing() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0395b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_inbound_ex(PK, "call-real", CallSigKind::Invite, false).unwrap();
        assert!(apply_outbound_ex(PK, "call-other", CallSigKind::Accept, false).is_err());
        assert_eq!(phase_for_peer(PK), CallPhase::IncomingRinging);
    }

    #[test]
    fn hangup_on_idle_is_harmless() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0375b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "gone", CallSigKind::Hangup, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::Idle);
    }

    #[test]
    fn duplicate_outbound_accept_is_idempotent_when_connected() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0385b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_inbound_ex(PK, "call-acc", CallSigKind::Invite, false).unwrap();
        apply_outbound_ex(PK, "call-acc", CallSigKind::Accept, false).unwrap();
        apply_outbound_ex(PK, "call-acc", CallSigKind::Accept, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::Connected);
    }

    #[test]
    fn inbound_accept_rejects_while_incoming_ringing() {
        let _lock = lock_call_state_tests();
        const PK: &str = "0399b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_inbound_ex(PK, "call-in", CallSigKind::Invite, false).unwrap();
        assert!(apply_inbound_ex(PK, "call-in", CallSigKind::Accept, false).is_err());
        assert_eq!(phase_for_peer(PK), CallPhase::IncomingRinging);
    }

    #[test]
    fn duplicate_inbound_accept_idempotent_on_outgoing_ringing() {
        let _lock = lock_call_state_tests();
        const PK: &str = "03a9b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        apply_outbound_ex(PK, "call-out", CallSigKind::Invite, false).unwrap();
        apply_inbound_ex(PK, "call-out", CallSigKind::Accept, false).unwrap();
        apply_inbound_ex(PK, "call-out", CallSigKind::Accept, false).unwrap();
        assert_eq!(phase_for_peer(PK), CallPhase::Connected);
    }

    #[test]
    fn reject_oversized_or_empty_call_id() {
        let _lock = lock_call_state_tests();
        const PK: &str = "03b9b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        clear_all_calls();
        let huge = "c".repeat(MAX_CALL_ID_CHARS + 1);
        assert!(apply_outbound_ex(PK, &huge, CallSigKind::Invite, false).is_err());
        assert!(apply_inbound_ex(PK, "", CallSigKind::Invite, false).is_err());
        assert_eq!(phase_for_peer(PK), CallPhase::Idle);
    }
}
