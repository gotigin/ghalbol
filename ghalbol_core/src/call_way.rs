//! Which way a call goes, for the people in it. Only told here, never chosen.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallWay {
    /// From one device straight to the other.
    Direct,
    #[default]
    Server,
    /// To our server through Tor, from either side.
    HiddenRoute,
}

/// How the connect session with a peer runs. Peers that are not here: through the server.
static SESSIONS: Mutex<BTreeMap<String, CallWay>> = Mutex::new(BTreeMap::new());

fn sessions() -> MutexGuard<'static, BTreeMap<String, CallWay>> {
    SESSIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// With every new session.
pub(crate) fn note_session(peer: &str, way: CallWay) {
    if way == CallWay::Server {
        sessions().remove(peer);
    } else {
        sessions().insert(peer.to_string(), way);
    }
}

/// The way of the call's media at this moment.
pub(crate) fn of(call_id: &str, peer: &str) -> CallWay {
    if crate::call_direct::is_direct(call_id) {
        return CallWay::Direct;
    }
    // Over UDP through the server. Tor carries no UDP.
    if crate::call_direct::has_link(call_id) {
        return CallWay::Server;
    }
    // On the connect session, which has no link in `call_direct` even in the same network.
    let peer = crate::connect::types::session_peer_from_identity_wire(peer);
    peer.ok().and_then(|peer| sessions().get(&peer).copied()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_takes_the_place_of_the_last_one() {
        let peer = crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let now = || of("no-such-call", &peer);
        assert_eq!(now(), CallWay::Server);
        for way in [CallWay::HiddenRoute, CallWay::Direct, CallWay::Server] {
            note_session(&peer, way);
            assert_eq!(now(), way);
        }
    }
}
