//! Coord client ↔ coord server: sign-in, renewal, and servers from before sessions.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::http::StatusCode;
use ghalbol_coord::{AppState, ServerConfig};
use ghalbol_core::coord::{CoordEndpoint, CoordHttpClient};
use ghalbol_core::IdentityAlgorithm;
use ghalbol_core::{DecryptedIdentity, create_keystore_v1_with_algorithm};

fn identity(algorithm: IdentityAlgorithm) -> DecryptedIdentity {
    create_keystore_v1_with_algorithm("pw", algorithm, None).unwrap().1
}

fn coord(require_session: bool) -> axum::Router {
    let config = ServerConfig { require_session, ..ServerConfig::default() };
    ghalbol_coord::app(Arc::new(AppState::open_in_memory(config).unwrap()))
}

struct Server {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    /// The blocking client must not run inside a tokio runtime, so the server gets its own thread.
    fn start(app: axum::Router, addr: &str) -> Self {
        let listener = std::net::TcpListener::bind(addr).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                tokio::select! {
                    r = axum::serve(listener, app) => r.unwrap(),
                    _ = stopped => {}
                }
            });
        });
        Self { addr, stop: Some(stop), thread: Some(thread) }
    }

    fn client(&self) -> CoordHttpClient {
        CoordHttpClient::new(&format!("http://{}", self.addr), false).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.take().unwrap().send(());
        let _ = self.thread.take().unwrap().join();
    }
}

fn register(client: &CoordHttpClient, ident: &DecryptedIdentity) {
    let endpoint = CoordEndpoint { scheme: "tcp".into(), host: "203.0.113.5".into(), port: 4001 };
    client.register(ident, &[endpoint], Some("203.0.113.5"), None).unwrap();
}

#[test]
fn every_kind_of_identity_signs_in() {
    let server = Server::start(coord(true), "127.0.0.1:0");
    let client = server.client();
    for algorithm in [
        IdentityAlgorithm::Secp256k1,
        IdentityAlgorithm::Ed25519,
        IdentityAlgorithm::EcdsaP256,
    ] {
        let ident = identity(algorithm);
        register(&client, &ident);
        client.heartbeat(&ident).unwrap();
        client.lookup(&ident, &ident.identity_wire()).unwrap();
        assert_eq!(client.bridge_pending(&ident).unwrap()["pending"], serde_json::json!([]));
    }
}

#[test]
fn signs_in_again_after_coord_restarts() {
    let ident = identity(IdentityAlgorithm::Ed25519);
    let server = Server::start(coord(true), "127.0.0.1:0");
    let addr = server.addr.to_string();
    server.client().bridge_pending(&ident).unwrap();
    drop(server);
    let server = Server::start(coord(true), &addr);
    server.client().bridge_pending(&ident).unwrap();
}

#[test]
fn works_with_a_coord_from_before_sessions() {
    let gone = || axum::routing::post(|| async { StatusCode::NOT_FOUND });
    let old = axum::Router::new()
        .route("/v1/session/challenge", gone())
        .fallback_service(coord(false));
    let server = Server::start(old, "127.0.0.1:0");
    let client = server.client();
    let ident = identity(IdentityAlgorithm::Secp256k1);
    register(&client, &ident);
    client.heartbeat(&ident).unwrap();
    client.lookup(&ident, &ident.identity_wire()).unwrap();
    client.bridge_pending(&ident).unwrap();
}
