//! What people wrote to us from the app ("Write to us", docs/WRITE_TO_US.md).
//!
//!     ghalbol-letters [--dir local/support] [--url wss://…] [--once]
//!
//! Fetches the letters from the mailbox with our private key (`key.hex` in the folder), keeps them
//! there as they came, locked, and shows them on a page that only this computer can open. `--once`
//! only fetches: the mailbox drops a letter after 30 days, so a timer should run it.
//!
//! Everything in a letter comes from a stranger. The page shows it as plain text and runs no script.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use ghalbol_core::DecryptedIdentity;
use ghalbol_core::delivery_client::{connect_and_auth, ws_url_from_base};
use ghalbol_core::delivery_msg_v1::open_text_from_envelope;
use serde_json::Value;

const MAILBOX: &str = "wss://delivery.ghalbol.com:55003";
const EVERY: Duration = Duration::from_secs(120);
/// Nothing more came for this long: the mailbox is empty.
const QUIET: Duration = Duration::from_secs(4);

type Error = Box<dyn std::error::Error>;

struct Desk {
    dir: PathBuf,
    url: String,
    us: DecryptedIdentity,
}

struct Letter {
    file: String,
    came: SystemTime,
    text: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ghalbol-letters: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Error> {
    let (mut dir, mut url, mut once) = (PathBuf::from("local/support"), MAILBOX.to_string(), false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = args.next().ok_or("--dir needs a folder")?.into(),
            "--url" => url = args.next().ok_or("--url needs an address")?,
            "--once" => once = true,
            other => return Err(format!("unknown: {other}").into()),
        }
    }
    let key = fs::read_to_string(dir.join("key.hex")).map_err(|e| format!("{}: {e}", dir.join("key.hex").display()))?;
    let us = ghalbol_core::write_to_us::reader(&key)?;
    for part in ["new", "done"] {
        fs::create_dir_all(dir.join(part))?;
    }
    let desk = Desk { dir, url: ws_url_from_base(&url), us };
    ghalbol_core::rustls_init::ensure_rustls_crypto_provider();
    if once {
        let count = desk.fetch()?;
        println!("{count} new, {} to read", desk.letters("new").len());
        return Ok(());
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut secret = [0u8; 16];
    getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
    // Other programs and users of this computer, and web pages, don't know it.
    let secret = hex::encode(secret);
    let page = format!("http://{}/{secret}/", listener.local_addr()?);
    println!("{page}");
    let desk = std::sync::Arc::new(desk);
    let fetcher = desk.clone();
    std::thread::spawn(move || {
        loop {
            if let Err(e) = fetcher.fetch() {
                eprintln!("ghalbol-letters: {e}");
            }
            std::thread::sleep(EVERY);
        }
    });
    let _ = std::process::Command::new("xdg-open").arg(&page).spawn();
    for stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        if let Err(e) = desk.answer(stream, &secret) {
            eprintln!("ghalbol-letters: {e}");
        }
    }
    Ok(())
}

