//! Disguised entrances to Tor, for networks that block Tor itself.
//!
//! Tor asks a "pluggable transport" on this device for a connection, over SOCKS, with the settings
//! of the entrance as user name and password. Two transports are simple enough to live in the app:
//!
//! - **webtunnel**: a normal HTTPS website; one hidden path of it leads into Tor. The addresses
//!   change, so they are fetched when they are needed, from the Tor Project's service for apps.
//! - **meek**: requests to a large content network that carries many other sites. The open part of
//!   the connection names one of those. Slow, but needs no address that a block list could hold.
//!
//! Formats: `tpo/anti-censorship/pluggable-transports` (webtunnel, lyrebird) and Tor's `pt-spec`.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};

use super::http::{HttpDial, build_reqwest_blocking_client};
use super::socks_door::{self, Asked};
use crate::coord::webpki_client_config;
use crate::p2p::native_log;

/// "Moat", the service behind the connection help of Tor Browser.
const LIST_HOST: &str = "bridges.torproject.org";
const LISTS: [&str; 2] = ["settings", "defaults"];
const MAX_ENTRANCES: usize = 6;
/// The one of Tor Browser. The fingerprint is not in their list; the relay behind it shows this one
/// (seen 2026-12-28). A change of the relay shows in `real_tor_through_every_entrance`.
const MEEK: &str = "meek_lite 192.0.2.20:80 255EE68D31F265C768A43907EB00449D674F0FD2 url=https://1603026938.rsc.cdn77.org front=www.phpmyadmin.net";
const DIAL_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Disguise {
    WebTunnel,
    Meek,
}

impl Disguise {
    /// As in a bridge line.
    pub fn name(self) -> &'static str {
        match self {
            Self::WebTunnel => "webtunnel",
            Self::Meek => "meek_lite",
        }
    }

    /// Bridge lines to use now. Blocking.
    pub fn lines(self) -> Vec<String> {
        match self {
            Self::WebTunnel => fetch_webtunnel(),
            Self::Meek => vec![MEEK.to_string()],
        }
    }
}

fn fetch_webtunnel() -> Vec<String> {
    let kept = super::data_dir().map(|dir| dir.join("tor").join("entrances"));
    for list in LISTS {
        match ask_list(list) {
            Ok(lines) if !lines.is_empty() => {
                if let Some(kept) = &kept {
                    let _ = std::fs::write(kept, lines.join("\n"));
                }
                return lines;
            }
            Ok(_) => {}
            Err(e) => {
                native_log::info("reachability", format!("list of entrances: {e}"));
                // Without the entrances of last time it is worth a second question.
                if kept.as_ref().is_some_and(|kept| kept.exists()) {
                    break;
                }
            }
        }
    }
    // The list may be blocked by now, and the entrances of last time not.
    kept.and_then(|kept| std::fs::read_to_string(kept).ok()).map(|lines| kept_lines(&lines)).unwrap_or_default()
}

fn kept_lines(lines: &str) -> Vec<String> {
    lines.lines().filter(|line| line.starts_with("webtunnel ")).take(MAX_ENTRANCES).map(str::to_string).collect()
}

fn ask_list(list: &str) -> Result<Vec<String>, String> {
    let answer: serde_json::Value = build_reqwest_blocking_client(HttpDial::Direct, LIST_HOST, false, None)?
        .post(format!("https://{LIST_HOST}/moat/circumvention/{list}"))
        .header("Content-Type", "application/vnd.api+json")
        .body(r#"{"transports":["webtunnel"]}"#)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json())
        .map_err(|e| e.to_string())?;
    Ok(lines_in(&answer))
}

fn lines_in(answer: &serde_json::Value) -> Vec<String> {
    let settings = answer.get("settings").and_then(|s| s.as_array());
    settings
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("bridges")?.get("bridge_strings")?.as_array())
        .flatten()
        .filter_map(|line| line.as_str())
        .filter(|line| line.starts_with("webtunnel "))
        .take(MAX_ENTRANCES)
        .map(str::to_string)
        .collect()
}

/// Serve Tor's requests for `disguise` until the runtime ends.
pub(super) async fn serve(disguise: Disguise) -> io::Result<SocketAddr> {
    let (listener, addr) = socks_door::open().await?;
    tokio::spawn(accept(listener, disguise));
    Ok(addr)
}

