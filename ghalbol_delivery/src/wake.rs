//! An empty signal through the push service of a phone's system, for an app that the phone paused.
//!
//! The connection of such an app looks alive, but nobody reads it. What the push service learns is
//! that a device got a signal, and when: no contents, no sender, and only Apple the kind. The message or the call
//! itself goes the usual way as soon as the app runs again. See `docs/GHALBOL_DELIVERY.md`.

use crate::apple::{APPLE, Apple};
use crate::config::DeliveryConfig;
use crate::error::{DeliveryError, Result};
use crate::store::MailboxStore;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use reqwest::StatusCode;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The only file here that has to be kept: with another key all apps must ask for new addresses.
const KEY_FILE: &str = "wake.key";
/// An app that runs has taken a message by then, and needs no signal.
const TIME_TO_TAKE: Duration = Duration::from_secs(3);
/// Between two signals for messages. One is enough for all that wait.
const MESSAGE_GAP: Duration = Duration::from_secs(15);
/// Between two signals for calls: a caller may ask for several connections for the same call.
const CALL_GAP: Duration = Duration::from_secs(4);
/// The signals for one call. The caller's app asks for them for half a minute.
const CALL_LASTS: Duration = Duration::from_secs(60);
/// Calls that ring an iPhone within [`CALLS_WITHIN`]: of one person to another, of one person to
/// everybody, and to one person from all together whom they have not written to.
const CALLS_TO_ONE: usize = 10;
const CALLS_TO_ALL: usize = 40;
const CALLS_OF_UNKNOWN: usize = 3;
const CALLS_WITHIN: Duration = Duration::from_secs(600);
/// How long the push service keeps a signal for a device that is off. A call is over by then.
pub(crate) const MESSAGE_TTL_SECS: u64 = 24 * 3600;
pub(crate) const CALL_TTL_SECS: u64 = 30;
/// The push service allows a day at most.
const PASS_LASTS: Duration = Duration::from_secs(12 * 3600);
pub(crate) const TRIES: u32 = 3;
const MAX_ADDRESS_BYTES: usize = 512;

/// What a signal is for. Only Apple is told: an iPhone must show a call page or a notice at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Message,
    /// Something waits that is no new message, such as an edit: nothing to show.
    Quiet,
    Call,
}

pub(crate) struct Wake {
    web: Option<WebPush>,
    apple: Option<Apple>,
    due: Mutex<HashMap<String, Due>>,
    calls: Mutex<Calls>,
}

/// The calls to iPhones, which ring for each signal. An Android phone finds out in silence.
#[derive(Default)]
struct Calls {
    /// By caller: whom they called lately, and when each call began.
    of: HashMap<String, Vec<(String, Instant)>>,
    /// By the person called: when calls of unknown people began.
    unknown: HashMap<String, Vec<Instant>>,
}

impl Calls {
    /// Whether this request of `caller` may give a signal.
    fn allow(&mut self, caller: &str, callee: &str, known: impl FnOnce() -> bool, now: Instant) -> bool {
        if self.of.len() + self.unknown.len() > 1024 {
            self.of.retain(|_, calls| calls.iter().any(|(_, at)| now - *at < CALLS_WITHIN));
            self.unknown.retain(|_, calls| calls.iter().any(|at| now - *at < CALLS_WITHIN));
        }
        let calls = self.of.entry(caller.to_string()).or_default();
        calls.retain(|(_, at)| now - *at < CALLS_WITHIN);
        let to_one = || calls.iter().filter(|(who, _)| who == callee);
        if to_one().any(|(_, at)| now - *at < CALL_LASTS) {
            return true;
        }
        if to_one().count() >= CALLS_TO_ONE || calls.len() >= CALLS_TO_ALL {
            return false;
        }
        if !known() {
            let unknown = self.unknown.entry(callee.to_string()).or_default();
            unknown.retain(|at| now - *at < CALLS_WITHIN);
            if unknown.len() >= CALLS_OF_UNKNOWN {
                return false;
            }
            unknown.push(now);
        }
        calls.push((callee.to_string(), now));
        true
    }
}

/// The push service of Android phones.
struct WebPush {
    key: SigningKey,
    /// What the app hands to the push service: only the owner of this key may use its address.
    public_key: String,
    url: reqwest::Url,
    http: reqwest::Client,
    pass: Mutex<Option<(String, Instant)>>,
}

