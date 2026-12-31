//! Notices on the Linux desktop (`org.freedesktop.Notifications`).
//!
//! One bus connection does all of it. The notice server answers only the connection that posted
//! last, so a click is heard also after a newer message replaced the notice.

use std::collections::HashMap;

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;

use crate::desktop_notice::{Kind, Notice, Shown, Slots, Sound, clicked};
use crate::desktop_sounds::{MessageSound, message_sound};

const SERVER: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The desktop's own sound for a message.
const USUAL: &str = "message-new-instant";

pub(crate) struct Desktop {
    slots: Slots,
    bus: Option<Connection>,
}

impl Desktop {
    pub fn new(slots: Slots) -> Self {
        Self { slots, bus: None }
    }

    pub fn show(&mut self, slot: &str, notice: &Notice, count: u32, sound: Sound) -> zbus::Result<()> {
        if let Some(bus) = &self.bus {
            if post(bus, &self.slots, slot, notice, count, sound).is_ok() {
                return Ok(());
            }
        }
        // The first notice, or the server has been replaced since the last one.
        self.bus = None;
        let bus = connect(&self.slots)?;
        post(&bus, &self.slots, slot, notice, count, sound)?;
        self.bus = Some(bus);
        Ok(())
    }

    /// The server says when one is closed (`listen`).
    pub fn is_up(&self, _id: u32) -> bool {
        true
    }

    pub fn close(&self, id: u32) {
        if let Some(bus) = &self.bus {
            let _ = bus.call_method(Some(SERVER), PATH, Some(SERVER), "CloseNotification", &id);
        }
    }
}

fn connect(slots: &Slots) -> zbus::Result<Connection> {
    slots.lock().clear();
    let connection = Connection::session()?;
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path(PATH)?
        .interface(SERVER)?
        .build();
    let signals = MessageIterator::for_match_rule(rule, &connection, None)?;
    let slots = slots.clone();
    std::thread::spawn(move || listen(signals, &slots));
    Ok(connection)
}

fn post(
    connection: &Connection,
    slots: &Slots,
    slot: &str,
    notice: &Notice,
    count: u32,
    sound: Sound,
) -> zbus::Result<()> {
    let replaces = slots.lock().get(slot).map_or(0, |s| s.id);
    let title = notice.title(count);
    // Servers read it as markup.
    let body = escape(&notice.body());
    let category = match notice.kind {
        Kind::Call => "call.incoming",
        Kind::MissedCall => "call.unanswered",
        Kind::Message => "im.received",
        Kind::Unlock => "im",
    };
    let app_id = crate::host::default_app_namespace();
    let mut hints: HashMap<&str, Value> = HashMap::from([
        ("desktop-entry", Value::from(app_id)),
        ("category", Value::from(category)),
        ("urgency", Value::from(if notice.kind == Kind::Call { 2u8 } else { 1u8 })),
    ]);
    // The app itself rings for a call.
    let loud = sound == Sound::Heard && matches!(notice.kind, Kind::Message | Kind::MissedCall);
    let wanted = if loud { message_sound() } else { MessageSound::Silent };
    let plays = has(connection, "sound");
    let file = match wanted {
        MessageSound::Chosen if plays => crate::desktop_sounds::message_file(),
        _ => None,
    };
    match file {
        Some(file) => hints.insert("sound-file", Value::from(file.display().to_string())),
        None if wanted == MessageSound::Desktop => hints.insert("sound-name", Value::from(USUAL)),
        None => hints.insert("suppress-sound", Value::from(true)),
    };
    let open = crate::i18n::tc("notify_open_app");
    let mut actions = vec!["default", open.as_str()];
    if let Some(reply) = notice.reply.as_deref().filter(|_| has(connection, "inline-reply")) {
        actions.extend(["inline-reply", reply]);
        hints.insert("x-kde-reply-placeholder-text", Value::from(reply));
    }
    let icon = crate::linux_desktop_launch::icon_file();
    let reply = connection.call_method(
        Some(SERVER),
        PATH,
        Some(SERVER),
        "Notify",
        &(
            crate::desktop_notice::app_label(),
            replaces,
            icon,
            title,
            body,
            actions,
            hints,
            -1i32,
        ),
    )?;
    let id: u32 = reply.body().deserialize()?;
    slots.lock().insert(slot.to_string(), Shown { id, count, notice: notice.clone() });
    if wanted == MessageSound::Chosen && !plays && !is_quiet(connection) {
        crate::desktop_sounds::play_message();
    }
    Ok(())
}

/// "Do not disturb", as far as the desktop tells it.
fn is_quiet(connection: &Connection) -> bool {
    let answer = connection.call_method(
        Some(SERVER),
        PATH,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(SERVER, "Inhibited"),
    );
    answer
        .and_then(|a| a.body().deserialize::<zbus::zvariant::OwnedValue>())
        .is_ok_and(|quiet| bool::try_from(quiet).unwrap_or(false))
}

/// What the desktop can do: play the sound of a notice, or show a field to answer in, where others
/// would show a button that does nothing.
fn has(connection: &Connection, what: &str) -> bool {
    let answer = connection.call_method(Some(SERVER), PATH, Some(SERVER), "GetCapabilities", &());
    answer
        .and_then(|a| a.body().deserialize::<Vec<String>>())
        .is_ok_and(|all| all.iter().any(|c| c == what))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn listen(signals: MessageIterator, slots: &Slots) {
    // Comes right before the click it belongs to. Without it Wayland does not raise a window.
    let mut token: Option<(u32, String)> = None;
    for message in signals {
        let Ok(message) = message else { return };
        let header = message.header();
        let Some(member) = header.member() else { continue };
        match member.as_str() {
            "ActivationToken" => token = message.body().deserialize().ok(),
            "ActionInvoked" => {
                let Ok((id, _action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                if let Some(click) = slots.click(id) {
                    let token = token.take().filter(|(of, _)| *of == id).map(|(_, token)| token);
                    clicked(click, token.unwrap_or_default());
                }
            }
            "NotificationReplied" => {
                let Ok((id, text)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                slots.replied(id, &text);
            }
            "NotificationClosed" => {
                if let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() {
                    slots.lock().retain(|_, s| s.id != id);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_not_read_as_markup() {
        assert_eq!(escape("<b>A & B</b>"), "&lt;b&gt;A &amp; B&lt;/b&gt;");
    }
}
