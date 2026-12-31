//! The ringtone and the sound of a new message, as the person chose them. A phone keeps and plays
//! them itself (`GhalbolSounds.java`), a
//! computer and an iPhone do it in `desktop_sounds`.

#[cfg(target_os = "android")]
use crate::incoming_call_android as device;
#[cfg(not(target_os = "android"))]
use crate::desktop_sounds as device;

/// GhalBol's own sound.
pub const APP: &str = "app";
/// Whatever the device itself uses.
pub const DEVICE: &str = "device";
pub const NONE: &str = "none";
/// Before the place of a file that the person picked.
const PICKED: &str = "picked:";

const CANNOT_PLAY: &str = "This sound can't be played.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    Calls,
    Messages,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    /// [`APP`], [`DEVICE`], [`NONE`], or where the sound is.
    pub id: String,
    /// Empty for those three.
    pub name: String,
}

fn sound(line: &str) -> Option<Sound> {
    let (id, name) = line.split_once('\t')?;
    Some(Sound { id: id.into(), name: name.trim().into() })
}

/// Until the person chooses: a call rings like any other on the device, a message has GhalBol's sound.
pub(crate) fn at_first(what: For) -> &'static str {
    if what == For::Calls && device_has_one(what) { DEVICE } else { APP }
}

/// What is chosen now.
pub fn now(what: For) -> Sound {
    device::sound_now(what == For::Calls)
        .ok()
        .and_then(|line| sound(&line))
        .unwrap_or_else(|| Sound { id: at_first(what).into(), name: String::new() })
}

/// The sounds that came with the device or were added to it, by name.
pub fn of_device(what: For) -> Vec<Sound> {
    let lines = device::sounds(what == For::Calls).unwrap_or_default();
    let mut all: Vec<Sound> = lines.lines().filter_map(sound).filter(|s| !s.name.is_empty()).collect();
    all.sort_by_key(|s| s.name.to_lowercase());
    all
}

/// A computer has no ringtone of its own.
pub fn device_has_one(what: For) -> bool {
    cfg!(any(target_os = "android", target_os = "ios")) || what == For::Messages
}

/// Silence can't, and an iPhone doesn't let an app play the phone's own sounds.
pub fn can_be_heard(id: &str) -> bool {
    id != NONE && !(cfg!(target_os = "ios") && id == DEVICE)
}

/// An iPhone rings only with sounds that are inside the app.
pub fn takes_files(what: For) -> bool {
    !cfg!(target_os = "ios") || what == For::Messages
}

pub fn choose(what: For, sound: &Sound) -> Result<(), String> {
    match device::choose_sound(what == For::Calls, &sound.id, &sound.name) {
        Ok(true) => Ok(()),
        Ok(false) => Err(CANNOT_PLAY.into()),
        Err(e) => {
            crate::flow_log::warn("sounds", format!("not chosen: {e}"));
            Err(CANNOT_PLAY.into())
        }
    }
}

/// `place`: a path, or the address of a document on Android.
pub fn choose_file(what: For, place: &str) -> Result<(), String> {
    choose(what, &Sound { id: format!("{PICKED}{place}"), name: String::new() })
}

/// Once, as it will sound. Another one ends the one before.
pub fn play(what: For, id: &str) {
    if let Err(e) = device::play_sound(what == For::Calls, id) {
        crate::flow_log::warn("sounds", format!("not played: {e}"));
    }
}

pub fn stop() {
    let _ = device::stop_sound();
}
