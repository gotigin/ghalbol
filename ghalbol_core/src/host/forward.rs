//! Pass a message on to other contacts, as a new message of our own.
//!
//! The people who get it are not told that it was forwarded, nor who wrote it.

use super::{require_contact_pk, require_delivery_message_id, send_attachment, send_text, send_voice_note};
use crate::dm_transcript_store::StoredChatLine;
use crate::storage::StorageConfig;

/// What can be passed on of a message, as it reads now.
enum Content {
    Text(String),
    Voice { opus: Vec<u8>, duration_ms: u32 },
    File { path: String, name: String, caption: String },
}

fn content_of(cfg: &StorageConfig, line: StoredChatLine) -> Result<Content, String> {
    let file = |path: Option<String>| {
        path.filter(|p| crate::local_media::len(cfg, p).is_some()).ok_or("the file is not on this device")
    };
    match line.msg_kind.trim() {
        "" | "text" if !line.text.trim().is_empty() => Ok(Content::Text(line.text)),
        "voice" => Ok(Content::Voice {
            opus: crate::local_media::read(cfg, &file(line.audio_path.or(line.local_path))?)?,
            duration_ms: line.duration_ms.unwrap_or(1).max(1),
        }),
        "attachment_offer" => Ok(Content::File {
            path: file(line.local_path)?,
            name: line.file_name.unwrap_or_default(),
            caption: line.caption.unwrap_or_default(),
        }),
        kind => Err(format!("cannot forward msg_kind={kind}")),
    }
}

/// Send the message `message_id` of the chat with `from` to each of `to`. One that fails does not
/// hold up the others; the first error is given back. Slow for a large file.
pub fn forward_message(from: &str, message_id: &str, to: &[String]) -> Result<(), String> {
    let from = require_contact_pk(from)?;
    let id = require_delivery_message_id(message_id)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    let lines = crate::dm_transcript_store::load_merged(&ns, &[from], None).map_err(|e| e.to_string())?;
    let line = crate::chat_about::shown(lines)
        .lines
        .into_iter()
        .map(|l| l.line)
        .find(|l| l.message_id.as_deref() == Some(id.as_str()))
        .ok_or("message not found")?;
    let cfg = crate::app_paths::storage_config_for_namespace(&ns);
    let content = content_of(&cfg, line)?;
    let mut done = Ok(());
    for peer in to {
        done = done.and(send_content(&ns, &cfg, peer, &content));
    }
    done
}

fn send_content(ns: &str, cfg: &StorageConfig, peer: &str, content: &Content) -> Result<(), String> {
    match content {
        Content::Text(text) => send_text(peer, text),
        Content::Voice { opus, duration_ms } => send_voice_note(peer, *duration_ms, opus.clone()),
        // Every message has a file of its own, because deleting a message deletes its file.
        Content::File { path, name, caption } if crate::local_media::is_own(cfg, path) => {
            let mut source = crate::local_media::own_source(cfg, path)?.reader();
            let copy = crate::attach_v1::keep_to_send(ns, name, &mut source)?;
            send_attachment(peer, &copy.to_string_lossy(), caption)
        }
        Content::File { path, caption, .. } => send_attachment(peer, path, caption),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_here_can_be_passed_on() {
        let _serial = crate::app_paths::test_storage_isolation_lock().lock().unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.forward";
        let cfg = crate::app_paths::storage_config_for_namespace(ns);
        let here = crate::attach_v1::keep_to_send(ns, "tea.jpg", &mut b"picture".as_slice()).unwrap();
        let line = |kind: &str, path: Option<&str>| -> StoredChatLine {
            StoredChatLine::from_json(&serde_json::json!({
                "local_id": "l", "text": "tea.jpg", "outgoing": false, "message_id": "m",
                "delivery": "", "msg_kind": kind, "local_path": path, "file_name": path.map(|_| "tea.jpg"),
                "caption": "Tea at five",
            }))
            .unwrap()
        };
        assert!(matches!(content_of(&cfg, line("text", None)), Ok(Content::Text(t)) if t == "tea.jpg"));
        assert!(matches!(
            content_of(&cfg, line("attachment_offer", here.to_str())),
            Ok(Content::File { name, caption, .. }) if name == "tea.jpg" && caption == "Tea at five"
        ));
        assert!(matches!(
            content_of(&cfg, line("voice", here.to_str())),
            Ok(Content::Voice { opus, .. }) if opus == b"picture"
        ));
        for (kind, path) in
            [("attachment_offer", None), ("voice", None), ("deleted", None), ("call_event", here.to_str())]
        {
            assert!(content_of(&cfg, line(kind, path)).is_err(), "{kind}");
        }
        crate::app_paths::clear_test_data_directory();
    }
}
