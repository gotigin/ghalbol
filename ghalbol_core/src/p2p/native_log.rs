//! In-process diagnostic log for the DM node (forwarded to Makepad via `GossipChatEvent::NativeLog`).
//!
//! - **stderr / adb logcat:** all levels (grep `ghalbol`); cleaned in a released app.
//! - **Makepad App log:** `info`/`warn`/`error` for connectivity tags; `debug` only when
//!   `GHALBOL_VERBOSE_LOG=1` (avoids UI stalls from kad/mDNS tick noise).

use std::collections::VecDeque;
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct NativeLogLine {
    pub level: &'static str,
    pub tag: String,
    pub message: String,
}

type LogSink = Box<dyn Fn(NativeLogLine) + Send + Sync>;

static SINK: OnceLock<Mutex<Option<LogSink>>> = OnceLock::new();
static VERBOSE: OnceLock<AtomicBool> = OnceLock::new();

fn sink_mx() -> &'static Mutex<Option<LogSink>> {
    SINK.get_or_init(|| Mutex::new(None))
}

fn verbose_mx() -> &'static AtomicBool {
    VERBOSE.get_or_init(|| {
        let on = std::env::var("GHALBOL_VERBOSE_LOG")
            .map(|v| {
                let v = v.trim().to_ascii_lowercase();
                matches!(v.as_str(), "1" | "true" | "yes" | "on")
            })
            .unwrap_or(false);
        AtomicBool::new(on)
    })
}

/// High-volume libp2p detail (`debug` native lines forwarded to Makepad when true).
pub fn verbose_enabled() -> bool {
    verbose_mx().load(Ordering::Relaxed)
}

/// Register FFI/event forwarder while the P2P worker runs. Pass `None` on stop.
pub fn set_sink(sink: Option<LogSink>) {
    if let Ok(mut g) = sink_mx().lock() {
        *g = sink;
    }
}

/// What the system keeps of it stays longer than the app runs, so a released app writes there only
/// what may be handed on too. Every line has a cleaner of its own: one for all would remember every id.
fn for_the_system(message: &str, released: bool) -> std::borrow::Cow<'_, str> {
    if released { crate::log_clean::Cleaner::default().line(message).into() } else { message.into() }
}

fn stderr_line(level: &str, tag: &str, message: &str) {
    let message = &*for_the_system(message, crate::endpoint_guard::is_production());
    eprintln!("[ghalbol/{level}] [{tag}] {message}");
    #[cfg(target_os = "android")]
    {
        // Makepad APK does not always surface eprintln in `adb logcat`; mirror
        // to the Android log so call/coord failures are greppable as `ghalbol`.
        android_log_line(level, tag, message);
    }
}

#[cfg(target_os = "android")]
fn android_log_line(level: &str, tag: &str, message: &str) {
    use std::ffi::CString;
    let prio = match level {
        "error" => 6, // ANDROID_LOG_ERROR
        "warn" => 5,  // ANDROID_LOG_WARN
        "info" => 4,  // ANDROID_LOG_INFO
        _ => 3,       // ANDROID_LOG_DEBUG
    };
    let tag_c = CString::new(format!("ghalbol/{tag}")).unwrap_or_default();
    let msg_c = CString::new(message).unwrap_or_else(|_| CString::new("(log)").unwrap());
    unsafe {
        unsafe extern "C" {
            fn __android_log_write(
                prio: std::os::raw::c_int,
                tag: *const std::os::raw::c_char,
                text: *const std::os::raw::c_char,
            ) -> std::os::raw::c_int;
        }
        let _ = __android_log_write(prio, tag_c.as_ptr(), msg_c.as_ptr());
    }
}

/// Identity keys are enough to look someone up, so a log line only names the first characters.
fn shorten_keys(message: &str) -> String {
    const KEEP: usize = 8;
    const MIN_KEY_DIGITS: usize = 40;
    map_runs(message, |c| c.is_ascii_hexdigit(), |run| {
        (run.len() >= MIN_KEY_DIGITS).then(|| format!("{}…", &run[..KEEP]))
    })
}

/// The in-app log is made to be shared, so it does not say from where anyone connects.
pub(crate) fn hide_addresses(message: &str) -> String {
    use std::net::{IpAddr, SocketAddr};
    let part = |c: char| c.is_ascii_hexdigit() || c == '.' || c == ':';
    map_runs(message, part, |run| {
        let token = run.trim_end_matches(['.', ':']);
        let ip = token
            .parse::<IpAddr>()
            .or_else(|_| token.parse::<SocketAddr>().map(|a| a.ip()))
            // A full IPv6 address with a port behind it, without brackets.
            .or_else(|_| token.rsplit_once(':').map_or("", |(ip, _)| ip).parse::<IpAddr>())
            .ok()?;
        let own = ip.is_loopback() || ip.is_unspecified();
        (!own).then(|| format!("<address>{}", &run[token.len()..]))
    })
}

