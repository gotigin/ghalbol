//! Notices on the Linux desktop (`org.freedesktop.Notifications`).
//!
//! One thread and one bus connection do all of it. The notice server answers only the connection
//! that posted last, so a click is heard also after a newer message replaced the notice, and jobs
//! run in order: a call that ends right after it rang cannot leave its notice behind.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;

const SERVER: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What a click opens. The window comes to the front in every case.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Click {
    Call,
    Chat(String),
    Unlock,
}

#[derive(Clone)]
pub(crate) struct Notice {
    pub title: String,
    pub body: String,
    /// Stays in front of the person until it is closed.
    pub urgent: bool,
    /// Notices in the same place are counted: "Asha (3)".
    pub counted: bool,
    pub sound: Option<&'static str>,
    pub category: &'static str,
    pub click: Click,
    /// Name of the field to answer in, where the desktop has one.
    pub reply: Option<String>,
}

enum Job {
    Show(String, Notice),
    Close(String),
    TakeReplies,
    CloseAll(Sender<()>),
}

struct Shown {
    id: u32,
    count: u32,
    notice: Notice,
}

type Slots = Arc<Mutex<HashMap<String, Shown>>>;

/// Post `notice`, in the place of the one that `slot` has now.
pub(crate) fn show(slot: String, notice: Notice) {
    send(Job::Show(slot, notice));
}

pub(crate) fn close(slot: &str) {
    send(Job::Close(slot.to_string()));
}

/// The notices that offer an answer stay, without the field.
pub(crate) fn take_replies() {
    send(Job::TakeReplies);
}

/// Before the app exits: nobody would answer a click any more.
pub(crate) fn close_all() {
    let (done, wait) = channel();
    if send(Job::CloseAll(done)) {
        let _ = wait.recv_timeout(Duration::from_millis(500));
    }
}

/// Tests take calls and messages from made-up people. Those are no news for whoever runs them.
fn may_post() -> bool {
    !cfg!(test) && !crate::linux_desktop_launch::skip_desktop_integration()
}

fn send(job: Job) -> bool {
    static WORKER: OnceLock<Mutex<Option<Sender<Job>>>> = OnceLock::new();
    if !may_post() {
        return false;
    }
    let mut worker = WORKER.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if worker.is_none() {
        // Nothing was posted yet.
        if !matches!(job, Job::Show(..)) {
            return false;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || work(&rx));
        *worker = Some(tx);
    }
    worker.as_ref().is_some_and(|tx| tx.send(job).is_ok())
}

fn work(jobs: &Receiver<Job>) {
    let slots = Slots::default();
    let mut bus: Option<Connection> = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Show(slot, notice) => {
                // The server can have been replaced since the last notice: once more on a new
                // connection.
                for _ in 0..2 {
                    if bus.is_none() {
                        bus = connect(&slots);
                    }
                    let Some(connection) = &bus else { break };
                    let (replaces, count) = lock(&slots).get(&slot).map_or((0, 1), |s| (s.id, s.count + 1));
                    match post(connection, &slots, &slot, &notice, replaces, count) {
                        Ok(()) => break,
                        Err(e) => {
                            crate::flow_log::warn("notice", format!("not shown: {e}"));
                            bus = None;
                        }
                    }
                }
            }
            Job::Close(slot) => {
                let gone = lock(&slots).remove(&slot);
                if let (Some(connection), Some(shown)) = (&bus, gone) {
                    close_id(connection, shown.id);
                }
            }
            Job::TakeReplies => {
                let Some(connection) = &bus else { continue };
                let open: Vec<_> = lock(&slots)
                    .iter()
                    .filter(|(_, shown)| shown.notice.reply.is_some())
                    .map(|(slot, shown)| (slot.clone(), shown.id, shown.count, shown.notice.clone()))
                    .collect();
                for (slot, id, count, notice) in open {
                    let silent = Notice { reply: None, sound: None, ..notice };
                    if let Err(e) = post(connection, &slots, &slot, &silent, id, count) {
                        crate::flow_log::warn("notice", format!("still offers an answer: {e}"));
                    }
                }
            }
            Job::CloseAll(done) => {
                let gone: Vec<u32> = lock(&slots).drain().map(|(_, shown)| shown.id).collect();
                if let Some(connection) = &bus {
                    gone.into_iter().for_each(|id| close_id(connection, id));
                }
                let _ = done.send(());
            }
        }
    }
}

fn lock(slots: &Slots) -> MutexGuard<'_, HashMap<String, Shown>> {
    slots.lock().unwrap_or_else(|e| e.into_inner())
}

