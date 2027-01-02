//! The wake-up signal for iPhones, through Apple's push service.
//!
//! iOS wakes an app that was closed only for something it can show at once. So Apple learns a little
//! more than Google: whether the signal is for a call or a message. It gets fixed words, no contents
//! and no sender. See `docs/IPHONE_PLAN.md`.

use crate::config::AppleWake;
use crate::error::{DeliveryError, Result};
use crate::wake::{CALL_TTL_SECS, MESSAGE_TTL_SECS, TRIES, What, push_url};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use p256::pkcs8::DecodePrivateKey;
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// An iPhone has two addresses: `apple:notice:<token>` and `apple:call:<token>`.
pub(crate) const APPLE: &str = "apple:";
/// Apple refuses a pass that is older than an hour, and one that changes more than every 20 minutes.
const PASS_LASTS: Duration = Duration::from_secs(40 * 60);
/// A file that the app fills with the sound the person chose (`ghalbol_core/src/ios_sounds.rs`), so it
/// is the same for everybody here. Where it is missing, iOS plays the phone's own.
const SOUND: &str = "message.wav";

pub(crate) struct Apple {
    key: SigningKey,
    key_id: String,
    team: String,
    app: String,
    url: reqwest::Url,
    http: reqwest::Client,
    pass: Mutex<Option<(String, Instant)>>,
}

impl Apple {
    pub fn new(config: &AppleWake) -> Result<Self> {
        let bad = |why: String| DeliveryError::Internal(format!("wake-up signal for iPhones: {why}"));
        for (name, value) in [("KEY_ID", &config.key_id), ("TEAM", &config.team), ("APP", &config.app)] {
            if value.is_empty() {
                return Err(bad(format!("GHALBOL_DELIVERY_APPLE_{name} is missing")));
            }
        }
        let file = config.key_file.display();
        let text = std::fs::read_to_string(&config.key_file).map_err(|e| bad(format!("{file}: {e}")))?;
        // The error of the parser is left out: it is about the contents of a key.
        let key = SigningKey::from_pkcs8_pem(&text).map_err(|_| bad(format!("{file}: not a key")))?;
        let url = push_url(&config.url)?;
        let mut http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none());
        // Apple speaks HTTP/2 only. Without TLS (tests) nothing agrees on it first.
        if url.scheme() == "http" {
            http = http.http2_prior_knowledge();
        }
        let http = http.build().map_err(|e| bad(e.to_string()))?;
        let (key_id, team, app) = (config.key_id.clone(), config.team.clone(), config.app.clone());
        Ok(Self { key, key_id, team, app, url, http, pass: Mutex::default() })
    }

    /// `None` when there is nothing to send to this phone. `GONE` for every way in which Apple says
    /// that the address is dead.
    pub async fn send(&self, address: &str, what: What) -> Option<reqwest::Result<StatusCode>> {
        let (token, kind, topic, lasts, body) = match (address.split_once(':')?, what) {
            (("notice", token), What::Message) => {
                // "content-available": the app may also run for a moment, and get the message.
                let words = json!({
                    "alert": { "loc-key": "new_message" }, "sound": SOUND, "content-available": 1,
                });
                (token, "alert", self.app.clone(), MESSAGE_TTL_SECS, json!({ "aps": words }))
            }
            (("call", token), What::Call) => {
                (token, "voip", format!("{}.voip", self.app), CALL_TTL_SECS, json!({ "aps": {} }))
            }
            _ => return None,
        };
        let mut url = self.url.clone();
        url.set_path(&format!("{}{token}", self.url.path()));
        let until = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() + lasts;
        let mut tries = 0;
        loop {
            tries += 1;
            let mut request = self
                .http
                .post(url.clone())
                .header("authorization", format!("bearer {}", self.pass()))
                .header("apns-push-type", kind)
                .header("apns-topic", &topic)
                .header("apns-priority", "10")
                .header("apns-expiration", until)
                .body(body.to_string());
            if what == What::Message {
                // A later notice takes the place of the one before.
                request = request.header("apns-collapse-id", "m");
            }
            let answer = match request.send().await {
                Ok(answer) => Ok(status_of(answer).await),
                Err(e) => Err(e),
            };
            let again = match &answer {
                Ok(status) => status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS,
                Err(_) => true,
            };
            if !again || tries == TRIES {
                return Some(answer);
            }
            tokio::time::sleep(Duration::from_secs(1) * tries).await;
        }
    }

    /// Says to Apple who sends.
    fn pass(&self) -> String {
        let mut pass = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((pass, made)) = pass.as_ref()
            && made.elapsed() < PASS_LASTS
        {
            return pass.clone();
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let head = part(json!({ "alg": "ES256", "kid": self.key_id }));
        let text = format!("{head}.{}", part(json!({ "iss": self.team, "iat": now })));
        let signature: Signature = self.key.sign(text.as_bytes());
        let made = format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
        *pass = Some((made.clone(), Instant::now()));
        made
    }
}

/// A token that Apple never gave out, or gave to another app, is answered with 400 like our own
/// mistakes; only the reason tells them apart.
async fn status_of(answer: reqwest::Response) -> StatusCode {
    let status = answer.status();
    if status.is_success() {
        return status;
    }
    let reason: Value = serde_json::from_str(&answer.text().await.unwrap_or_default()).unwrap_or_default();
    let reason = reason["reason"].as_str().unwrap_or("");
    if matches!(reason, "BadDeviceToken" | "DeviceTokenNotForTopic" | "Unregistered") {
        return StatusCode::GONE;
    }
    tracing::warn!(%status, reason = %reason.escape_debug(), "wake-up signal: Apple's answer");
    status
}