async fn accept(listener: TcpListener, disguise: Disguise) {
    while let Ok((tcp, _)) = listener.accept().await {
        tokio::spawn(async move {
            let done = match socks_door::hear(tcp).await {
                Ok(asked) => enter(disguise, asked).await,
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = done {
                native_log::info("reachability", format!("{}: {e}", disguise.name()));
            }
        });
    }
}

async fn enter(disguise: Disguise, asked: Asked) -> Result<(), String> {
    let settings = settings_of(&asked);
    let opened = match disguise {
        Disguise::WebTunnel => tokio::time::timeout(DIAL_WAIT, webtunnel(&settings))
            .await
            .unwrap_or_else(|_| Err("timed out".into()))
            .map(Some),
        Disguise::Meek => Ok(None),
    };
    let tunnel = match opened {
        Ok(tunnel) => tunnel,
        Err(e) => {
            asked.reject().await;
            return Err(e);
        }
    };
    let mut tor = asked.accept().await.map_err(|e| e.to_string())?;
    match tunnel {
        Some(mut there) => {
            // The end of either side is the normal end.
            let _ = copy_bidirectional(&mut tor, &mut there).await;
            Ok(())
        }
        None => meek(&mut tor, &settings).await,
    }
}

/// `key=value;key=value`, with `\\` before a `;`, `=` or `\\` that belongs to the text. Split over
/// both fields where it is long; a password of one zero byte only fills the field.
fn settings_of(asked: &Asked) -> HashMap<String, String> {
    let mut all = asked.user.clone();
    if asked.password != [0] {
        all.extend_from_slice(&asked.password);
    }
    let (mut out, mut key, mut word) = (HashMap::new(), None, String::new());
    let mut chars = String::from_utf8_lossy(&all).into_owned().chars().collect::<Vec<_>>().into_iter();
    while let Some(c) = chars.next() {
        match c {
            '\\' => word.extend(chars.next()),
            '=' if key.is_none() => key = Some(std::mem::take(&mut word)),
            ';' => {
                if let Some(key) = key.take() {
                    out.insert(key, std::mem::take(&mut word));
                }
                word.clear();
            }
            c => word.push(c),
        }
    }
    if let Some(key) = key {
        out.insert(key, word);
    }
    out
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

async fn webtunnel(settings: &HashMap<String, String>) -> Result<Box<dyn Stream>, String> {
    if settings.contains_key("cert") {
        return Err("relay with a pinned certificate".into());
    }
    let url = settings.get("url").ok_or("no url")?;
    let url = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    if url.scheme() != "https" {
        return Err("not https".into());
    }
    let host = url.host_str().ok_or("url without a host")?.to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let tcp = match settings.get("addr") {
        Some(addr) => TcpStream::connect(addr).await,
        None => TcpStream::connect((host.as_str(), port)).await,
    }
    .map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    let shown = settings.get("servername").unwrap_or(&host).clone();
    let name = ServerName::try_from(shown).map_err(|e| e.to_string())?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(webpki_client_config()));
    let mut there = tls.connect(name, tcp).await.map_err(|e| e.to_string())?;
    upgrade(&mut there, &host, url.path()).await?;
    Ok(Box::new(there))
}

/// After this the connection carries Tor's bytes as they are.
async fn upgrade<S: Stream>(there: &mut S, host: &str, path: &str) -> Result<(), String> {
    let ask = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\n");
    there.write_all(ask.as_bytes()).await.map_err(|e| e.to_string())?;
    there.flush().await.map_err(|e| e.to_string())?;
    // Byte by byte: what follows the empty line belongs to Tor already.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8_192 {
            return Err("answer too long".into());
        }
        head.push(there.read_u8().await.map_err(|e| e.to_string())?);
    }
    let first = String::from_utf8_lossy(&head).lines().next().unwrap_or_default().to_string();
    if first.split(' ').nth(1) == Some("101") { Ok(()) } else { Err(format!("http answer: {first}")) }
}

const MEEK_PAYLOAD: usize = 0x10000;
const MEEK_FIRST_WAIT: Duration = Duration::from_millis(100);
const MEEK_LONGEST_WAIT: Duration = Duration::from_secs(5);
const MEEK_TRIES: u32 = 10;

