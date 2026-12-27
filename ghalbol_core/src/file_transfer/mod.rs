//! Large files, straight from one device to the other.
//!
//! The file's name, size and hash travel in a sealed message. The bytes stay on the sender's device
//! until the other one asks for them, piece by piece ([`crate::piece_file::PIECE_BYTES`]). What has
//! arrived is kept, encrypted, so a transfer continues where it stopped.
//!
//! - [`list`]: the transfers that are not finished, kept over a restart.
//! - [`hub`]: reaches the other device, looks for a direct path and runs the transfers.
//! - [`small`]: a file that is in the mailbox too, sent ahead over a way that is already there.
//! - [`exchange`]: one file over whatever way there is; [`wire`]: what the devices say meanwhile.
//! - [`live`]: "Live" in a chat, over the same direct ways.
//! - [`pace`]: keeps the pieces under way few enough that a call on the same line is not delayed.

mod exchange;
pub(crate) mod hub;
pub(crate) mod list;
pub(crate) mod live;
mod pace;
mod path;
mod small;
mod wire;

use std::sync::{Arc, Mutex, Weak};

use sha2::{Digest, Sha256};

use self::hub::Hub;
use self::list::{Entry, State};
pub(crate) use self::small::Ahead;
use self::wire::Say;
use crate::attach_v1::AttachmentInner;
use crate::p2p::native_log;

/// The largest file that goes through our server, which passes it on without keeping it. Anything
/// larger needs a direct path or the same network.
pub(crate) const SERVER_MAX_BYTES: u64 = 50 * 1024 * 1024;

/// None while the server between us and `peer` saves traffic.
fn server_max_bytes(peer: &str) -> u64 {
    if crate::call_servers::is_limited(peer) { 0 } else { SERVER_MAX_BYTES }
}

/// Whether a message on the attachment channel belongs here. Older ones are JSON.
pub(crate) fn is_message(message: &[u8]) -> bool {
    message.first() == Some(&wire::MARK)
}

static RUNNING: Mutex<Weak<Hub>> = Mutex::new(Weak::new());

pub(crate) fn started(hub: &Arc<Hub>) {
    *RUNNING.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(hub);
}

fn running() -> Option<Arc<Hub>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).upgrade()
}

/// Something with `peer` was added or may go on.
pub(crate) fn wake(peer: &str) {
    if let Some(hub) = running() {
        hub.wake(peer);
    }
}

/// Send a small file on a direct way if the devices are connected. `None`: they are not.
pub(crate) fn send_at_once(peer: &str, message_id: &str, file: &AttachmentInner, written_at_ms: i64) -> Option<Ahead> {
    small::send(running()?, peer.to_string(), message_id.to_string(), file.clone(), written_at_ms)
}

/// `peer` was blocked, or is not any more.
pub(crate) fn blocked(peer: &str, blocked: bool) {
    match running() {
        Some(hub) if blocked => hub.cut_off(peer),
        Some(hub) => hub.wake(peer),
        None => {}
    }
}

