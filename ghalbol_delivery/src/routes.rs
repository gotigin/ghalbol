use axum::{
    Json, Router,
    extract::{State, WebSocketUpgrade},
    http::HeaderMap,
    response::IntoResponse,
    routing::get,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::ws::{ConnLimits, WsState, handle_socket, spawn_ttl_sweeper};
use crate::AppState;

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/ws", get(ws_upgrade))
        .with_state(state)
}

/// The numbers are for the operator on the server itself. nginx marks every request it forwards,
/// and those learn only that the service is up.
async fn health(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Json<Value> {
    let forwarded = headers.contains_key("x-forwarded-for") || headers.contains_key("x-real-ip");
    let connected = state.registry.connected_count().await;
    let live_sockets = state.registry.live_sockets();
    let body = match state.store.aggregate_health(connected) {
        Ok(_) if forwarded => json!({ "ok": true, "service": "ghalbol_delivery" }),
        Ok(metrics) => json!({
            "ok": true,
            "service": "ghalbol_delivery",
            "instance_id": crate::instance::instance_id(),
            "schema_version": crate::db::SCHEMA_VERSION,
            "connected_peers": metrics.connected_peers,
            "live_sockets": live_sockets,
            "pending_messages": metrics.pending_messages,
            "pending_bytes": metrics.pending_bytes,
            "oldest_pending_age_secs": metrics.oldest_pending_age_secs,
            "rejected_frames": state.ops.rejected_frames.load(Ordering::Relaxed),
            "rejected_connections": state.ops.rejected_connections.load(Ordering::Relaxed),
            "auth_failures": state.ops.auth_failures.load(Ordering::Relaxed),
            "uploads_total": state.ops.uploads_total.load(Ordering::Relaxed),
            "messages_expired": state.ops.messages_expired.load(Ordering::Relaxed),
        }),
        Err(e) => {
            tracing::warn!(error = %e, "health query failed");
            json!({
                "ok": false,
                "service": "ghalbol_delivery",
                "error": "unavailable",
            })
        }
    };
    Json(body)
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let max_bytes = state.config.max_ws_message_bytes;
    let ws_state = Arc::new(WsState {
        store: state.store.clone(),
        policy: state.policy.clone(),
        registry: state.registry.clone(),
        shutdown: state.shutdown.subscribe(),
        ops: state.ops.clone(),
        limits: ConnLimits::from_config(&state.config),
    });
    ws.max_message_size(max_bytes)
        .max_frame_size(max_bytes)
        // Every connected device holds one of these; the default is 128 KB.
        .read_buffer_size(8 * 1024)
        .on_upgrade(move |socket| handle_socket(socket, ws_state))
}

pub fn spawn_background_tasks(state: Arc<AppState>) {
    let _ = spawn_ttl_sweeper(
        state.store.clone(),
        state.registry.clone(),
        state.shutdown.subscribe(),
        state.ops.clone(),
    );
}
