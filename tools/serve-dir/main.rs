//! A tiny static file server for previewing a built site locally:
//!
//!     serve-dir <dir> [--bind 127.0.0.1] [--port 8000]
//!               [--isolate] [--accept-post /api/crash]
//!               [--rewrite /connect=/connect/index.html]...
//!               [--not-found /json/version]... [--fallback /index.html]
//!
//! std only. GET and HEAD, `index.html` for a directory, a 301 from `/dir` to
//! `/dir/`, the content types a Makepad wasm site needs (`application/wasm`
//! above all), `Cache-Control: no-store` so a preview never shows a stale
//! build, and no way out of the directory it was given.
//!
//! The optional flags are for the sites that mimic Firebase Hosting:
//!   --isolate            COOP / COEP / CORP headers (threaded wasm needs them)
//!   --accept-post PATH   a POST to PATH is read and answered 204 (a crash
//!                        reporter endpoint)
//!   --rewrite A=B        a path that is not a file, and starts with A, is
//!                        served as B
//!   --not-found PREFIX   a path under PREFIX that is not a file is a 404
//!   --fallback PATH      anything else that is not a file is served as PATH,
//!                        except binary / font assets, which stay 404 (an HTML
//!                        page served as a font would poison the font cache)

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Default)]
struct Options {
    isolate: bool,
    accept_post: Option<String>,
    rewrites: Vec<(String, String)>,
    not_found: Vec<String>,
    fallback: Option<String>,
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt" | "md" | "tsv" | "jsonl") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The file a URL path names inside `root`, never outside it.
fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path)?;
    let mut path = root.to_path_buf();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains('\\') || p.contains('\0') => return None,
            p => path.push(p),
        }
    }
    Some(path)
}

