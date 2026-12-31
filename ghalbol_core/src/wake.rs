//! The wake-up signal from the app's side: giving the mailbox this phone's address, and asking it
//! to wake somebody we call. The signal itself is empty (`GhalbolWake.java`, `docs/GHALBOL_DELIVERY.md`).

use crate::public_key_util::same_contact_pk;
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// A call that could not be told to the mailbox by then has found its way or ended.
const CALL_WAITS: Duration = Duration::from_secs(30);
const MAX_CALLS: usize = 8;
/// While we dial, another signal follows the last one after this time: one may get lost, and a closed
/// account rings only for a while after each (`GhalbolClosedCallTimes.java`). The mailbox passes on one
/// every 4 seconds at most. Asked once a second, so this makes 5 seconds.
const NEXT_SIGNAL: Duration = Duration::from_millis(4_500);
/// No signal later than this after the first: the ringing after it lasts until the dialing ends.
const LAST_SIGNAL: Duration = Duration::from_millis(30_500);
/// Google may give a phone another address at any time.
#[cfg(target_os = "android")]
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(12 * 3600);

static NEWS: Notify = Notify::const_new();
static HERE: Mutex<Here> = Mutex::new(Here { addresses: Vec::new(), calls: Vec::new(), dials: Vec::new() });

struct Here {
    /// An Android phone has one, an iPhone one for notices and one for calls.
    addresses: Vec<String>,
    /// Not yet told to the mailbox.
    calls: Vec<(String, Instant)>,
    /// When the last call to somebody began, and when the last signal for it was due.
    dials: Vec<(String, Instant, Instant)>,
}

/// How a mailbox can wake phones, as it says when we sign in.
#[derive(Clone, Debug, Default)]
pub(crate) struct WakesBy {
    /// The push service of Android phones, with this key.
    pub web_key: Option<String>,
    /// Apple's.
    pub apple: bool,
}

impl WakesBy {
    pub(crate) fn of(ready: &Value) -> Self {
        let web_key = ready["wake_key"].as_str().map(String::from);
        Self { web_key, apple: ready["wake_apple"].as_bool().unwrap_or(false) }
    }

    pub(crate) fn any(&self) -> bool {
        self.web_key.is_some() || self.apple
    }
}

impl Here {
    #[cfg(any(test, target_os = "ios"))]
    fn keep(&mut self, kind: &str, token: &str) {
        let kind = format!("apple:{kind}:");
        self.addresses.retain(|a| !a.starts_with(&kind));
        self.addresses.push(format!("{kind}{token}"));
    }

    fn dial(&mut self, peer: &str, now: Instant) {
        self.dials.retain(|(who, began, _)| !same_contact_pk(who, peer) && now - *began < CALL_WAITS * 2);
        self.dials.push((peer.to_string(), now, now));
        self.call(peer);
    }

    /// Whether another signal is due.
    fn still_dials(&mut self, peer: &str, now: Instant) -> bool {
        let Some((_, began, last)) = self.dials.iter_mut().find(|(who, ..)| same_contact_pk(who, peer)) else {
            return false;
        };
        let due = now - *last >= NEXT_SIGNAL && now - *began <= LAST_SIGNAL;
        if due {
            *last = now;
            self.call(peer);
        }
        due
    }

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
    here().dial(peer, Instant::now());
    NEWS.notify_one();
}

/// The call of [`call`] has not reached `peer` yet. For every second that this is so.
pub(crate) fn still_dials(peer: &str) {
    if here().still_dials(peer, Instant::now()) {
        NEWS.notify_one();
    }
}

/// Returns when there may be something for [`Told::next`].
pub(crate) async fn news() {
    NEWS.notified().await;
}

/// What one connection to the mailbox has been told.
#[derive(Default)]
pub(crate) struct Told {
    addresses: Vec<String>,
    /// The contacts as they were then, and who was blocked.
    refused: Option<(u64, Vec<String>)>,
}

/// The mailbox takes no more.
const MAX_REFUSED: usize = 1000;

impl Told {
    /// Whose signals this phone doesn't want. Only an iPhone tells: it has to show something for each
    /// signal, before it can know from whom it is. An Android phone finds out by itself, in silence.
    pub(crate) fn refused(&mut self, app_namespace: &str) -> Option<Value> {
        let version = crate::contacts_v1::contacts_change_version();
        if self.refused.as_ref().is_some_and(|(of, _)| *of == version) {
            return None;
        }
        let mut blocked = crate::contacts_v1::blocked_wires(app_namespace)?;
        blocked.truncate(MAX_REFUSED);
        self.refuse(version, blocked)
    }

    /// The first list of a connection is told in any case: the mailbox may still have an old one.
    fn refuse(&mut self, version: u64, blocked: Vec<String>) -> Option<Value> {
        let news = self.refused.as_ref().is_none_or(|(_, told)| *told != blocked);
        let frame = news.then(|| json!({ "type": "wake.refuse", "senders": blocked }));
        self.refused = Some((version, blocked));
        frame
    }