/// The signals of one identity.
#[derive(Default)]
struct Due {
    /// A look at the mailbox is on its way.
    looking: bool,
    /// A new message is among what waits.
    to_show: bool,
    message: Option<Instant>,
    call: Option<Instant>,
    call_apple: Option<Instant>,
}

impl Wake {
    /// `None` when no push service is set.
    pub fn from_config(config: &DeliveryConfig) -> Result<Option<Self>> {
        let web = config.wake_url.as_deref().map(|url| WebPush::new(url, &config.data_dir)).transpose()?;
        let apple = config.wake_apple.as_ref().map(Apple::new).transpose()?;
        let any = web.is_some() || apple.is_some();
        Ok(any.then(|| Self { web, apple, due: Mutex::default(), calls: Mutex::default() }))
    }

    /// The key an Android phone needs to get an address.
    pub fn web_key(&self) -> Option<&str> {
        self.web.as_ref().map(|web| web.public_key.as_str())
    }

    pub fn wakes_apple(&self) -> bool {
        self.apple.is_some()
    }

    /// A message of `sender` was stored for `recipient`. If nobody has taken it soon, wake the app.
    pub fn message_waits(
        self: &Arc<Self>, store: &Arc<MailboxStore>, sender: &str, recipient: &str, since_ms: i64, quiet: bool,
    ) {
        if !may_wake(store, sender, recipient) {
            return;
        }
        let wait = {
            let mut due = self.due();
            let mine = due.entry(recipient.to_string()).or_default();
            mine.to_show |= !quiet;
            if std::mem::replace(&mut mine.looking, true) {
                return;
            }
            let gap = mine.message.map_or(Duration::ZERO, |at| MESSAGE_GAP.saturating_sub(at.elapsed()));
            gap.max(TIME_TO_TAKE)
        };
        let (wake, store, recipient) = (Arc::clone(self), Arc::clone(store), recipient.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            // From here on a new message starts a look of its own.
            let to_show = {
                let mut due = wake.due();
                let mine = due.entry(recipient.clone()).or_default();
                mine.looking = false;
                std::mem::take(&mut mine.to_show)
            };
            match store.waits_since(&recipient, since_ms) {
                Ok(true) => {}
                Ok(false) => return,
                Err(e) => return tracing::warn!(error = %e, "wake-up signal: mailbox not read"),
            }
            wake.due().entry(recipient.clone()).or_default().message = Some(Instant::now());
            wake.signal(&store, &recipient, if to_show { What::Message } else { What::Quiet }).await;
        });
    }

    /// `caller` calls `callee`. There is no time to find out first whether the app runs.
    pub fn call(self: &Arc<Self>, store: &Arc<MailboxStore>, caller: &str, callee: &str) {
        if !may_wake(store, caller, callee) {
            return;
        }
        let Ok(addresses) = store.wake_addresses(callee) else { return };
        let (apple, web): (Vec<_>, Vec<_>) = addresses.into_iter().partition(|a| a.starts_with(APPLE));
        let known = || store.has_written_to(callee, caller).unwrap_or(true);
        if !apple.is_empty()
            && self.calls.lock().unwrap_or_else(|e| e.into_inner()).allow(caller, callee, known, Instant::now())
            && is_due(&mut self.due().entry(callee.to_string()).or_default().call_apple)
        {
            self.signal_call(store, apple);
        }
        if !web.is_empty() && is_due(&mut self.due().entry(callee.to_string()).or_default().call) {
            self.signal_call(store, web);
        }
    }

    fn signal_call(self: &Arc<Self>, store: &Arc<MailboxStore>, addresses: Vec<String>) {
        let (wake, store) = (Arc::clone(self), Arc::clone(store));
        tokio::spawn(async move { wake.signal_to(&store, addresses, What::Call).await });
    }

    fn due(&self) -> std::sync::MutexGuard<'_, HashMap<String, Due>> {
        let mut due = self.due.lock().unwrap_or_else(|e| e.into_inner());
        if due.len() > 1024 {
            let old = |at: Option<Instant>| at.is_none_or(|at| at.elapsed() > MESSAGE_GAP);
            due.retain(|_, d| d.looking || !old(d.message) || !old(d.call) || !old(d.call_apple));
        }
        due
    }

    async fn signal(&self, store: &MailboxStore, identity: &str, what: What) {
        let addresses = match store.wake_addresses(identity) {
            Ok(addresses) => addresses,
            Err(e) => return tracing::warn!(error = %e, "wake-up signal: addresses not read"),
        };
        self.signal_to(store, addresses, what).await;
    }

    async fn signal_to(&self, store: &MailboxStore, addresses: Vec<String>, what: What) {
        for address in addresses {
            let answer = match (address.strip_prefix(APPLE), &self.apple, &self.web) {
                (Some(address), Some(apple), _) => match apple.send(address, what).await {
                    Some(answer) => answer,
                    None => continue,
                },
                (None, _, Some(web)) => web.send(&address, what).await,
                // That push service was switched off.
                _ => continue,
            };
            match answer {
                Ok(StatusCode::NOT_FOUND | StatusCode::GONE) => {
                    if let Err(e) = store.forget_wake_address(&address) {
                        tracing::warn!(error = %e, "wake-up signal: old address stays");
                    }
                }
                Ok(status) if status.is_success() => tracing::debug!("wake-up signal sent"),
                Ok(status) => tracing::warn!(%status, "wake-up signal refused"),
                // The address is part of the web address, which the error would show.
                Err(e) => tracing::warn!(error = %e.without_url(), "wake-up signal not sent"),
            }
        }
    }
}