/// If the file at `path` is a large one: remember it and return its offer. Reads the whole file, so
/// not for the UI thread.
pub(crate) fn prepare(
    app_namespace: &str,
    peer: &str,
    message_id: &str,
    path: &str,
    file_name: &str,
    mime_type: &str,
) -> Result<Option<AttachmentInner>, String> {
    let active = crate::local_media::active_config();
    let source = crate::local_media::source(&active, path).map_err(|e| format!("read attachment: {e}"))?;
    let size = source.len();
    if !crate::attach_v1::is_large(size) {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    for index in 0..crate::piece_file::piece_count(size) {
        hash.update(source.read_piece(index).map_err(|e| format!("read attachment: {e}"))?);
    }
    let sha256 = hex::encode(hash.finalize());
    let small = crate::photo::is_photo_name(file_name).then(|| crate::photo::small_copy(path)).and_then(|small| {
        small.inspect_err(|e| native_log::info("files", format!("no small copy: {e}"))).ok()
    });
    let offer = AttachmentInner::offer(file_name.trim(), mime_type.trim(), size, &sha256).with_small_copy(small.as_deref());
    offer.validate()?;
    if let Some(small) = small {
        keep_small_copy(app_namespace, message_id, &small);
    }
    let entry = Entry {
        id: message_id.to_string(),
        peer: peer.to_string(),
        incoming: false,
        path: path.to_string(),
        size,
        sha256,
        state: State::Waiting,
    };
    list::add(&crate::app_paths::storage_config_for_namespace(app_namespace), entry)?;
    Ok(Some(offer))
}

/// The offer of an outgoing file again, for when its message has to be sent once more.
pub(crate) fn offer_of(app_namespace: &str, message_id: &str, file_name: &str, mime_type: &str) -> Option<AttachmentInner> {
    let entry = list::get(&crate::app_paths::storage_config_for_namespace(app_namespace), message_id)?;
    if entry.incoming {
        return None;
    }
    let small = small_copy(app_namespace, message_id)
        .and_then(|path| crate::local_media::read_own_file(&crate::app_paths::storage_config_for_namespace(app_namespace), &path).ok());
    Some(AttachmentInner::offer(file_name, mime_type, entry.size, &entry.sha256).with_small_copy(small.as_deref()))
}

/// Not worth failing for: the photo itself follows.
fn keep_small_copy(app_namespace: &str, message_id: &str, jpeg: &[u8]) {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let kept = crate::attach_v1::small_copy_path(app_namespace, message_id)
        .and_then(|path| crate::local_media::write(&cfg, &path, jpeg));
    if let Err(e) = kept {
        native_log::warn("files", format!("small copy not kept: {e}"));
    }
}

/// Path of the small copy of a photo that has not arrived yet.
pub(crate) fn small_copy(app_namespace: &str, message_id: &str) -> Option<String> {
    let path = crate::attach_v1::small_copy_path(app_namespace, message_id).ok()?;
    let path = path.to_str()?;
    crate::local_media::len(&crate::app_paths::storage_config_for_namespace(app_namespace), path)?;
    Some(path.to_string())
}

fn remove_small_copy(app_namespace: &str, message_id: &str) {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let removed = crate::attach_v1::small_copy_path(app_namespace, message_id)
        .and_then(|path| crate::local_media::remove(&cfg, &path.to_string_lossy()));
    if let Err(e) = removed {
        native_log::warn("files", format!("small copy not removed: {e}"));
    }
}

/// Someone offers us a large file. From a contact it starts by itself; from anyone else it waits
/// until the person asks for it.
pub(crate) fn offered(
    app_namespace: &str,
    message_id: &str,
    sender: &str,
    offer: &AttachmentInner,
) -> Result<(), String> {
    let path = crate::attach_v1::download_path(app_namespace, message_id, &offer.file_name)?;
    if let Some(small) = offer.small_copy() {
        keep_small_copy(app_namespace, message_id, &small);
    }
    let known = matches!(
        crate::contacts_v1::find_by_public_key(app_namespace, sender),
        Ok(Some(c)) if c.is_known && !c.is_blocked
    );
    let entry = Entry {
        id: message_id.to_string(),
        peer: sender.to_string(),
        incoming: true,
        path: path.to_string_lossy().into_owned(),
        size: offer.size_plaintext,
        sha256: offer.sha256_plaintext.clone(),
        state: if known { State::Waiting } else { State::Paused },
    };
    list::add(&crate::app_paths::storage_config_for_namespace(app_namespace), entry)
}

/// What the person does with a transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Also after a pause of the other side or a failure.
    Resume,
    Pause,
    Cancel,
}

pub(crate) fn act(app_namespace: &str, message_id: &str, action: Action) -> Result<(), String> {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let entry = list::get(&cfg, message_id).ok_or("This file can no longer be downloaded.")?;
    let (state, say) = match action {
        Action::Resume => (State::Waiting, None),
        Action::Pause => (State::Paused, Some(Say::Pause)),
        Action::Cancel => (State::Cancelled, Some(Say::Gone)),
    };
    list::set_state(&cfg, message_id, state)?;
    match (running(), say) {
        (Some(hub), Some(say)) => hub.stop(&entry, say),
        (Some(hub), None) => hub.go_on(&entry),
        (None, _) => {}
    }
    if action == Action::Cancel && entry.incoming {
        crate::local_media::discard_download(&cfg, &entry.path);
    }
    crate::dm_transcript_store::bump_transcript_revision(app_namespace, &entry.peer);
    Ok(())
}

/// The message with this file was deleted, here or by its sender: nothing of the transfer stays.
pub(crate) fn forget(app_namespace: &str, message_id: &str) {
    if act(app_namespace, message_id, Action::Cancel).is_ok() {
        let _ = list::remove(&crate::app_paths::storage_config_for_namespace(app_namespace), message_id);
    }
    remove_small_copy(app_namespace, message_id);
}

/// How an unfinished file stands, for the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Bytes that have arrived.
    Moving(u64),
    /// Until both devices are online.
    Waiting(u64),
    /// Both are online, but only our server connects them, and the file is too large for it.
    NoDirectWay(u64),
    Paused(u64),
    PausedThere(u64),
    Cancelled,
    /// The other side has given it up.
    Gone,
    Failed,
}

