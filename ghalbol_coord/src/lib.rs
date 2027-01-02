//! GhalBol coordination server — presence and endpoint discovery only.
//!
//! Does not store message content or transcripts. See workspace `README.md`.

pub mod addr;
mod auth;
mod blocks;
mod bridge;
mod bridge_auth;
mod config;
mod db;
mod error;
pub mod identity;
mod json_extract;
mod limits;
mod presence;
pub mod relay;
mod relays;
mod routes;
mod session;
mod traffic;

pub use auth::{registration_challenge_bytes, registration_message_digest};
pub use blocks::{Blocks, account_block_bytes};
pub use bridge_auth::bridge_request_bytes;
pub use bridge::BridgeRegistry;
pub use config::ServerConfig;
pub use error::ServerError;
pub use relays::{Place, Relays};
pub use traffic::{Io, Level, Traffic};
pub use identity::MAX_IDENTITY_PARAM_LEN;
pub use limits::HEARTBEAT_MAX_HITS;
pub use session::session_challenge_bytes;
pub use presence::{PeerEndpoint, PeerRecord, PresenceStore};

use axum::Router;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use tokio::sync::{Semaphore, watch};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

/// Max JSON body size for API requests (64 KiB).
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;

/// Concurrent HTTP work. Further requests are refused with 429.
pub const MAX_INFLIGHT_REQUESTS: usize = 512;

/// Questions for calls that wait for an answer. Every app that is online keeps one open, which is
/// no work, so they are not among [`MAX_INFLIGHT_REQUESTS`].
pub const MAX_WAITING_QUESTIONS: usize = 16_384;

/// Shared application state.
pub struct AppState {
    pub config: ServerConfig,
    pub presence: Arc<PresenceStore>,
    pub bridge: BridgeRegistry,
    pub blocks: Blocks,
    shutdown_tx: watch::Sender<bool>,
    /// Keeps the watch channel open so `send` stores the flag with no other subscribers.
    _shutdown_rx: watch::Receiver<bool>,
}

impl AppState {
    fn assemble(config: ServerConfig, presence: PresenceStore) -> Result<Self, ServerError> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let bridge = BridgeRegistry::from_env()
            .with(Relays::new(&config), Traffic::new(config.month_bytes, config.extra_bytes));
        Ok(Self {
            config,
            blocks: presence.blocks()?,
            presence: Arc::new(presence),
            bridge,
            shutdown_tx,
            _shutdown_rx: shutdown_rx,
        })
    }

    pub fn open(config: ServerConfig) -> Result<Self, ServerError> {
        let presence = PresenceStore::open(&config.database_path)?;
        tracing::info!(db = %config.database_path.display(), "sqlite ready");
        Self::assemble(config, presence)
    }

    /// Used by integration tests (`:memory:` SQLite).
    pub fn open_in_memory(config: ServerConfig) -> Result<Self, ServerError> {
        Self::assemble(config, PresenceStore::open_in_memory()?)
    }

    /// Sticky shutdown. Late subscribers still observe it (unlike `Notify::notify_waiters`).
    pub fn request_shutdown(&self) {
        // `send_replace` keeps the value even when no receivers are subscribed yet.
        self.shutdown_tx.send_replace(true);
    }

    pub fn shutdown_rx(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }
}

/// HTTP router (handlers only).
pub fn router(state: Arc<AppState>) -> Router {
    routes::router(state)
}

/// Production app: routes + body limit + in-flight cap + request tracing.
pub fn app(state: Arc<AppState>) -> Router {
    let inflight = Arc::new(Semaphore::new(MAX_INFLIGHT_REQUESTS));
    let waiting = Arc::new(Semaphore::new(MAX_WAITING_QUESTIONS));
    router(state)
        .layer(RequestBodyLimitLayer::new(MAX_REQUEST_BODY_BYTES))
        .layer(axum::middleware::from_fn(
            move |req: Request, next: Next| {
                let waits = req.uri().path() == routes::PENDING_PATH;
                let inflight = Arc::clone(if waits { &waiting } else { &inflight });
                async move {
                    match inflight.try_acquire_owned() {
                        Ok(permit) => {
                            let _permit = permit;
                            let response: Response = next.run(req).await;
                            response
                        }
                        Err(_) => {
                            error::ServerError::RateLimited("too many in-flight requests".into())
                                .into_response()
                        }
                    }
                }
            },
        ))
        .layer(TraceLayer::new_for_http())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::time::Duration;
    use tower::ServiceExt;

    #[tokio::test]
    async fn oversized_json_body_is_rejected_by_app_stack() {
        let state = Arc::new(AppState::open_in_memory(ServerConfig::default()).unwrap());
        let app = app(state);
        let pad = "a".repeat(MAX_REQUEST_BODY_BYTES);
        let body = format!(r#"{{"public_key_hex":"{pad}"}}"#);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/heartbeat")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            resp.status() == StatusCode::PAYLOAD_TOO_LARGE
                || resp.status() == StatusCode::BAD_REQUEST,
            "unexpected status {}",
            resp.status()
        );
    }

    #[tokio::test]
    async fn shutdown_is_visible_to_late_subscribers() {
        let state = AppState::open_in_memory(ServerConfig::default()).unwrap();
        state.request_shutdown();
        let mut rx = state.shutdown_rx();
        assert!(*rx.borrow());
        let got = tokio::time::timeout(Duration::from_secs(1), rx.wait_for(|v| *v))
            .await
            .expect("late subscriber must observe shutdown")
            .expect("watch sender still open");
        assert!(*got);
    }
}