/// Carries the connection in requests: each one takes along what there is to send and brings back
/// what has arrived.
async fn meek(tor: &mut TcpStream, settings: &HashMap<String, String>) -> Result<(), String> {
    let mut url = reqwest::Url::parse(settings.get("url").ok_or("no url")?).map_err(|e| e.to_string())?;
    let host = url.host_str().ok_or("url without a host")?.to_string();
    if let Some(front) = settings.get("front") {
        url.set_host(Some(front)).map_err(|e| e.to_string())?;
    }
    let http = reqwest::Client::builder()
        .use_preconfigured_tls(webpki_client_config())
        .http1_only()
        .connect_timeout(DIAL_WAIT)
        .timeout(Duration::from_secs(40))
        .build()
        .map_err(|e| e.to_string())?;
    let session = format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64());
    let mut buf = vec![0u8; MEEK_PAYLOAD];
    let mut wait = MEEK_FIRST_WAIT;
    loop {
        let sent = match tokio::time::timeout(wait, tor.read(&mut buf)).await {
            Ok(Ok(0)) => return Ok(()),
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => 0,
        };
        let got = meek_ask(&http, &url, &host, &session, &buf[..sent]).await?;
        tor.write_all(&got).await.map_err(|e| e.to_string())?;
        wait = if sent > 0 || !got.is_empty() {
            Duration::ZERO
        } else if wait.is_zero() {
            MEEK_FIRST_WAIT
        } else {
            (wait * 3 / 2).min(MEEK_LONGEST_WAIT)
        };
    }
}

async fn meek_ask(
    http: &reqwest::Client,
    url: &reqwest::Url,
    host: &str,
    session: &str,
    send: &[u8],
) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for _ in 0..MEEK_TRIES {
        let answer = http
            .post(url.clone())
            .header("Host", host)
            .header("X-Session-Id", session)
            .body(send.to_vec())
            .send()
            .await
            .and_then(|r| r.error_for_status());
        match answer {
            Ok(r) => return r.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string()),
            Err(e) => last = e.to_string(),
        }
        tokio::time::sleep(MEEK_FIRST_WAIT).await;
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_entrances_from_the_file_of_last_time() {
        let file = "webtunnel 192.0.2.1:1 AA url=https://a.example/x\n\nobfs4 192.0.2.2:1 BB\nwebtunnel 192.0.2.3:1 CC";
        let kept = kept_lines(file);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|line| line.starts_with("webtunnel ")));
    }

    #[test]
    fn reads_the_list() {
        let answer = serde_json::json!({ "settings": [
            { "bridges": { "type": "obfs4", "bridge_strings": ["obfs4 192.0.2.1:1 AA cert=x"] } },
            { "bridges": { "type": "webtunnel", "source": "bridgedb",
                "bridge_strings": ["webtunnel [2001:db8::1]:443 AA url=https://a.example.org/x ver=0.0.2"] } },
        ], "country": "xx" });
        assert_eq!(lines_in(&answer).len(), 1);
        assert!(lines_in(&serde_json::json!({ "settings": [], "country": "in" })).is_empty());
        assert!(lines_in(&serde_json::json!({ "errors": [] })).is_empty());
    }

    async fn heard(user: &'static str, password: &'static [u8]) -> HashMap<String, String> {
        let (door, addr) = socks_door::open().await.unwrap();
        tokio::spawn(async move {
            let mut tcp = TcpStream::connect(addr).await.unwrap();
            let mut hello = vec![5, 1, 2, 1, user.len() as u8];
            hello.extend(user.as_bytes());
            hello.push(password.len() as u8);
            hello.extend(password);
            hello.extend([5, 1, 0, 1, 192, 0, 2, 1, 0, 80]);
            tcp.write_all(&hello).await.unwrap();
            let _ = tcp.read_to_end(&mut Vec::new()).await;
        });
        settings_of(&socks_door::hear(door.accept().await.unwrap().0).await.unwrap())
    }

    #[tokio::test]
    async fn reads_the_settings_of_an_entrance() {
        let got = heard("url=https://a.example.org/x?a\\=b\\;c;ver=0.0.2", &[0]).await;
        assert_eq!(got["url"], "https://a.example.org/x?a=b;c");
        assert_eq!(got["ver"], "0.0.2");
        let long = heard("url=https://a.exam", b"ple.org/x;front=b").await;
        assert_eq!(long["url"], "https://a.example.org/x");
        assert_eq!(long["front"], "b");
    }

    #[tokio::test]
    async fn webtunnel_keeps_what_follows_the_answer() {
        let (mut app, mut site) = tokio::io::duplex(1024);
        let asked = tokio::spawn(async move {
            let mut got = vec![0u8; 1024];
            let n = site.read(&mut got).await.unwrap();
            let answer = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\nTOR";
            site.write_all(answer).await.unwrap();
            String::from_utf8(got[..n].to_vec()).unwrap()
        });
        upgrade(&mut app, "a.example.org", "/hidden").await.unwrap();
        let mut rest = [0u8; 3];
        app.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"TOR");
        assert!(asked.await.unwrap().starts_with("GET /hidden HTTP/1.1\r\nHost: a.example.org\r\n"));

        let (mut app, mut site) = tokio::io::duplex(1024);
        site.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").await.unwrap();
        assert!(upgrade(&mut app, "a.example.org", "/hidden").await.is_err());
    }
}