    /// The next thing to tell a mailbox that knows the signal.
    pub(crate) fn next(&mut self) -> Option<Value> {
        self.next_of(&mut here())
    }

    fn next_of(&mut self, here: &mut Here) -> Option<Value> {
        if let Some(new) = here.addresses.iter().find(|a| !self.addresses.contains(a)) {
            self.addresses.push(new.clone());
            return Some(json!({ "type": "wake.set", "address": new }));
        }
        here.calls.retain(|(_, since)| since.elapsed() < CALL_WAITS);
        let (peer, _) = here.calls.pop()?;
        Some(json!({ "type": "wake.call", "recipient_wire": peer }))
    }
}

/// Get this phone's address for signals of a mailbox that can wake it.
pub(crate) fn ask_for_address(by: &WakesBy) {
    #[cfg(target_os = "ios")]
    if by.apple {
        crate::ios_wake::ask();
    }
    #[cfg(target_os = "android")]
    if let Some(key) = by.web_key.as_deref() {
        static ASKED: Mutex<Option<(String, Instant)>> = Mutex::new(None);
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        let known = !here().addresses.is_empty();
        if known && asked.as_ref().is_some_and(|(k, at)| k == key && at.elapsed() < ASK_AGAIN_AFTER) {
            return;
        }
        *asked = Some((key.to_string(), Instant::now()));
        crate::incoming_call_android::ask_for_wake_address(key);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = by;
}

/// iOS gave an address. A new one takes the place of the one with the same beginning.
#[cfg(target_os = "ios")]
pub(crate) fn address_known(kind: &str, token: &str) {
    here().keep(kind, token);
    NEWS.notify_one();
}

/// Log out: nobody is to be woken here any more.
pub(crate) fn forget() {
    #[cfg(target_os = "ios")]
    crate::ios_wake::forget();
    *here() = Here { addresses: Vec::new(), calls: Vec::new(), dials: Vec::new() };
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
        super::here().addresses = address.into_iter().collect();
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
        let mut here = Here { addresses: Vec::new(), calls: Vec::new(), dials: Vec::new() };
        let mut told = Told::default();
        assert_eq!(told.next_of(&mut here), None);
        here.addresses = vec!["a1".into()];
        assert_eq!(told.next_of(&mut here), Some(json!({ "type": "wake.set", "address": "a1" })));
        assert_eq!(told.next_of(&mut here), None);
        here.call("peer");
        here.call("peer");
        assert_eq!(told.next_of(&mut here), Some(json!({ "type": "wake.call", "recipient_wire": "peer" })));
        assert_eq!(told.next_of(&mut here), None);
        here.addresses = vec!["a2".into()];
        assert!(told.next_of(&mut here).is_some(), "another address");
        assert!(Told::default().next_of(&mut here).is_some(), "the next connection");
        here.calls.push(("late".into(), Instant::now() - CALL_WAITS));
        assert_eq!(told.next_of(&mut here), None, "that call is over");
    }

    #[test]
    fn who_is_blocked_is_told_at_first_and_when_it_changes() {
        let mut told = Told::default();
        let frame = |senders: &[&str]| Some(json!({ "type": "wake.refuse", "senders": senders }));
        assert_eq!(told.refuse(1, vec![]), frame(&[]));
        assert_eq!(told.refuse(2, vec![]), None, "another change of the contacts");
        assert_eq!(told.refuse(3, vec!["a".into()]), frame(&["a"]));
        assert_eq!(told.refuse(4, vec![]), frame(&[]));
    }

    #[test]
    fn an_iphone_tells_both_addresses_and_a_new_one_again() {
        let mut here = Here { addresses: Vec::new(), calls: Vec::new(), dials: Vec::new() };
        let mut told = Told::default();
        here.keep("notice", "a1");
        here.keep("call", "b1");
        let mut next = |here: &mut Here| told.next_of(here).map(|frame| frame["address"].clone());
        assert_eq!(next(&mut here), Some(json!("apple:notice:a1")));
        assert_eq!(next(&mut here), Some(json!("apple:call:b1")));
        assert_eq!(next(&mut here), None);
        here.keep("call", "b2");
        assert_eq!(here.addresses, ["apple:notice:a1", "apple:call:b2"]);
        assert_eq!(next(&mut here), Some(json!("apple:call:b2")));
        assert_eq!(next(&mut here), None);
    }

    #[test]
    fn a_call_asks_for_a_signal_every_five_seconds_and_the_next_call_at_once() {
        let mut here = Here { addresses: Vec::new(), calls: Vec::new(), dials: Vec::new() };
        let peer = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
        let other = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!here.still_dials(peer, start), "nobody called them");
        here.dial(peer, start);
        let due: Vec<u64> = (1..45).filter(|s| here.still_dials(peer, at(*s))).collect();
        assert_eq!(due, [5, 10, 15, 20, 25, 30]);
        here.calls.clear();
        here.dial(peer, at(52));
        here.dial(other, at(53));
        assert_eq!(here.calls.len(), 2);
        assert!(!here.still_dials(peer, at(56)) && here.still_dials(peer, at(57)));
        assert!(here.still_dials(other, at(58)));
    }
}