/// Whether the last signal for a call is long enough ago. This one counts then.
fn is_due(last: &mut Option<Instant>) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= CALL_GAP);
    if due {
        *last = Some(Instant::now());
    }
    due
}

/// There is a device to wake, and its owner wants signals from `from`.
fn may_wake(store: &MailboxStore, from: &str, to: &str) -> bool {
    matches!(store.wake_addresses(to), Ok(a) if !a.is_empty())
        && !store.wakes_not_for(to, from).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "wake-up signal: refused senders not read");
            false
        })
}

impl WebPush {
    /// `url`: where the address of a device is appended, `https://fcm.googleapis.com/fcm/send/`.
    fn new(url: &str, data_dir: &Path) -> Result<Self> {
        let url = push_url(url)?;
        let key = read_or_make_key(&data_dir.join(KEY_FILE))?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| DeliveryError::Internal(format!("wake-up signal: {e}")))?;
        let public_key = URL_SAFE_NO_PAD.encode(key.verifying_key().to_encoded_point(false));
        Ok(Self { key, public_key, url, http, pass: Mutex::default() })
    }

    async fn send(&self, address: &str, what: What) -> reqwest::Result<StatusCode> {
        // The topic makes a later signal replace one that a switched-off device has not got yet.
        let (ttl_secs, topic) = match what {
            What::Call => (CALL_TTL_SECS, None),
            What::Message | What::Quiet => (MESSAGE_TTL_SECS, Some("m")),
        };
        let mut url = self.url.clone();
        url.set_path(&format!("{}{address}", self.url.path()));
        let mut tries = 0;
        loop {
            tries += 1;
            let mut request = self
                .http
                .post(url.clone())
                .header("TTL", ttl_secs)
                .header("Urgency", "high")
                .header("Content-Length", 0)
                .header("Authorization", format!("vapid t={}, k={}", self.pass(), self.public_key));
            if let Some(topic) = topic {
                request = request.header("Topic", topic);
            }
            let answer = request.send().await.map(|r| r.status());
            let again = match &answer {
                Ok(status) => status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS,
                Err(_) => true,
            };
            if !again || tries == TRIES {
                return answer;
            }
            tokio::time::sleep(Duration::from_secs(1) * tries).await;
        }
    }

    /// Says to the push service who sends (RFC 8292).
    fn pass(&self) -> String {
        let mut pass = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((pass, made)) = pass.as_ref()
            && made.elapsed() < PASS_LASTS / 2
        {
            return pass.clone();
        }
        let until = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + PASS_LASTS;
        let claims = serde_json::json!({
            "aud": self.url.origin().ascii_serialization(),
            "exp": until.as_secs(),
            "sub": "https://ghalbol.com",
        });
        let head = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
        let text = format!("{head}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let signature: Signature = self.key.sign(text.as_bytes());
        let made = format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
        *pass = Some((made.clone(), Instant::now()));
        made
    }
}

/// An address becomes the end of a web address: nothing in it may lead elsewhere.
pub(crate) fn check_address(address: &str) -> Result<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':');
    if address.is_empty() || address.len() > MAX_ADDRESS_BYTES || !address.bytes().all(plain) {
        return Err(DeliveryError::BadRequest("invalid wake-up address".into()));
    }
    Ok(address)
}

