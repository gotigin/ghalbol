//! A small file, straight to the other device ahead of the mailbox.
//!
//! Only over a direct path or the same network, and only between contacts whose devices are
//! connected already, for example during a call or after a large file. Nothing here is kept or
//! repeated: unless the other device confirms the file in time ([`Ahead`]), the mailbox brings it,
//! and the receiver shows the message only once. An older app does not answer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::exchange::{self, Stopped, Way};
use super::hub::{Hub, Peer, Route};
use super::wire::{Key, Say};
use crate::attach_v1::{AttachmentInner, is_large, now_ms};
use crate::delivery_msg_v1::{DeliveryOpenedMessage, build_attachment_envelope, open_message_from_envelope};
use crate::local_media::Source;
use crate::p2p::native_log;
use crate::piece_file::{piece_count, piece_len};

/// Connected devices find a direct path within this time, or not at all.
const FIND_WAY: Duration = Duration::from_secs(10);
/// After this long the mailbox is no slower.
const LIMIT: Duration = Duration::from_secs(90);
const SILENT: Duration = Duration::from_secs(10);
/// What a message on a connect session can carry.
const MAX_HEAD: usize = 60 * 1024;

/// The mailbox waits this long for the other device to ask for the file.
const ASKED: Duration = Duration::from_secs(5);
/// And then this long for it to have the file.
const THERE: Duration = Duration::from_secs(30);

enum Step {
    Asked,
    There,
}

/// How a file that was sent ahead of the mailbox gets on.
pub(crate) struct Ahead(mpsc::Receiver<Step>);

impl Ahead {
    /// Whether the other device has saved the file, so that the mailbox need not carry it. Blocks
    /// while that may still happen, and ends at once when the way breaks.
    pub(crate) fn is_there(&self) -> bool {
        match self.0.recv_timeout(ASKED) {
            Ok(Step::Asked) => matches!(self.0.recv_timeout(THERE), Ok(Step::There)),
            Ok(Step::There) => true,
            Err(_) => false,
        }
    }
}

pub(super) fn send(
    hub: Arc<Hub>,
    to: String,
    message_id: String,
    file: AttachmentInner,
    written_at_ms: i64,
) -> Option<Ahead> {
    let peer = hub.peer(&to).filter(|peer| hub.route(peer).is_some())?;
    let (step, ahead) = mpsc::channel();
    let runtime = hub.worker.runtime.clone();
    runtime.spawn(async move {
        if !until_direct(&hub, &peer).await {
            return;
        }
        let identity = hub.worker.identity.clone();
        let id = message_id.clone();
        let packed = tokio::task::spawn_blocking(move || {
            let offer = file.without_content();
            let head = build_attachment_envelope(&identity, &id, &to, &offer, written_at_ms, now_ms())?;
            let head = serde_json::to_vec(&head).map_err(|e| e.to_string())?;
            Ok::<_, String>((head, file.file_bytes()?))
        });
        let (head, content) = match packed.await.map_err(|e| e.to_string()).and_then(|p| p) {
            Ok(packed) if packed.0.len() <= MAX_HEAD => packed,
            Ok(_) => return,
            Err(e) => return native_log::warn("files", format!("small file not packed: {e}")),
        };
        let (key, size) = (Key::of(&message_id), content.len() as u64);
        let (hub, to) = (&hub, Arc::clone(&peer));
        let sender = Arc::clone(hub);
        hub.start_small(&peer, key, size, |mut way| async move {
            let limits = || sender.limits(&to, size).filter(|_| is_direct(&sender, &to));
            let asked = AtomicBool::new(false);
            let progress = |_| {
                to.moved();
                if !asked.swap(true, Ordering::Relaxed) {
                    let _ = step.send(Step::Asked);
                }
            };
            let work = async {
                way.out.send(Say::Small { size, head }.pack(key)).await.map_err(|_| Stopped::Lost)?;
                let source = Arc::new(Source::Whole(content.into()));
                exchange::send(&mut way, key, source, limits, progress).await
            };
            let sent = in_time(&sender, &to, work).await;
            native_log::info("files", format!("small file id={message_id} sent directly: {sent:?}"));
            if sent.is_ok() {
                let _ = step.send(Step::There);
                let wire = to.wire.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::delivery_runtime::has_arrived(&wire, &message_id);
                })
                .await;
            }
        });
    });
    Some(Ahead(ahead))
}

/// The other side has a small file for us.
pub(super) fn offered(hub: &Arc<Hub>, peer: &Arc<Peer>, key: Key, size: u64, head: Vec<u8>) {
    let known = matches!(
        crate::contacts_v1::find_by_public_key(&hub.app_namespace, &peer.wire),
        Ok(Some(c)) if c.is_known
    );
    if !known || size == 0 || is_large(size) {
        return;
    }
    let (receiver, from) = (Arc::clone(hub), Arc::clone(peer));
    hub.start_small(peer, key, size, |mut way| async move {
        let work = receive(&receiver, &from, key, size, head, &mut way);
        let got = in_time(&receiver, &from, work).await;
        native_log::info("files", format!("small file of {size} bytes received directly: {got:?}"));
        let answer = if got.is_ok() { Say::Done } else { Say::Gone };
        let _ = way.out.send(answer.pack(key)).await;
    });
}

