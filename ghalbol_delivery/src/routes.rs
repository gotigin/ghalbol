use axum::{
    Json, Router,
    extract::{Request, State},
    http::HeaderMap,
    response::IntoResponse,
    routing::get,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::ws::{ConnLimits, WsState, accept, spawn_stall_sweeper, spawn_ttl_sweeper};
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
            "held_bytes": state.registry.held_bytes(),
            "closed_slow_sockets": state.registry.closed_slow_sockets(),
            "blocked_accounts": state.store.blocked_accounts().unwrap_or(-1),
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
    State(state): State<Arc<AppState>>,
    request: Request,
) -> impl IntoResponse {
    let ws_state = Arc::new(WsState {
        store: state.store.clone(),
        policy: state.policy.clone(),
        registry: state.registry.clone(),
        shutdown: state.shutdown.subscribe(),
        ops: state.ops.clone(),
        wake: state.wake.clone(),
        limits: ConnLimits::from_config(&state.config),
        block_limits: state.block_limits.clone(),
        address: crate::blocks::caller_address(request.headers()),
    });
    accept(request, ws_state)
}

pub fn spawn_background_tasks(state: Arc<AppState>) {
    let _ = spawn_ttl_sweeper(
        state.store.clone(),
        state.registry.clone(),
        state.shutdown.subscribe(),
        state.ops.clone(),
    );
    spawn_stall_sweeper(
        &state.registry,
        ConnLimits::from_config(&state.config).auth_timeout,
        state.shutdown.subscribe(),
    );
}
