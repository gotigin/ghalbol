//! Notices on a computer: asked for here, shown by `linux_notice`, `windows_notice` or `apple_notice`.
//!
//! One thread does all of it, in order: a call that ends right after it rang cannot leave its
//! notice behind.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use crate::linux_notice::Desktop;
#[cfg(target_vendor = "apple")]
use crate::apple_notice::Desktop;
#[cfg(target_os = "windows")]
use crate::windows_notice::Desktop;

/// What a click opens. The window comes to the front in every case.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Click {
    #[cfg_attr(target_os = "ios", expect(dead_code, reason = "a call has the page of iOS"))]
    Call,
    Chat(String),
    Unlock,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// Stays in front of the person until the call is answered or over.
    #[cfg_attr(target_os = "ios", expect(dead_code, reason = "a call has the page of iOS"))]
    Call,
    MissedCall,
    Message,
    Unlock,
}

#[derive(Clone)]
pub(crate) struct Notice {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    pub click: Click,
    /// Name of the field to answer in, where the desktop has one.
    pub reply: Option<String>,
}

impl Notice {
    /// The title for the `count`th notice in its place: "Asha (3)".
    pub fn title(&self, count: u32) -> String {
        let title: String = self.title.chars().take(128).collect();
        match self.kind {
            Kind::Message | Kind::MissedCall if count > 1 => format!("{title} ({count})"),
            _ => title,
        }
    }

    /// Desktops reject or hang on long ones.
    pub fn body(&self) -> String {
        self.body.chars().take(256).collect()
    }
}

/// Silent: a notice that is up already changes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Sound {
    Heard,
    Silent,
}

enum Job {
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "windows"))]
    Listen,
    Show(String, Notice),
    Close(String),
    TakeReplies,
    CloseAll(Sender<()>),
}

/// A notice that is up. `id` is the desktop's number for it.
pub(crate) struct Shown {
    pub id: u32,
    pub count: u32,
    pub notice: Notice,
}

/// The notices that are up, by their place.
#[derive(Clone, Default)]
pub(crate) struct Slots(Arc<Mutex<HashMap<String, Shown>>>);

impl Slots {
    pub fn lock(&self) -> MutexGuard<'_, HashMap<String, Shown>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn click(&self, id: u32) -> Option<Click> {
        self.lock().values().find(|s| s.id == id).map(|s| s.notice.click.clone())
    }

    /// The person answered in the notice itself.
    pub fn replied(&self, id: u32, text: &str) {
        if let Some(Click::Chat(peer)) = self.click(id) {
            crate::message_notify::reply_from_notice(&peer, text);
        }
    }
}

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

/// At the start: Windows and macOS can have started the app for a click on a notice.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "windows"))]
pub(crate) fn listen() {
    send(Job::Listen);
}

/// Tests take calls and messages from made-up people. Those are no news for whoever runs them.
fn may_post() -> bool {
    #[cfg(target_os = "linux")]
    let skip = crate::linux_desktop_launch::skip_desktop_integration();
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "windows"))]
    let skip = std::env::var_os("GHALBOL_SKIP_DESKTOP_INSTALL").is_some_and(|v| v != "0");
    !cfg!(test) && !skip
}

fn send(job: Job) -> bool {
    static WORKER: OnceLock<Mutex<Option<Sender<Job>>>> = OnceLock::new();
    if !may_post() {
        return false;
    }
    let mut worker = WORKER.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if worker.is_none() {
        // Nothing was posted yet.
        if matches!(job, Job::Close(_) | Job::TakeReplies | Job::CloseAll(_)) {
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
    let mut desktop = Desktop::new(slots.clone());
    while let Ok(job) = jobs.recv() {
        match job {
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "windows"))]
            Job::Listen => {}
            Job::Show(slot, notice) => {
                let count = slots.lock().get(&slot).map_or(1, |s| s.count + 1);
                match desktop.show(&slot, &notice, count, Sound::Heard) {
                    Ok(()) => crate::flow_log::info("notice", format!("shown: {:?}", notice.kind)),
                    Err(e) => crate::flow_log::warn("notice", format!("not shown: {e}")),
                }
            }
            Job::Close(slot) => {
                let gone = slots.lock().remove(&slot);
                if let Some(shown) = gone {
                    desktop.close(shown.id);
                }
            }
            Job::TakeReplies => {
                let open: Vec<_> = slots
                    .lock()
                    .iter()
                    .filter(|(_, shown)| shown.notice.reply.is_some())
                    .map(|(slot, shown)| (slot.clone(), shown.id, shown.count, shown.notice.clone()))
                    .collect();
                for (slot, id, count, notice) in open {
                    if !desktop.is_up(id) {
                        slots.lock().remove(&slot);
                        continue;
                    }
                    let without = Notice { reply: None, ..notice };
                    if let Err(e) = desktop.show(&slot, &without, count, Sound::Silent) {
                        crate::flow_log::warn("notice", format!("still offers an answer: {e}"));
                    }
                }
            }
            Job::CloseAll(done) => {
                let gone: Vec<u32> = slots.lock().drain().map(|(_, shown)| shown.id).collect();
                gone.into_iter().for_each(|id| desktop.close(id));
                let _ = done.send(());
            }
        }
    }
}

pub(crate) fn clicked(click: Click, token: String) {
    match click {
        Click::Call => crate::desktop_wake::call_tapped(),
        Click::Chat(peer) => crate::message_notify::chat_tapped(&peer),
        Click::Unlock => crate::desktop_wake::unlock_tapped(),
    }
    crate::desktop_wake::raise_window(token);
}

/// At most one of these every 5 minutes: the start and each message in a locked app ask for it.
const UNLOCK_AGAIN_AFTER: Duration = Duration::from_secs(5 * 60);
const UNLOCK_SLOT: &str = "unlock";

pub(crate) fn notify_unlock_needed() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !may_post() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|at| at.elapsed() < UNLOCK_AGAIN_AFTER) {
        return;
    }
    *last = Some(Instant::now());
    show(
        UNLOCK_SLOT.into(),
        Notice {
            kind: Kind::Unlock,
            title: app_label(),
            body: crate::i18n::tc("notify_unlock_to_receive"),
            click: Click::Unlock,
            reply: None,
        },
    );
}

pub(crate) fn close_unlock_notice() {
    close(UNLOCK_SLOT);
}

/// The name people know the app by.
pub(crate) fn app_label() -> String {
    std::env::var("GHALBOL_APP_LABEL")
        .ok()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| "GhalBol".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(kind: Kind) -> Notice {
        Notice { kind, title: "Asha".into(), body: "x".into(), click: Click::Call, reply: None }
    }

    #[test]
    fn a_test_never_reaches_the_desktop() {
        assert!(!send(Job::Show("call".into(), notice(Kind::Call))));
    }

    #[test]
    fn several_messages_of_a_chat_are_counted() {
        assert_eq!(notice(Kind::Message).title(1), "Asha");
        assert_eq!(notice(Kind::Message).title(3), "Asha (3)");
        assert_eq!(notice(Kind::Call).title(3), "Asha");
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
