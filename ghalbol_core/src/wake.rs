//! The wake-up signal from the app's side: giving the mailbox this phone's address, and asking it
//! to wake somebody we call. The signal itself is empty (`GhalbolWake.java`, `docs/GHALBOL_DELIVERY.md`).

use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// A call that could not be told to the mailbox by then has found its way or ended.
const CALL_WAITS: Duration = Duration::from_secs(30);
const MAX_CALLS: usize = 8;
/// Google may give a phone another address at any time.
#[cfg(target_os = "android")]
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(12 * 3600);

static NEWS: Notify = Notify::const_new();
static HERE: Mutex<Here> = Mutex::new(Here { address: None, calls: Vec::new() });

struct Here {
    address: Option<String>,
    calls: Vec<(String, Instant)>,
}

impl Here {
    fn call(&mut self, peer: &str) {
        self.calls.retain(|(who, since)| who != peer && since.elapsed() < CALL_WAITS);
        if self.calls.len() < MAX_CALLS {
            self.calls.push((peer.to_string(), Instant::now()));
        }
    }
}

fn here() -> MutexGuard<'static, Here> {
    HERE.lock().unwrap_or_else(|e| e.into_inner())
}

/// We call `peer`: their phone may have paused the app.
pub(crate) fn call(peer: &str) {
    here().call(peer);
    NEWS.notify_one();
}

/// Returns when there may be something for [`Told::next`].
pub(crate) async fn news() {
    NEWS.notified().await;
}

/// What one connection to the mailbox has been told.
#[derive(Default)]
pub(crate) struct Told {
    address: Option<String>,
}

impl Told {
    /// The next thing to tell a mailbox that knows the signal.
    pub(crate) fn next(&mut self) -> Option<Value> {
        self.next_of(&mut here())
    }

    fn next_of(&mut self, here: &mut Here) -> Option<Value> {
        if here.address.is_some() && here.address != self.address {
            self.address = here.address.clone();
            return Some(json!({ "type": "wake.set", "address": self.address }));
        }
        here.calls.retain(|(_, since)| since.elapsed() < CALL_WAITS);
        let (peer, _) = here.calls.pop()?;
        Some(json!({ "type": "wake.call", "recipient_wire": peer }))
    }
}

/// Get this phone's address for signals of the mailbox with this key.
pub(crate) fn ask_for_address(key: &str) {
    #[cfg(target_os = "android")]
    {
        static ASKED: Mutex<Option<(String, Instant)>> = Mutex::new(None);
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        let known = here().address.is_some();
        if known && asked.as_ref().is_some_and(|(k, at)| k == key && at.elapsed() < ASK_AGAIN_AFTER) {
            return;
        }
        *asked = Some((key.to_string(), Instant::now()));
        crate::incoming_call_android::ask_for_wake_address(key);
    }
    #[cfg(not(target_os = "android"))]
    let _ = key;
}

/// Log out: nobody is to be woken here any more.
pub(crate) fn forget() {
    *here() = Here { address: None, calls: Vec::new() };
    #[cfg(target_os = "android")]
    crate::incoming_call_android::forget_wake_address();
}

#[cfg(target_os = "android")]
mod from_java {
    use jni::sys::{JNIEnv, jclass};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolWake_addressKnown(_env: *mut JNIEnv, _class: jclass) {
        let address = crate::incoming_call_android::wake_address();
        crate::flow_log::info("app", format!("wake-up signal: address known={}", address.is_some()));
        super::here().address = address;
        super::NEWS.notify_one();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolWake_woken(_env: *mut JNIEnv, _class: jclass) {
        crate::flow_log::info("app", "wake-up signal");
        crate::background::look_at_connections();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_connection_hears_the_address_once_and_each_call_is_told_once() {
        let mut here = Here { address: None, calls: Vec::new() };
        let mut told = Told::default();
        assert_eq!(told.next_of(&mut here), None);
        here.address = Some("a1".into());
        assert_eq!(told.next_of(&mut here), Some(json!({ "type": "wake.set", "address": "a1" })));
        assert_eq!(told.next_of(&mut here), None);
        here.call("peer");
        here.call("peer");
        assert_eq!(told.next_of(&mut here), Some(json!({ "type": "wake.call", "recipient_wire": "peer" })));
        assert_eq!(told.next_of(&mut here), None);
        here.address = Some("a2".into());
        assert!(told.next_of(&mut here).is_some(), "another address");
        assert!(Told::default().next_of(&mut here).is_some(), "the next connection");
        here.calls.push(("late".into(), Instant::now() - CALL_WAITS));
        assert_eq!(told.next_of(&mut here), None, "that call is over");
    }
}