impl Desk {
    /// Take the waiting letters out of the mailbox. Each is on the disk before it goes from there.
    fn fetch(&self) -> Result<usize, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let mut session = connect_and_auth(&self.url, &self.us, None).await?;
            let mut count = 0;
            loop {
                let frame = match tokio::time::timeout(QUIET, session.recv_push()).await {
                    Err(_) => return Ok(count),
                    Ok(frame) => frame?,
                };
                let Some(frame) = frame.filter(|f| f["type"] == "message.inbound") else {
                    continue;
                };
                let envelope = &frame["envelope"];
                let (Some(id), Some(sender)) = (envelope["message_id"].as_str(), envelope["sender_wire"].as_str()) else {
                    continue;
                };
                match open_text_from_envelope(&self.us, envelope) {
                    Ok(_) => {
                        self.keep(id, sender, envelope).map_err(|e| format!("not kept: {e}"))?;
                        count += 1;
                    }
                    // Not from the app, or broken.
                    Err(e) => eprintln!("ghalbol-letters: thrown away: {e}"),
                }
                session.inbox_ack(&self.us, id, sender).await?;
            }
        })
    }

    fn keep(&self, id: &str, sender: &str, envelope: &Value) -> std::io::Result<()> {
        let name = file_name(id, sender);
        if self.dir.join("done").join(&name).exists() {
            return Ok(());
        }
        let (path, part) = (self.dir.join("new").join(&name), self.dir.join("part"));
        let mut file = fs::File::create(&part)?;
        file.write_all(envelope.to_string().as_bytes())?;
        file.sync_all()?;
        fs::rename(part, path)
    }

    /// The newest first.
    fn letters(&self, part: &str) -> Vec<Letter> {
        let Ok(entries) = fs::read_dir(self.dir.join(part)) else {
            return Vec::new();
        };
        let mut letters: Vec<Letter> = entries.flatten().filter_map(|e| self.open(&e.path())).collect();
        letters.sort_by_key(|l| std::cmp::Reverse(l.came));
        letters
    }

    fn open(&self, path: &Path) -> Option<Letter> {
        let envelope: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
        let (_, _, text) = open_text_from_envelope(&self.us, &envelope).ok()?;
        let came = fs::metadata(path).ok()?.modified().ok()?;
        Some(Letter { file: path.file_name()?.to_str()?.to_string(), came, text })
    }

    fn answer(&self, stream: TcpStream, secret: &str) -> std::io::Result<()> {
        let mut head = BufReader::new(stream.try_clone()?).take(16 * 1024);
        let mut first = String::new();
        head.read_line(&mut first)?;
        let mut line = String::new();
        while head.read_line(&mut line)? > 2 {
            line.clear();
        }
        let mut words = first.split_whitespace();
        let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        let Some(rest) = path.strip_prefix(&format!("/{secret}/")) else {
            return reply(stream, "404 Not Found", "", "");
        };
        match (method, rest.split_once('/')) {
            ("GET", None) if rest.is_empty() => reply(stream, "200 OK", "", &self.page("new")),
            ("GET", None) if rest == "done" => reply(stream, "200 OK", "", &self.page("done")),
            ("POST", Some((to @ ("new" | "done"), file))) if file.ends_with(".json") && is_plain(file) => {
                let from = if to == "done" { "new" } else { "done" };
                let _ = fs::rename(self.dir.join(from).join(file), self.dir.join(to).join(file));
                let back = if from == "new" { "" } else { "done" };
                reply(stream, "303 See Other", &format!("Location: /{secret}/{back}\r\n"), "")
            }
            _ => reply(stream, "404 Not Found", "", ""),
        }
    }

    fn page(&self, part: &str) -> String {
        let letters = self.letters(part);
        let (title, link, to, action) = match part {
            "new" => ("To read", "<a href=\"done\">Done</a>", "done", "Done"),
            _ => ("Done", "<a href=\"./\">To read</a>", "new", "Not done yet"),
        };
        let mut body = format!("<header><h1>{title} ({})</h1>{link}</header>", letters.len());
        if letters.is_empty() {
            body.push_str("<p>Nothing here.</p>");
        }
        for letter in &letters {
            let (words, log) = match letter.text.split_once("\n\nLog:\n") {
                Some((words, log)) => (words, Some(log)),
                None => (letter.text.as_str(), None),
            };
            let log = log.map_or(String::new(), |log| format!("<details><summary>App log</summary><pre>{}</pre></details>", plain(log)));
            body.push_str(&format!(
                "<article><small>{}</small><p>{}</p>{log}<form method=\"post\" action=\"{to}/{}\"><button>{action}</button></form></article>",
                ago(letter.came),
                plain(words),
                letter.file
            ));
        }
        // It looks again by itself, but not under somebody who reads an open log.
        format!("<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Letters to GhalBol</title><style>{STYLE}</style><main>{body}</main>")
    }
}

const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;background:#f3f5f8;color:#16202e;margin:0}\
main{max-width:760px;margin:auto;padding:24px 16px}header{display:flex;justify-content:space-between;align-items:baseline}\
article{background:#fff;border-radius:14px;padding:16px 20px;margin:16px 0}article p{white-space:pre-wrap;overflow-wrap:anywhere;margin:8px 0 16px}\
small{color:#5a6880}pre{white-space:pre-wrap;overflow-wrap:anywhere;font-size:12px;max-height:60vh;overflow:auto}\
button{font:inherit;border:0;border-radius:18px;padding:6px 18px;background:#0183fb;color:#fff;cursor:pointer;margin-top:12px}\
@media(prefers-color-scheme:dark){body{background:#0e141d;color:#e6ebf2}article{background:#1a2330}small{color:#93a1b8}a{color:#6ab4ff}}";

fn reply(mut stream: TcpStream, status: &str, more: &str, body: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'\r\n{more}\r\n{body}",
        body.len()
    )
}

fn is_plain(name: &str) -> bool {
    !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
}

/// The id is what the sender chose.
fn file_name(id: &str, sender: &str) -> String {
    let plain = |s: &str, most: usize| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(most).collect::<String>();
    format!("{}-{}.json", plain(id, 60), plain(sender, 80))
}

fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn ago(at: SystemTime) -> String {
    let minutes = at.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_can_neither_run_code_on_the_page_nor_choose_its_place() {
        assert_eq!(plain("<script>a&\"'"), "&lt;script&gt;a&amp;&quot;&#39;");
        assert_eq!(file_name("../../x/<b>", "ed25519:02ff"), "xb-ed2551902ff.json");
        assert!(is_plain("us-1-a.json") && !is_plain("../key.hex") && !is_plain(".x.json") && !is_plain("a%2Fb.json"));
    }
}