/// Every unfinished file by the id of its message.
pub(crate) fn standings(app_namespace: &str) -> std::collections::HashMap<String, Standing> {
    let hub = running();
    let entries = list::all(&crate::app_paths::storage_config_for_namespace(app_namespace)).unwrap_or_default();
    let standing = |e: &Entry| {
        let now = hub.as_ref().map(|h| h.progress(&e.id)).unwrap_or_default();
        match e.state {
            State::Waiting if hub.as_ref().is_some_and(|h| h.needs_direct_way(e)) => Standing::NoDirectWay(now.bytes),
            State::Waiting if now.moving => Standing::Moving(now.bytes),
            State::Waiting => Standing::Waiting(now.bytes),
            State::Paused => Standing::Paused(now.bytes),
            State::PausedThere => Standing::PausedThere(now.bytes),
            State::Cancelled => Standing::Cancelled,
            State::Gone => Standing::Gone,
            State::Failed => Standing::Failed,
        }
    };
    entries.iter().map(|e| (e.id.clone(), standing(e))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NS: &str = "dev.files.offers";
    const PEER: &str = "03b5b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    #[test]
    fn a_file_from_a_stranger_waits_and_every_action_is_kept() {
        let _lock = crate::app_paths::test_storage_isolation_lock().lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
        let offer = AttachmentInner::offer("a.zip", "application/zip", 1 << 40, &"0".repeat(64));
        offered(NS, "m1", PEER, &offer).unwrap();
        crate::host::add_contact(NS, PEER, None).unwrap();
        offered(NS, "m2", PEER, &offer).unwrap();
        let standing = |id: &str| standings(NS).get(id).copied();
        assert_eq!(standing("m1"), Some(Standing::Paused(0)));
        assert_eq!(standing("m2"), Some(Standing::Waiting(0)));

        act(NS, "m1", Action::Resume).unwrap();
        act(NS, "m2", Action::Pause).unwrap();
        // The same message once more changes nothing.
        offered(NS, "m2", PEER, &offer).unwrap();
        assert_eq!(standing("m1"), Some(Standing::Waiting(0)));
        assert_eq!(standing("m2"), Some(Standing::Paused(0)));
        act(NS, "m1", Action::Cancel).unwrap();
        assert_eq!(standing("m1"), Some(Standing::Cancelled));
        forget(NS, "m2");
        assert_eq!(standing("m2"), None);
        assert!(act(NS, "m2", Action::Resume).is_err());

        let file = dir.path().join("big.bin");
        std::fs::write(&file, vec![7u8; 3 * 1024 * 1024]).unwrap();
        let path = file.to_str().unwrap();
        let sent = prepare(NS, PEER, "m3", path, "big.bin", "x/y").unwrap().unwrap();
        assert_eq!(sent.sha256_plaintext, crate::message_proof::sha256_hex(&[7u8; 3 * 1024 * 1024]));
        assert_eq!(offer_of(NS, "m3", "big.bin", "x/y").unwrap().sha256_plaintext, sent.sha256_plaintext);
        assert!(offer_of(NS, "m1", "a.zip", "x/y").is_none(), "not ours");

        let noise: Vec<u8> = (0..1200u32 * 900 * 3).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let photo = dir.path().join("sea.png");
        image::save_buffer(&photo, &noise, 1200, 900, image::ColorType::Rgb8).unwrap();
        let photo = photo.to_str().unwrap();
        let sent = prepare(NS, PEER, "m5", photo, "sea.png", "image/png").unwrap().unwrap();
        assert!(sent.to_json_bytes().unwrap().len() < 700 * 1024);
        assert_eq!(offer_of(NS, "m5", "sea.png", "image/png").unwrap().small_b64, sent.small_b64);
        let sent = AttachmentInner::from_json_bytes(&sent.to_json_bytes().unwrap()).unwrap();
        offered(NS, "m6", PEER, &sent).unwrap();
        let small = small_copy(NS, "m6").unwrap();
        assert!(crate::attach_v1::is_small_copy(&small) && !crate::attach_v1::is_small_copy(photo));
        let kept = crate::local_media::read_own_file(&crate::app_paths::storage_config_for_namespace(NS), &small).unwrap();
        assert_eq!(kept, sent.small_copy().unwrap());
        for id in ["m5", "m6"] {
            forget(NS, id);
            assert!(small_copy(NS, id).is_none());
        }

        std::fs::write(&file, b"small").unwrap();
        assert!(prepare(NS, PEER, "m4", path, "big.bin", "x/y").unwrap().is_none());
        crate::app_paths::clear_test_data_directory();
    }
}