/// Assets that must 404 rather than fall back to the SPA page.
fn is_binary_asset(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".ttf", ".otf", ".woff", ".woff2", ".wasm", ".bin", ".png", ".jpg", ".jpeg", ".webp", ".svg", ".glb"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// A path that is not a file, given the rewrite rules: the URL path to serve
/// instead, or `None` for a 404.
fn rewrite(opts: &Options, url_path: &str) -> Option<String> {
    let under = |prefix: &str| {
        let p = prefix.trim_end_matches('/');
        url_path == p || url_path.starts_with(&format!("{p}/"))
    };
    if opts.not_found.iter().any(|p| under(p)) {
        return None;
    }
    if let Some((_, to)) = opts.rewrites.iter().find(|(from, _)| under(from)) {
        return Some(to.clone());
    }
    if is_binary_asset(url_path) {
        return None;
    }
    opts.fallback.clone()
}

fn respond(stream: &mut TcpStream, opts: &Options, status: &str, headers: &[(&str, String)], body: &[u8], head_only: bool) {
    let mut out = format!("HTTP/1.1 {status}\r\nCache-Control: no-store\r\nConnection: close\r\n");
    if opts.isolate {
        out.push_str(
            "Cross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\n\
             Cross-Origin-Resource-Policy: same-origin\r\n",
        );
    }
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let _ = stream.write_all(out.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
}

fn serve_file(stream: &mut TcpStream, opts: &Options, path: &Path, head_only: bool) -> bool {
    match File::open(path) {
        Ok(mut f) => {
            let mut body = Vec::new();
            if f.read_to_end(&mut body).is_err() {
                respond(stream, opts, "500 Internal Server Error", &[], b"read failed", head_only);
            } else {
                respond(stream, opts, "200 OK", &[("Content-Type", content_type(path).into())], &body, head_only);
            }
            true
        }
        Err(_) => false,
    }
}

fn handle(mut stream: TcpStream, root: &Path, opts: &Options) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut content_length = 0usize;
    loop {
        let mut h = String::new();
        match reader.read_line(&mut h) {
            Ok(0) => break,
            Ok(_) if h == "\r\n" || h == "\n" => break,
            Ok(_) => {
                if let Some((k, v)) = h.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            Err(_) => return,
        }
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let url_path = target.split(['?', '#']).next().unwrap_or("/");
    if method == "POST" {
        let mut sink = vec![0u8; content_length.min(1 << 20)];
        let _ = reader.read_exact(&mut sink);
        if opts.accept_post.as_deref().is_some_and(|p| url_path.trim_end_matches('/') == p.trim_end_matches('/')) {
            respond(&mut stream, opts, "204 No Content", &[], b"", false);
        } else {
            respond(&mut stream, opts, "404 Not Found", &[], b"not found", false);
        }
        return;
    }
    let head_only = method == "HEAD";
    if method != "GET" && !head_only {
        respond(&mut stream, opts, "405 Method Not Allowed", &[("Allow", "GET, HEAD".into())], b"method not allowed", false);
        return;
    }
    let Some(mut path) = resolve(root, url_path) else {
        respond(&mut stream, opts, "403 Forbidden", &[], b"forbidden", head_only);
        return;
    };
    if path.is_dir() {
        if path.join("index.html").is_file() {
            if !url_path.ends_with('/') {
                respond(&mut stream, opts, "301 Moved Permanently", &[("Location", format!("{url_path}/"))], b"", head_only);
                return;
            }
            path.push("index.html");
        }
    }
    if path.is_file() && serve_file(&mut stream, opts, &path, head_only) {
        return;
    }
    // Not a file: the Firebase-style rewrites, if any were asked for.
    if let Some(other) = rewrite(opts, url_path) {
        if let Some(p) = resolve(root, &other) {
            if p.is_file() && serve_file(&mut stream, opts, &p, head_only) {
                return;
            }
        }
    }
    respond(&mut stream, opts, "404 Not Found", &[("Content-Type", "text/plain; charset=utf-8".into())], b"not found", head_only);
}

fn usage() -> &'static str {
    "usage: serve-dir <dir> [--bind 127.0.0.1] [--port 8000] [--isolate] [--accept-post PATH]\n\
     \x20      [--rewrite FROM=TO]... [--not-found PREFIX]... [--fallback PATH]"
}

fn main() {
    let mut dir: Option<String> = None;
    let mut bind = "127.0.0.1".to_string();
    let mut port = "8000".to_string();
    let mut opts = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--bind" | "-b" => bind = args.next().unwrap_or(bind),
            "--port" | "-p" => port = args.next().unwrap_or(port),
            "--isolate" => opts.isolate = true,
            "--accept-post" => opts.accept_post = args.next(),
            "--rewrite" => match args.next().as_deref().and_then(|v| v.split_once('=')) {
                Some((from, to)) => opts.rewrites.push((from.to_string(), to.to_string())),
                None => {
                    eprintln!("serve-dir: --rewrite needs FROM=TO");
                    std::process::exit(2);
                }
            },
            "--not-found" => opts.not_found.extend(args.next()),
            "--fallback" => opts.fallback = args.next(),
            "-h" | "--help" => {
                println!("{}", usage());
                return;
            }
            other if dir.is_none() => dir = Some(other.to_string()),
            other => {
                eprintln!("serve-dir: unexpected argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(dir) = dir else {
        eprintln!("{}", usage());
        std::process::exit(2);
    };
    let root = match fs::canonicalize(&dir) {
        Ok(r) if r.is_dir() => r,
        _ => {
            eprintln!("serve-dir: {dir} is not a directory");
            std::process::exit(1);
        }
    };
    let listener = match TcpListener::bind(format!("{bind}:{port}")) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("serve-dir: cannot listen on {bind}:{port}: {e}");
            std::process::exit(1);
        }
    };
    println!("serving {} at http://{bind}:{port}/", root.display());
    let opts = Arc::new(opts);
    for stream in listener.incoming().flatten() {
        let (root, opts) = (root.clone(), Arc::clone(&opts));
        thread::spawn(move || handle(stream, &root, &opts));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_never_leaves_the_root() {
        let root = Path::new("/srv/site");
        assert_eq!(resolve(root, "/a/b.js"), Some(PathBuf::from("/srv/site/a/b.js")));
        assert_eq!(resolve(root, "/"), Some(PathBuf::from("/srv/site")));
        assert_eq!(resolve(root, "/../etc/passwd"), None);
        assert_eq!(resolve(root, "/a/%2e%2e/b"), None);
        assert_eq!(resolve(root, "/a%5Cb"), None);
    }

    #[test]
    fn percent_escapes_decode_and_bad_ones_are_refused() {
        assert_eq!(percent_decode("/a%20b").as_deref(), Some("/a b"));
        assert_eq!(percent_decode("/%E0%A4%B9").as_deref(), Some("/ह"));
        assert_eq!(percent_decode("/%zz"), None);
        assert_eq!(percent_decode("/%4"), None);
    }

    #[test]
    fn wasm_is_served_as_wasm() {
        assert_eq!(content_type(Path::new("x.wasm")), "application/wasm");
        assert_eq!(content_type(Path::new("x.tsv")), "text/plain; charset=utf-8");
    }

    #[test]
    fn rewrites_follow_the_hosting_rules_and_never_turn_assets_into_pages() {
        let opts = Options {
            rewrites: vec![("/connect".into(), "/connect/index.html".into()), ("/download/linux".into(), "/download/linux/index.html".into())],
            not_found: vec!["/json/version".into()],
            fallback: Some("/index.html".into()),
            ..Default::default()
        };
        assert_eq!(rewrite(&opts, "/connect/ab12").as_deref(), Some("/connect/index.html"));
        assert_eq!(rewrite(&opts, "/download/linux").as_deref(), Some("/download/linux/index.html"));
        assert_eq!(rewrite(&opts, "/json/version"), None);
        assert_eq!(rewrite(&opts, "/some/page").as_deref(), Some("/index.html"));
        assert_eq!(rewrite(&opts, "/fonts/x.ttf"), None, "a font is never the SPA page");
        assert_eq!(rewrite(&Options::default(), "/nothing"), None, "no fallback asked for: 404");
    }
}
