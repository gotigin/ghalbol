//! The direct path for files, found the same way as the one for calls ([`crate::call_direct`]).
//! The two devices exchange their addresses over the connect session, which is encrypted and has
//! checked who is on the other end.

use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn::{RecvStream, SendStream};
use tokio::sync::mpsc;

use super::hub::{Hub, Peer};
use super::wire::{Key, Say};
use crate::call_direct::{Offer, Opened, Prepared, Purpose, Way};
use crate::p2p::native_log;

const OFFER_AGAIN: Duration = Duration::from_secs(3);
/// The other side does not look for a path with us within this time: its app is older, or it does
/// not want to show its address.
const NO_ANSWER: Duration = Duration::from_secs(20);
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(120);
const LOOK: Duration = Duration::from_millis(100);
const MAX_MESSAGE: usize = 64 * 1024;
/// Probes are sealed with the certificates' fingerprints too, which only the two devices know.
const PROBE_LABEL: &[u8; 32] = b"ghalbol file transfer probes  v1";

/// Keep a direct path to `peer` for as long as this runs, once there is a reason for one and while
/// the peer may see our address.
pub(super) async fn keep(hub: Arc<Hub>, peer: Arc<Peer>) {
    let mut attempt = 0;
    let mut retry = RETRY_FIRST;
    loop {
        while !hub.wants_path(&peer) || !hub.may_show_address(&peer) || !hub.has_session(&peer) {
            tokio::time::sleep(LOOK).await;
        }
        attempt = peer.offered_attempt().max(attempt + 1);
        let started = Instant::now();
        let ended = tokio::select! {
            ended = one_attempt(&hub, &peer, attempt) => ended,
            () = until_hidden(&hub, &peer) => Err("peer may not see our address now".into()),
        };
        peer.set_direct(None);
        if let Err(e) = ended {
            native_log::info("files", format!("direct path attempt {attempt}: {e}"));
        }
        if started.elapsed() > RETRY_MAX {
            retry = RETRY_FIRST;
        }
        let until = Instant::now() + retry;
        retry = (retry * 2).min(RETRY_MAX);
        while Instant::now() < until && peer.offered_attempt() <= attempt {
            tokio::time::sleep(LOOK).await;
        }
    }
}

async fn until_hidden(hub: &Hub, peer: &Peer) {
    while hub.may_show_address(peer) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn one_attempt(hub: &Arc<Hub>, peer: &Arc<Peer>, attempt: u32) -> Result<(), String> {
    let own = Prepared::new(attempt, Way::Direct).await?;
    let offer = serde_json::to_vec(&own.offer).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let theirs: Offer = 'offered: loop {
        hub.send_on_session(peer, Say::Path(offer.clone()).pack(Key::NONE))?;
        let again = Instant::now() + OFFER_AGAIN;
        while Instant::now() < again {
            match peer.offered() {
                Some(o) if o.attempt == attempt => break 'offered o,
                Some(o) if o.attempt > attempt => return Err("peer is on a newer attempt".into()),
                _ => tokio::time::sleep(LOOK).await,
            }
        }
        if started.elapsed() > NO_ANSWER {
            return Err("no answer".into());
        }
    };
    let connects = hub.leads(peer);
    let Opened { endpoint, conn, addr, .. } =
        own.connect(&theirs, PROBE_LABEL, connects, Purpose::Files, None, "").await?;
    native_log::info(
        "files",
        format!("direct path connects={connects} ipv6={} rtt_ms={}", addr.is_ipv6(), conn.rtt().as_millis()),
    );
    let stream = async {
        if connects {
            let (mut out, incoming) = conn.open_bi().await.map_err(|e| e.to_string())?;
            // The other side learns of the stream with its first bytes.
            write_message(&mut out, &[]).await?;
            Ok::<_, String>((out, incoming))
        } else {
            conn.accept_bi().await.map_err(|e| e.to_string())
        }
    };
    let (out, incoming) = tokio::time::timeout(NO_ANSWER, stream).await.map_err(|_| "no stream")??;
    let (to_write, messages) = mpsc::channel(4);
    peer.set_direct(Some(to_write));
    let ended = tokio::select! {
        ended = write_all(out, messages) => ended,
        ended = read_all(hub, peer, incoming) => ended,
        ended = newer_attempt(peer, attempt) => ended,
    };
    peer.set_direct(None);
    conn.close(0u32.into(), b"");
    let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
    ended
}

async fn newer_attempt(peer: &Peer, attempt: u32) -> Result<(), String> {
    while peer.offered_attempt() <= attempt {
        tokio::time::sleep(LOOK).await;
    }
    Err("peer lost the path".into())
}

async fn write_message(out: &mut SendStream, message: &[u8]) -> Result<(), String> {
    let len = u32::try_from(message.len()).map_err(|e| e.to_string())?;
    out.write_all(&len.to_be_bytes()).await.map_err(|e| e.to_string())?;
    out.write_all(message).await.map_err(|e| e.to_string())
}

async fn write_all(mut out: SendStream, mut messages: mpsc::Receiver<Vec<u8>>) -> Result<(), String> {
    while let Some(message) = messages.recv().await {
        write_message(&mut out, &message).await?;
    }
    Ok(())
}

async fn read_all(hub: &Arc<Hub>, peer: &Arc<Peer>, mut incoming: RecvStream) -> Result<(), String> {
    loop {
        let mut len = [0u8; 4];
        incoming.read_exact(&mut len).await.map_err(|e| format!("path lost: {e}"))?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_MESSAGE {
            return Err("message too long".into());
        }
        let mut message = vec![0u8; len];
        incoming.read_exact(&mut message).await.map_err(|e| format!("path lost: {e}"))?;
        // Waiting here slows the sender down, which is right when the storage is slower than the way.
        if let Some((lane, say)) = hub.sort(peer, &message) {
            let _ = lane.send(say).await;
        }
    }
}