fn connect(slots: &Slots) -> Option<Connection> {
    lock(slots).clear();
    let connection = Connection::session().ok()?;
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path(PATH)
        .ok()?
        .interface(SERVER)
        .ok()?
        .build();
    let signals = MessageIterator::for_match_rule(rule, &connection, None).ok()?;
    let slots = slots.clone();
    std::thread::spawn(move || listen(signals, &slots));
    Some(connection)
}

/// `replaces` is the notice to put it in the place of, 0 for none.
fn post(
    connection: &Connection,
    slots: &Slots,
    slot: &str,
    notice: &Notice,
    replaces: u32,
    count: u32,
) -> zbus::Result<()> {
    let title = title(&notice.title, if notice.counted { count } else { 1 });
    // Servers reject or hang on long ones, and read the text as markup.
    let body = escape(&notice.body.chars().take(256).collect::<String>());
    let app_id = crate::host::default_app_namespace();
    let mut hints: HashMap<&str, Value> = HashMap::from([
        ("desktop-entry", Value::from(app_id)),
        ("category", Value::from(notice.category)),
        ("urgency", Value::from(if notice.urgent { 2u8 } else { 1u8 })),
    ]);
    if let Some(sound) = notice.sound {
        hints.insert("sound-name", Value::from(sound));
    } else {
        hints.insert("suppress-sound", Value::from(true));
    }
    let open = crate::i18n::tc("notify_open_app");
    let mut actions = vec!["default", open.as_str()];
    if let Some(reply) = notice.reply.as_deref().filter(|_| has_reply_field(connection)) {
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
            crate::linux_desktop_launch::app_label(),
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
    lock(slots).insert(slot.to_string(), Shown { id, count, notice: notice.clone() });
    Ok(())
}

/// KDE has a field in the notice itself; others would show a button that does nothing.
fn has_reply_field(connection: &Connection) -> bool {
    let answer = connection.call_method(Some(SERVER), PATH, Some(SERVER), "GetCapabilities", &());
    answer
        .and_then(|a| a.body().deserialize::<Vec<String>>())
        .is_ok_and(|all| all.iter().any(|c| c == "inline-reply"))
}

fn title(title: &str, count: u32) -> String {
    let title: String = title.chars().take(128).collect();
    if count > 1 { format!("{title} ({count})") } else { title }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn close_id(connection: &Connection, id: u32) {
    let _ = connection.call_method(Some(SERVER), PATH, Some(SERVER), "CloseNotification", &id);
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
                let click = lock(slots).values().find(|s| s.id == id).map(|s| s.notice.click.clone());
                if let Some(click) = click {
                    let token = token.take().filter(|(of, _)| *of == id).map(|(_, token)| token);
                    clicked(click, token.unwrap_or_default());
                }
            }
            "NotificationReplied" => {
                let Ok((id, text)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let click = lock(slots).values().find(|s| s.id == id).map(|s| s.notice.click.clone());
                if let Some(Click::Chat(peer)) = click {
                    crate::message_notify::reply_from_notice(&peer, &text);
                }
            }
            "NotificationClosed" => {
                if let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() {
                    lock(slots).retain(|_, s| s.id != id);
                }
            }
            _ => {}
        }
    }
}

fn clicked(click: Click, token: String) {
    match click {
        Click::Call => crate::desktop_wake::call_tapped(),
        Click::Chat(peer) => crate::message_notify::chat_tapped(&peer),
        Click::Unlock => crate::desktop_wake::unlock_tapped(),
    }
    crate::desktop_wake::raise_window(token);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_never_reaches_the_desktop() {
        let notice = Notice {
            title: "x".into(),
            body: "x".into(),
            urgent: true,
            counted: false,
            sound: None,
            category: "call.incoming",
            click: Click::Call,
            reply: None,
        };
        assert!(!send(Job::Show("call".into(), notice)));
    }

    #[test]
    fn several_messages_of_a_chat_are_counted() {
        assert_eq!(title("Asha", 1), "Asha");
        assert_eq!(title("Asha", 3), "Asha (3)");
    }

    #[test]
    fn a_name_is_not_read_as_markup() {
        assert_eq!(escape("<b>A & B</b>"), "&lt;b&gt;A &amp; B&lt;/b&gt;");
    }

    #[test]
    fn a_click_opens_its_chat_and_raises_the_window() {
        clicked(Click::Unlock, "token-1".into());
        assert_eq!(crate::desktop_wake::take_window_raise().as_deref(), Some("token-1"));
        assert_eq!(crate::desktop_wake::take_window_raise(), None);
        assert!(crate::desktop_wake::take_unlock_wake());
        assert!(!crate::desktop_wake::take_unlock_wake());
    }
}