fn is_direct(hub: &Hub, peer: &Peer) -> bool {
    matches!(hub.route(peer), Some(Route::Direct | Route::SameNetwork))
}

/// Whether there is a direct way. Devices that are connected through our server look for one first.
async fn until_direct(hub: &Arc<Hub>, peer: &Arc<Peer>) -> bool {
    if is_direct(hub, peer) {
        return true;
    }
    if !hub.has_session(peer) || !hub.may_show_address(peer) {
        return false;
    }
    hub.wake(&peer.wire);
    let since = Instant::now();
    while since.elapsed() < FIND_WAY {
        if is_direct(hub, peer) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

async fn in_time(hub: &Hub, peer: &Peer, work: impl Future<Output = Result<(), Stopped>>) -> Result<(), Stopped> {
    tokio::select! {
        done = tokio::time::timeout(LIMIT, work) => done.unwrap_or(Err(Stopped::Lost)),
        () = hub.until_no_way(peer) => Err(Stopped::Lost),
    }
}

async fn receive(hub: &Hub, peer: &Peer, key: Key, size: u64, head: Vec<u8>, way: &mut Way) -> Result<(), Stopped> {
    let (identity, from, ns) = (hub.worker.identity.clone(), peer.wire.clone(), hub.app_namespace.clone());
    let opened = tokio::task::spawn_blocking(move || {
        let head: serde_json::Value = serde_json::from_slice(&head).ok()?;
        let created_at_ms = head.get("created_at_ms").and_then(|v| v.as_i64());
        let DeliveryOpenedMessage::Attachment { message_id, sender_wire, inner, proof } =
            open_message_from_envelope(&identity, &head).ok()?
        else {
            return None;
        };
        let fits = Key::of(&message_id) == key
            && crate::public_key_util::same_contact_pk(&sender_wire, &from)
            && inner.direct
            && inner.size_plaintext == size;
        let here = fits && crate::delivery_runtime::has_inbound(&ns, &sender_wire, &message_id);
        fits.then_some((message_id, sender_wire, inner, proof, created_at_ms, here))
    });
    let Some((message_id, sender_wire, inner, proof, created_at_ms, here)) =
        opened.await.map_err(|e| Stopped::Storage(e.to_string()))?
    else {
        return Err(Stopped::WrongFile);
    };
    if here {
        return Ok(());
    }
    let content = pieces(way, key, size, peer).await?;
    if !hex::encode(Sha256::digest(&content)).eq_ignore_ascii_case(inner.sha256_plaintext.trim()) {
        return Err(Stopped::WrongFile);
    }
    let ns = hub.app_namespace.clone();
    // They may have been blocked meanwhile.
    if hub.is_shut_out(peer) {
        return Err(Stopped::Gone);
    }
    tokio::task::spawn_blocking(move || {
        crate::delivery_runtime::keep_attachment(
            &message_id,
            &sender_wire,
            &inner,
            Some(&content),
            proof.as_ref(),
            created_at_ms,
        )?;
        // The sender leaves the file out of the mailbox after our word.
        let kept = crate::delivery_runtime::has_inbound(&ns, &sender_wire, &message_id);
        kept.then_some(()).ok_or_else(|| "message not in the chat".to_string())
    })
    .await
    .map_err(|e| Stopped::Storage(e.to_string()))?
    .map_err(Stopped::Storage)
}

async fn pieces(way: &mut Way, key: Key, size: u64, peer: &Peer) -> Result<Vec<u8>, Stopped> {
    let say = async |say: Say| way.out.send(say.pack(key)).await.map_err(|_| Stopped::Lost);
    say(Say::Want { from: 0 }).await?;
    let mut content = Vec::with_capacity(size as usize);
    let mut next = 0;
    while next < piece_count(size) {
        match tokio::time::timeout(SILENT, way.incoming.recv()).await {
            Ok(Some(Say::Piece { index, bytes })) if index == next && bytes.len() == piece_len(size, index) => {
                content.extend(bytes);
                next += 1;
                peer.moved();
                say(Say::Got { before: next }).await?;
            }
            // Pieces are missing when the way has changed.
            Ok(Some(Say::Piece { .. }) | None) | Err(_) => return Err(Stopped::Lost),
            Ok(Some(Say::Gone | Say::Pause)) => return Err(Stopped::Gone),
            Ok(Some(_)) => {}
        }
    }
    Ok(content)
}
