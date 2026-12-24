//! Process-wide reachability mode and escalation counters.

use std::net::SocketAddr;
use std::sync::Mutex;

use super::classify::FailureClass;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReachabilityMode {
    #[default]
    Direct,
    Alternate,
}

#[derive(Debug, Default)]
struct ReachabilityState {
    mode: ReachabilityMode,
    last_class: Option<FailureClass>,
    last_reason: String,
    ambiguous_failures: u32,
    socks: Option<SocketAddr>,
}

static STATE: Mutex<ReachabilityState> = Mutex::new(ReachabilityState {
    mode: ReachabilityMode::Direct,
    last_class: None,
    last_reason: String::new(),
    ambiguous_failures: 0,
    socks: None,
});

/// Ambiguous failures with working internet before escalating to alternate path.
pub const AMBIGUOUS_ESCALATE_THRESHOLD: u32 = 2;

fn with_state<F, R>(f: F) -> R
where
    F: FnOnce(&mut ReachabilityState) -> R,
{
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

pub fn current_mode() -> ReachabilityMode {
    with_state(|s| s.mode)
}

pub fn status_snapshot() -> (
    ReachabilityMode,
    Option<FailureClass>,
    String,
    Option<SocketAddr>,
) {
    with_state(|s| (s.mode, s.last_class, s.last_reason.clone(), s.socks))
}

pub fn ws_connect_prefer_socks_first() -> bool {
    matches!(current_mode(), ReachabilityMode::Alternate)
}

pub fn note_direct_failure(class: FailureClass, reason: &str) {
    with_state(|s| {
        s.last_class = Some(class);
        s.last_reason = reason.to_string();
        if class == FailureClass::Ambiguous {
            s.ambiguous_failures = s.ambiguous_failures.saturating_add(1);
        } else if class == FailureClass::LikelyCensorship {
            s.ambiguous_failures = s.ambiguous_failures.saturating_add(1);
        }
    });
}

pub fn should_escalate(class: FailureClass, internet_probe: Option<bool>) -> bool {
    match class {
        FailureClass::Offline
        | FailureClass::LocalCaptiveOrDnsBroken
        | FailureClass::AuthOrConfig => false,
        FailureClass::LikelyCensorship => true,
        FailureClass::Ambiguous => {
            let count = with_state(|s| s.ambiguous_failures);
            count >= AMBIGUOUS_ESCALATE_THRESHOLD && internet_probe == Some(true)
        }
    }
}

pub fn enter_alternate(socks: SocketAddr) {
    with_state(|s| {
        s.mode = ReachabilityMode::Alternate;
        s.socks = Some(socks);
    });
}

pub fn reset_to_direct_on_success() {
    with_state(|s| {
        s.mode = ReachabilityMode::Direct;
        s.ambiguous_failures = 0;
        s.last_class = None;
        s.last_reason.clear();
    });
}

pub fn reachability_force_direct() {
    with_state(|s| {
        s.mode = ReachabilityMode::Direct;
        s.ambiguous_failures = 0;
        s.socks = None;
    });
}

pub fn active_socks() -> Option<SocketAddr> {
    with_state(|s| {
        if s.mode == ReachabilityMode::Alternate {
            s.socks
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_escalate_policy_table() {
        assert!(!should_escalate(FailureClass::Offline, Some(true)));
        assert!(!should_escalate(
            FailureClass::LocalCaptiveOrDnsBroken,
            Some(true)
        ));
        assert!(!should_escalate(FailureClass::AuthOrConfig, Some(true)));
        assert!(should_escalate(FailureClass::LikelyCensorship, None));
        assert!(!should_escalate(FailureClass::Ambiguous, Some(true)));
        note_direct_failure(FailureClass::Ambiguous, "one");
        assert!(!should_escalate(FailureClass::Ambiguous, Some(true)));
        note_direct_failure(FailureClass::Ambiguous, "two");
        assert!(should_escalate(FailureClass::Ambiguous, Some(true)));
        assert!(!should_escalate(FailureClass::Ambiguous, Some(false)));
        reachability_force_direct();
    }
}
