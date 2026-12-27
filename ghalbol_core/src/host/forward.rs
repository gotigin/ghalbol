//! Pass a message on to other contacts, as a new message of our own, or what another app shared.
//!
//! The people who get it are not told that it was forwarded, nor who wrote it.

use super::{require_contact_pk, require_delivery_message_id, send_attachment, send_text, send_voice_note};
use crate::dm_transcript_store::StoredChatLine;
use crate::storage::StorageConfig;

/// What another app handed over through Android's Share menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shared {
    pub text: String,
    /// `content://` addresses, for `keep_picked_file`.
    pub files: Vec<String>,
}

impl Shared {
    /// None when nothing in it can be sent. Any app can hand over any address, so one that would
    /// make this app read its own files is left out.
    #[cfg(any(test, target_os = "android"))]
    pub(crate) fn new(text: &str, mut files: Vec<String>, own_package: &str) -> Option<Self> {
        files.retain(|f| is_of_another_app(f, own_package));
        let text = text.trim().to_string();
        (!text.is_empty() || !files.is_empty()).then_some(Self { text, files })
    }
}

#[cfg(any(test, target_os = "android"))]
fn is_of_another_app(address: &str, own_package: &str) -> bool {
    let Some(rest) = address.strip_prefix("content://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Android decodes `%` and takes away the user in front of `@` before it looks for the app.
    let app = authority.rsplit('@').next().unwrap_or_default();
    !app.is_empty() && !authority.contains('%') && !app.starts_with(own_package)
}

/// What another app shared, once. Ask when the app is unlocked.
pub fn take_shared() -> Option<Shared> {
    crate::message_notify::take_shared()
}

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

/// Send a text to each of `to`.
pub fn send_text_to(to: &[String], text: &str) -> Result<(), String> {
    to.iter().fold(Ok(()), |done, peer| done.and(send_text(peer, text)))
}

/// Send a file to each of `to`; the first one gets the file itself, the others a copy of it if it
/// lies in our own store.
pub fn send_attachment_to(to: &[String], path: &str, caption: &str) -> Result<(), String> {
    let (first, others) = to.split_first().ok_or("nobody was chosen")?;
    let mut done = Ok(());
    if !others.is_empty() {
        let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
        let cfg = crate::app_paths::storage_config_for_namespace(&ns);
        let (name, _) = super::file_to_send(path).ok_or("could not open attachment file")?;
        let content = Content::File { path: path.into(), name, caption: caption.into() };
        for peer in others {
            done = done.and(send_content(&ns, &cfg, peer, &content));
        }
    }
    done.and(send_attachment(first, path, caption))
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
    fn another_app_cannot_make_us_send_our_own_files() {
        let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let shared = |text: &str, list: &[&str]| Shared::new(text, files(list), "com.ghalbol");
        let photo = "content://media/external/images/media/12";
        assert_eq!(shared("", &[photo]).unwrap().files, [photo]);
        assert_eq!(shared(" Look at this ", &[]).unwrap().text, "Look at this");
        for own in [
            "file:///data/data/com.ghalbol/files/keystore",
            "/data/data/com.ghalbol/files/keystore",
            "content://com.ghalbol.openfile/1/a.jpg",
            "content://0@com.ghalbol.openfile/1/a.jpg",
            "content://com%2Eghalbol.openfile/1/a.jpg",
            "content:///a.jpg",
        ] {
            assert_eq!(shared("", &[own]), None, "{own}");
            assert_eq!(shared("", &[own, photo]).unwrap().files, [photo]);
        }
        assert_eq!(shared("  ", &[]), None);
    }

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
