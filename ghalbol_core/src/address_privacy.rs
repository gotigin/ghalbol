//! Who may see this device's network address.
//!
//! A direct connection shows each side the other's address; the coord bridge does not. Each device
//! decides for itself, before it sends an address or a packet to the other person, whether it
//! starts the connection or answers one:
//!   1. "Hide my address" in settings is on: nobody;
//!   2. the person is not in the contacts, or is blocked: not them;
//!   3. the contact's own "Hide my address" is on: not them;
//!   4. otherwise: them.
//!
//! The other side is not told why there is no direct connection.

use crate::app_paths::storage_config_for_namespace;

/// The switch in settings. If it cannot be read, the address stays hidden.
pub(crate) fn hidden_from_everyone(app_namespace: Option<&str>) -> bool {
    let Some(ns) = app_namespace else {
        return true;
    };
    crate::preferences_v1::hide_address_get(&storage_config_for_namespace(ns)).unwrap_or(true)
}

/// Whether `peer` may see our address, so that a direct connection is fine.
pub(crate) fn may_show_to(app_namespace: Option<&str>, peer: &str) -> bool {
    let Some(ns) = app_namespace else {
        return false;
    };
    !hidden_from_everyone(Some(ns))
        && matches!(
            crate::contacts_v1::find_by_public_key(ns, peer),
            Ok(Some(c)) if c.is_known && !c.is_blocked && !c.hide_address
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::connect::peer_session::{PeerSessionRegistry, start_session_io};
    use crate::connect::session::SessionState;
    use crate::host;
    use crate::keystore_v1::create_keystore_v1;

    const NS: &str = "dev.address.privacy";

    struct Isolate {
        _dir: TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Isolate {
        fn new() -> Self {
            let lock = crate::app_paths::test_storage_isolation_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let dir = TempDir::new().unwrap();
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            Self { _dir: dir, _lock: lock }
        }
    }

    impl Drop for Isolate {
        fn drop(&mut self) {
            crate::app_paths::clear_test_data_directory();
        }
    }

    fn new_identity() -> crate::DecryptedIdentity {
        create_keystore_v1("pw", None).unwrap().1
    }

    #[test]
    fn settings_come_first_then_contact_then_its_own_switch() {
        let _iso = Isolate::new();
        let (friend, other) = (new_identity().identity_wire(), new_identity().identity_wire());
        let shown = |pk: &str| may_show_to(Some(NS), pk);
        assert!(!host::hide_address(NS), "off by default");
        assert!(!shown(&friend), "not in the contacts");

        host::add_contact(NS, &friend, Some("Amina")).unwrap();
        assert!(shown(&friend));
        assert!(!shown(&other));

        host::set_contact_hide_address(NS, &friend, true).unwrap();
        assert!(!shown(&friend));
        host::rename_contact(NS, &friend, "Amina B").unwrap();
        crate::contacts_v1::record_inbound_preview(NS, &friend, "hi", true, Some(5)).unwrap();
        assert!(!shown(&friend), "other changes keep the switch");
        assert!(host::list_roster(NS).unwrap()[0].hide_address);
        host::set_contact_hide_address(NS, &friend, false).unwrap();
        assert!(shown(&friend));

        host::set_hide_address(NS, true).unwrap();
        assert!(!shown(&friend), "settings cover everyone");
        host::set_ui_locale(NS, "hi").unwrap();
        assert!(host::hide_address(NS), "other settings keep the switch");
        host::set_hide_address(NS, false).unwrap();
        assert!(shown(&friend));

        host::set_blocked(NS, &friend, true).unwrap();
        assert!(!shown(&friend));
        assert!(!may_show_to(None, &friend));
    }

    /// Connect a device of ours with `friend`'s; whether ours keeps the session.
    async fn connects(
        ours: &crate::DecryptedIdentity,
        friend: &crate::DecryptedIdentity,
        direct: bool,
        we_dial: bool,
    ) -> bool {
        let side = |id: &crate::DecryptedIdentity| {
            let session = SessionState::new(id.clone(), &[], Some(NS.into())).unwrap();
            let registry = PeerSessionRegistry::new(id.identity_wire());
            (Arc::new(registry), Arc::new(session), id.clone())
        };
        let (a, b) = tokio::io::duplex(1 << 16);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (registry, session, id) = side(ours);
        let (tx, _rx) = std::sync::mpsc::channel();
        let (theirs, their_session, their_id) = side(friend);
        let expect = |id: &crate::DecryptedIdentity| id.identity_wire();
        let (to, from) = (expect(friend), expect(ours));
        tokio::join!(
            start_session_io(
                Arc::clone(&registry), session, id, tx.clone(), to.clone(), we_dial, direct, None, ar,
                aw,
            ),
            // The other device runs in the same process; `false` keeps our rules out of its side.
            start_session_io(
                theirs, their_session, their_id, tx, from, !we_dial, false, None, br, bw,
            ),
        );
        let kept = registry.has_session(&to);
        assert_eq!(!registry.direct_peers().is_empty(), kept && direct);
        registry.abort_all_sessions();
        kept
    }

    #[tokio::test]
    async fn only_the_bridge_reaches_people_who_may_not_see_the_address() {
        let _iso = Isolate::new();
        let (ours, friend) = (new_identity(), new_identity());
        let limit = Duration::from_secs(20);
        tokio::time::timeout(limit, async {
            for we_dial in [true, false] {
                assert!(!connects(&ours, &friend, true, we_dial).await, "stranger, direct");
                assert!(connects(&ours, &friend, false, we_dial).await, "stranger, bridge");
            }
            host::add_contact(NS, &friend.identity_wire(), None).unwrap();
            for we_dial in [true, false] {
                assert!(connects(&ours, &friend, true, we_dial).await, "contact, direct");
            }
            host::set_contact_hide_address(NS, &friend.identity_wire(), true).unwrap();
            assert!(!connects(&ours, &friend, true, false).await, "hidden contact, direct");
            assert!(connects(&ours, &friend, false, false).await, "hidden contact, bridge");
            host::set_contact_hide_address(NS, &friend.identity_wire(), false).unwrap();
            host::set_blocked(NS, &friend.identity_wire(), true).unwrap();
            for (direct, we_dial) in [(true, true), (true, false), (false, true), (false, false)] {
                assert!(!connects(&ours, &friend, direct, we_dial).await, "blocked, direct={direct}");
            }
            host::set_blocked(NS, &friend.identity_wire(), false).unwrap();
            assert!(connects(&ours, &friend, false, false).await, "unblocked, bridge");
            let registry = PeerSessionRegistry::new(ours.identity_wire());
            let state = SessionState::new(ours.clone(), &[], Some(NS.into())).unwrap();
            for (n, id) in [&friend, &new_identity()].into_iter().enumerate() {
                registry.register_session(id.identity_wire(), true, n == 0, Default::default());
            }
            let mut blocked = Vec::new();
            for (block, open) in [(false, 2), (true, 2), (true, 1)] {
                host::set_blocked(NS, &friend.identity_wire(), block).unwrap();
                crate::connect::worker::close_blocked_sessions(&state, &registry, &mut blocked);
                assert_eq!(registry.session_peers().len(), open);
            }
            crate::account_block::block_own_in_test(NS, &ours);
            for direct in [true, false] {
                assert!(!connects(&ours, &new_identity(), direct, false).await, "own account blocked");
            }
        })
        .await
        .unwrap();
    }

    /// The connection may be older than the block.
    #[tokio::test]
    async fn neither_a_blocked_contact_nor_a_call_to_a_blocked_account_rings_on_an_open_session() {
        use crate::call_state::{CallPhase, clear_peer, peer_call_phase};
        use crate::connect::types::PendingCallSignal;
        use crate::connect::util::chrono_now_ms;
        use crate::connect::channel_mux::CHANNEL_MSG;
        use crate::call_sig_v1::CallSigKind;
        use crate::connect::frames::{WireDispatchCtx, build_call_signal_frame, dispatch_mux_payload};

        let _iso = Isolate::new();
        let (ours, friend) = (new_identity(), new_identity());
        let session = |id: &crate::DecryptedIdentity| {
            Arc::new(SessionState::new(id.clone(), &[], Some(NS.into())).unwrap())
        };
        let (our_session, their_session) = (session(&ours), session(&friend));
        let (our_wire, their_wire) = (ours.identity_wire(), friend.identity_wire());
        our_session.store_peer_transport_pk(&their_wire, Some(their_session.transport_pk()));
        their_session.store_peer_transport_pk(&our_wire, Some(our_session.transport_pk()));
        let ctx = WireDispatchCtx {
            session: our_session,
            events_tx: None,
            peer: their_wire.clone(),
            writers: PeerSessionRegistry::new(our_wire.clone()).writers.clone(),
        };
        host::add_contact(NS, &their_wire, None).unwrap();
        for (blocked, own, call_id) in
            [(false, false, "before-block"), (true, false, "after-block"), (false, true, "own-account-blocked")]
        {
            host::set_blocked(NS, &their_wire, blocked).unwrap();
            if own {
                crate::account_block::block_own_in_test(NS, &ours);
            }
            let frame = build_call_signal_frame(
                &their_session,
                &PendingCallSignal {
                    signal_id: call_id.into(),
                    peer: our_wire.clone(),
                    call_id: call_id.into(),
                    signal_kind: CallSigKind::Invite,
                    recipient_public_key_hex: our_wire.clone(),
                    payload: serde_json::json!({}),
                    created_at_ms: chrono_now_ms(),
                },
            )
            .unwrap();
            dispatch_mux_payload(CHANNEL_MSG, &frame, &ctx).await;
            let rings = peer_call_phase(&their_wire) == CallPhase::IncomingRinging;
            assert_eq!(rings, !blocked && !own, "{call_id}");
            clear_peer(&their_wire);
        }
        crate::p2p::set_app_ui_visible(false);
    }
}
