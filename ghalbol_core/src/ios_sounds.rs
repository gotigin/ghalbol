//! The chosen sounds where iOS looks for them.
//!
//! iOS plays them itself, also while GhalBol does not run. With a notice it plays a file in the app's
//! `Library/Sounds`. That file always has the same name, so the message server, which has to name
//! one, does not learn what the person chose. Without the file iOS plays the phone's own sound. The ring
//! of Apple's call page can only be a file inside the app.

use std::fs;
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2_foundation::NSString;
use objc2_user_notifications::UNNotificationSound;

use crate::desktop_sounds::{MessageSound, message_sound, message_wav, ringtone_id};
use crate::sounds::{DEVICE, NONE};

/// The same in `ghalbol_delivery/src/apple.rs`.
const MESSAGE: &str = "message.wav";

fn message_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Sounds").join(MESSAGE))
}

fn put_message_sound() -> Result<(), String> {
    let file = message_file().ok_or("no home folder")?;
    match message_wav() {
        Some(sound) if fs::read(&file).is_ok_and(|old| old == sound) => Ok(()),
        Some(sound) => {
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder).map_err(|e| e.to_string())?;
            }
            crate::local_store::write_atomic(&file, &sound).map_err(|e| e.to_string())
        }
        None if file.exists() => fs::remove_file(&file).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Another sound was chosen.
pub(crate) fn chosen(call: bool) {
    if call {
        return crate::ios_calls::ringtone_changed();
    }
    match put_message_sound() {
        Ok(()) => crate::flow_log::info("sounds", "the sound for notices is in its place"),
        Err(e) => crate::flow_log::warn("sounds", format!("the sound for notices is not in its place: {e}")),
    }
}

/// At the start of the app: after the first one, or an update with another sound of ours.
pub(crate) fn at_start() {
    let _ = std::thread::Builder::new().name("ghalbol-sounds".into()).spawn(|| chosen(false));
}

/// With a notice that the app shows itself.
pub(crate) fn of_notice() -> Option<Retained<UNNotificationSound>> {
    match message_sound() {
        MessageSound::Silent => None,
        MessageSound::Desktop => Some(UNNotificationSound::defaultSound()),
        MessageSound::Chosen => Some(UNNotificationSound::soundNamed(&NSString::from_str(MESSAGE))),
    }
}

/// The file inside the app (`apps/ghalbol/resources/ios`) for Apple's call page. `None`: the phone's own
/// ringtone.
pub(crate) fn ringtone() -> Option<Retained<NSString>> {
    let file = match ringtone_id().as_str() {
        DEVICE => return None,
        NONE => "ghalbol_silence.caf",
        _ => "ghalbol_ring.caf",
    };
    Some(NSString::from_str(file))
}
