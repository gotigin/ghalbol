//! Signed-in sessions for the presence and bridge-offer endpoints.
//!
//! A client signs a one-time nonce with its identity key and gets a bearer token for that identity.
//! The token is an expiry time and the identity under a MAC whose key lives only in this process,
//! so there is no session table to fill, and a restart just makes clients sign in again.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::auth::{
    ChallengePurpose, decode_nonce_hex, decode_signature_hex, verify_identity_message,
};
use crate::error::{ApiResult, ServerError};
use crate::identity::{check_identity_param_len, normalize_identity_wire};
use crate::json_extract::ApiJson;
use crate::routes::RouteState;

pub const MESSAGE_DOMAIN: &str = "ghalbol:session:v1";
const SESSION_TTL: Duration = Duration::from_secs(3600);
const MAX_TOKEN_LEN: usize = 512;

/// What a client signs to open a session.
pub fn session_challenge_bytes(nonce: &[u8; 32], identity_wire: &str) -> Vec<u8> {
    format!(
        "{MESSAGE_DOMAIN}\n{}\n{}",
        hex::encode(nonce),
        identity_wire.trim().to_ascii_lowercase()
    )
    .into_bytes()
}

pub struct SessionKeys {
    key: [u8; 32],
    /// Expiry times count from here, so changing the system clock cannot stretch a session.
    started: Instant,
}

impl Default for SessionKeys {
    fn default() -> Self {
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);
        Self {
            key,
            started: Instant::now(),
        }
    }
}

impl SessionKeys {
    fn mac(&self, expires: &str, wire: &str) -> Hmac<Sha256> {
        let mut mac =
            <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key).expect("any key length");
        mac.update(expires.as_bytes());
        mac.update(b".");
        mac.update(wire.as_bytes());
        mac
    }

    fn issue(&self, wire: &str, ttl: Duration) -> String {
        let expires = (self.started.elapsed() + ttl).as_secs().to_string();
        let tag = hex::encode(self.mac(&expires, wire).finalize().into_bytes());
        format!("{expires}.{tag}.{wire}")
    }

    /// The identity a token was issued to.
    fn check(&self, token: &str) -> Option<String> {
        if token.len() > MAX_TOKEN_LEN {
            return None;
        }
        let mut parts = token.splitn(3, '.');
        let (expires, tag, wire) = (parts.next()?, parts.next()?, parts.next()?);
        self.mac(expires, wire)
            .verify_slice(&hex::decode(tag).ok()?)
            .ok()?;
        (self.started.elapsed().as_secs() < expires.parse().ok()?).then(|| wire.to_string())
    }
}

impl RouteState {
    /// Identity of the caller. `None` only when the server still admits clients without a session.
    pub(crate) fn caller(&self, headers: &HeaderMap) -> ApiResult<Option<String>> {
        let Some(value) = headers.get(AUTHORIZATION) else {
            if self.app.config.require_session {
                return Err(ServerError::Unauthorized("session required".into()));
            }
            return Ok(None);
        };
        value
            .to_str()
            .ok()
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(|token| self.sessions.check(token.trim()))
            .ok_or_else(|| ServerError::Unauthorized("session invalid or expired".into()))
            .and_then(|wire| self.app.presence.refuse_blocked(&wire).map(|()| Some(wire)))
    }

    /// The caller, who has to have a session.
    pub(crate) fn signed_in(&self, headers: &HeaderMap) -> ApiResult<String> {
        self.caller(headers)?.ok_or_else(|| ServerError::Unauthorized("session required".into()))
    }

    /// Fails when the caller signed in as someone other than `wire`.
    pub(crate) fn caller_is(&self, headers: &HeaderMap, wire: &str) -> ApiResult<()> {
        match self.caller(headers)? {
            Some(caller) if !caller.eq_ignore_ascii_case(wire) => Err(ServerError::Unauthorized(
                "session belongs to another identity".into(),
            )),
            _ => Ok(()),
        }
    }
}

#[derive(Deserialize)]
pub struct SessionChallengeRequest {
    identity_wire: String,
}

#[derive(Serialize)]
pub struct SessionChallengeResponse {
    nonce_hex: String,
    message_domain: &'static str,
}

pub async fn session_challenge(
    State(state): State<Arc<RouteState>>,
    ApiJson(req): ApiJson<SessionChallengeRequest>,
) -> ApiResult<axum::Json<SessionChallengeResponse>> {
    check_identity_param_len(req.identity_wire.trim())?;
    let wire = normalize_identity_wire(&req.identity_wire)?;
    let pending = state.challenges.lock().await.issue(
        ChallengePurpose::Session,
        &wire,
        state.app.config.challenge_ttl,
    )?;
    Ok(axum::Json(SessionChallengeResponse {
        nonce_hex: hex::encode(pending.nonce),
        message_domain: MESSAGE_DOMAIN,
    }))
}

#[derive(Deserialize)]
pub struct SessionRequest {
    identity_wire: String,
    nonce_hex: String,
    signature_hex: String,
}

#[derive(Serialize)]
pub struct SessionResponse {
    token: String,
    expires_in_secs: u64,
}

pub async fn open_session(
    State(state): State<Arc<RouteState>>,
    ApiJson(req): ApiJson<SessionRequest>,
) -> ApiResult<axum::Json<SessionResponse>> {
    check_identity_param_len(req.identity_wire.trim())?;
    let wire = normalize_identity_wire(&req.identity_wire)?;
    let nonce = decode_nonce_hex(&req.nonce_hex)?;
    let sig = decode_signature_hex(&req.signature_hex)?;
    {
        let mut ch = state.challenges.lock().await;
        // Peek first so a bad signature does not burn the owner's challenge.
        ch.peek_valid(ChallengePurpose::Session, &wire, &nonce)?;
        verify_identity_message(&wire, &session_challenge_bytes(&nonce, &wire), &sig)?;
        ch.take_valid(ChallengePurpose::Session, &wire, &nonce)?;
    }
    state.app.presence.refuse_blocked(&wire)?;
    Ok(axum::Json(SessionResponse {
        token: state.sessions.issue(&wire, SESSION_TTL),
        expires_in_secs: SESSION_TTL.as_secs(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_names_its_identity_and_cannot_be_edited() {
        let keys = SessionKeys::default();
        let token = keys.issue("ed25519:aa", SESSION_TTL);
        assert_eq!(keys.check(&token).as_deref(), Some("ed25519:aa"));
        assert!(keys.check(&token.replace("ed25519:aa", "ed25519:bb")).is_none());
        assert!(keys.check(&format!("9{token}")).is_none());
        assert!(keys.check("").is_none());
        assert!(SessionKeys::default().check(&token).is_none());
    }

    #[test]
    fn a_token_expires() {
        let keys = SessionKeys::default();
        assert!(keys.check(&keys.issue("aa", Duration::ZERO)).is_none());
    }
}