pub(crate) fn push_url(url: &str) -> Result<reqwest::Url> {
    let bad = |why: &str| DeliveryError::Internal(format!("address of the push service: {why}"));
    let url = reqwest::Url::parse(url).map_err(|e| bad(&e.to_string()))?;
    let here = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    if url.scheme() != "https" && !(url.scheme() == "http" && here) {
        return Err(bad("must be https"));
    }
    if !url.path().ends_with('/') {
        return Err(bad("must end with a slash"));
    }
    Ok(url)
}

fn read_or_make_key(path: &Path) -> Result<SigningKey> {
    let bad = |e: String| DeliveryError::Internal(format!("{}: {e}", path.display()));
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let bytes = hex::decode(text.trim()).map_err(|_| bad("not a key".into()))?;
            return SigningKey::from_slice(&bytes).map_err(|_| bad("not a key".into()));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(bad(e.to_string())),
    }
    // Next to all random numbers are keys.
    let key = loop {
        if let Ok(key) = SigningKey::from_slice(&rand::random::<[u8; 32]>()) {
            break key;
        }
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).map_err(|e| bad(e.to_string()))?;
    file.write_all(hex::encode(key.to_bytes()).as_bytes()).map_err(|e| bad(e.to_string()))?;
    file.sync_all().map_err(|e| bad(e.to_string()))?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;

    #[test]
    fn an_address_cannot_lead_elsewhere() {
        assert!(check_address("dq_kiWC_C0c:APA91bGsg2-3p").is_ok());
        for bad in ["", "../x", "a/b", "a?b", "a#b", "a b", "a%2f", "ä", &"a".repeat(513)] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_call_rings_an_iphone_for_a_minute_and_not_every_call_does() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut calls = Calls::default();
        let rung: Vec<u64> = (0..60).step_by(5).filter(|s| calls.allow("me", "them", || true, at(*s))).collect();
        assert_eq!(rung.len(), 12, "one call");
        assert_eq!(calls.of["me"].len(), 1);
        let mut soon = Calls::default();
        soon.of.insert("me".into(), vec![("them".into(), start); CALLS_TO_ONE]);
        assert!(!soon.allow("me", "them", || true, at(61)));
        assert!(soon.allow("another", "them", || true, at(61)), "others still ring");
        assert!(soon.allow("me", "them", || true, at(601)), "long ago");
        let reached = (0..100).filter(|n| calls.allow("dialer", &n.to_string(), || true, at(0))).count();
        assert_eq!(reached, CALLS_TO_ALL);
    }

    #[test]
    fn all_unknown_callers_share_a_few_calls() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut calls = Calls::default();
        let rung = (0..50).filter(|n| calls.allow(&format!("new{n}"), "them", || false, at(*n))).count();
        assert_eq!(rung, CALLS_OF_UNKNOWN);
        assert!(calls.allow("new0", "them", || false, at(50)), "the same call goes on");
        assert!(calls.allow("friend", "them", || true, at(50)));
        assert!(calls.allow("new9", "others", || false, at(50)));
        assert!(calls.allow("new9", "them", || false, at(603)), "long ago");
    }

    #[test]
    fn signals_go_only_over_https() {
        assert!(push_url("https://fcm.googleapis.com/fcm/send/").is_ok());
        assert!(push_url("http://127.0.0.1:9/x/").is_ok());
        assert!(push_url("http://fcm.googleapis.com/fcm/send/").is_err());
        assert!(push_url("https://fcm.googleapis.com/fcm/send").is_err());
    }

    #[test]
    fn the_key_stays_and_signs_the_pass() {
        let dir = tempfile::tempdir().unwrap();
        let wake = WebPush::new("https://push.example/send/", dir.path()).unwrap();
        let again = WebPush::new("https://push.example/send/", dir.path()).unwrap();
        assert_eq!(wake.public_key, again.public_key);

        let pass = wake.pass();
        let (text, signature) = pass.rsplit_once('.').unwrap();
        let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap();
        again.key.verifying_key().verify(text.as_bytes(), &signature).unwrap();
        let claims = URL_SAFE_NO_PAD.decode(text.split_once('.').unwrap().1).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["aud"], "https://push.example");

        std::fs::write(dir.path().join(KEY_FILE), "broken").unwrap();
        assert!(WebPush::new("https://push.example/send/", dir.path()).is_err(), "never replaced");
    }
}