/// Replace every longest run of matching ASCII characters for which `with` gives something.
fn map_runs(
    text: &str,
    matches: impl Fn(char) -> bool,
    with: impl Fn(&str) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&matches) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !matches(c)).unwrap_or(rest.len());
        let run = &rest[..end];
        out.push_str(with(run).as_deref().unwrap_or(run));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn emit(level: &'static str, tag: &str, message: impl Display) {
    let msg = shorten_keys(&message.to_string());
    stderr_line(level, tag, &msg);
    remember_line(level, tag, &msg);

    if level == "debug" && !verbose_enabled() {
        return;
    }

    let line = NativeLogLine {
        level,
        tag: tag.to_string(),
        message: msg,
    };
    if let Ok(g) = sink_mx().lock() {
        if let Some(s) = g.as_ref() {
            s(line);
        }
    }
}

pub fn debug(tag: &str, message: impl Display) {
    emit("debug", tag, message);
}

pub fn info(tag: &str, message: impl Display) {
    emit("info", tag, message);
}

pub fn warn(tag: &str, message: impl Display) {
    emit("warn", tag, message);
}

pub fn error(tag: &str, message: impl Display) {
    emit("error", tag, message);
}

/// A day with chats and some calls, in about a megabyte of memory at most times.
const LOG_CAP: usize = 3_000;
/// Per-line ceiling so a single pathological message cannot balloon the ring.
const LOG_LINE_MAX_CHARS: usize = 2_048;

fn log_ring() -> &'static Mutex<VecDeque<(SystemTime, String)>> {
    static RING: OnceLock<Mutex<VecDeque<(SystemTime, String)>>> = OnceLock::new();
    RING.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn remember_line(level: &str, tag: &str, message: &str) {
    if level == "debug" && !verbose_enabled() {
        return;
    }
    let mut line = format!("[{level}] {tag}: {}", hide_addresses(message));
    if line.chars().count() > LOG_LINE_MAX_CHARS {
        line = line.chars().take(LOG_LINE_MAX_CHARS).collect();
        line.push('…');
    }
    if let Ok(mut ring) = log_ring().lock() {
        ring.push_back((SystemTime::now(), line));
        while ring.len() > LOG_CAP {
            ring.pop_front();
        }
    }
}

/// The newest lines, newest first, as a person may hand them on ([`crate::log_clean`]). In front: how
/// long before `now`, not the time of day.
pub fn recent_lines(now: SystemTime) -> Vec<String> {
    let lines: Vec<_> = log_ring()
        .lock()
        .map(|ring| ring.iter().rev().cloned().collect())
        .unwrap_or_default();
    let mut cleaner = crate::log_clean::Cleaner::default();
    lines
        .iter()
        .map(|(at, line)| format!("{} {}", before(*at, now), cleaner.line(line)))
        .collect()
}

/// `-1:02:03.4`: hours, minutes, seconds.
fn before(at: SystemTime, now: SystemTime) -> String {
    let tenths = now.duration_since(at).unwrap_or_default().as_millis() / 100;
    let secs = tenths / 10;
    format!("-{}:{:02}:{:02}.{}", secs / 3600, secs / 60 % 60, secs % 60, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_do_not_name_keys_or_addresses() {
        let key = "02f229f167ac2337144dbeba4392a6300c8fe97fb061efdb4f81ec9f29dec76936";
        assert_eq!(
            shorten_keys(&format!("dial ed25519:{key} call=0123456789abcdef")),
            "dial ed25519:02f229f1… call=0123456789abcdef"
        );
        assert_eq!(
            hide_addresses("to 203.0.113.7:4433, [2001:db8::7]:4433 and 192.168.1.4."),
            "to <address>, [<address>]:4433 and <address>."
        );
        assert_eq!(hide_addresses("dial 2001:db8:1:2:3:4:5:6:4433 peer"), "dial <address> peer");
        let kept = "at 12:30:45 v1.2.3 on 127.0.0.1:8765, 3 éa";
        assert_eq!(hide_addresses(kept), kept);
    }

    #[test]
    fn a_released_app_tells_the_system_nothing_private() {
        let line = "dial 02f229f1… at 203.0.113.7:4433, not read: /home/anna/x.txt";
        assert_eq!(for_the_system(line, true), "dial #1 at <address>, not read: <path>");
        assert_eq!(for_the_system(line, false), line);
    }

    #[test]
    fn remember_line_truncates_pathological_messages() {
        let huge = "x ".repeat(LOG_LINE_MAX_CHARS);
        remember_line("info", "test", &huge);
        let lines = recent_lines(SystemTime::now());
        let hit = lines
            .iter()
            .find(|l| l.contains("[info] test:"))
            .expect("line stored");
        // The time stands in front of what was kept.
        let kept = &hit[hit.find('[').unwrap()..];
        assert!(kept.chars().count() <= LOG_LINE_MAX_CHARS + 1);
        assert!(hit.ends_with('…'));
    }
}
