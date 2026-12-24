//! Resolve Tor SOCKS5 for the alternate reachability path.

use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use crate::p2p::native_log;

struct SpawnedTor {
    _child: Child,
    _socks: SocketAddr,
}

static SPAWNED_TOR: Mutex<Option<SpawnedTor>> = Mutex::new(None);
static RESOLVED_SOCKS: Mutex<Option<SocketAddr>> = Mutex::new(None);
/// One resolver at a time: concurrent delivery / bridge / coord failures must not each spawn a Tor.
static RESOLVE_LOCK: Mutex<()> = Mutex::new(());

fn parse_socks_env() -> Option<SocketAddr> {
    let raw = std::env::var("GHALBOL_TOR_SOCKS").ok()?;
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    t.to_socket_addrs().ok()?.find(|_| true)
}

fn tcp_accepts(addr: SocketAddr, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

fn probe_default_socks_ports() -> Option<SocketAddr> {
    for port in [9050_u16, 9150] {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        if tcp_accepts(addr, Duration::from_millis(400)) {
            return Some(addr);
        }
    }
    None
}

fn pick_free_local_socks_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    drop(listener);
    Ok(port)
}

fn tor_binary_path() -> Option<String> {
    std::env::var("GHALBOL_TOR_BINARY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| sibling_binary(tor_binary_names()))
        .or_else(which_tor_on_path)
}

fn webtunnel_client_path() -> Option<String> {
    std::env::var("GHALBOL_WEBTUNNEL_CLIENT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| sibling_binary(webtunnel_binary_names()))
}

fn webtunnel_bridge_line() -> Option<String> {
    if let Ok(raw) = std::env::var("GHALBOL_WEBTUNNEL_BRIDGE") {
        let t = raw.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let dir = exe.parent()?;
    for candidate in [
        dir.join("webtunnel.bridge"),
        dir.join("tor").join("webtunnel.bridge"),
    ] {
        if let Ok(text) = std::fs::read_to_string(&candidate) {
            let line = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#'))?;
            return Some(line.to_string());
        }
    }
    None
}

fn which_tor_on_path() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in tor_binary_names() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate.into_os_string().into_string().ok();
            }
        }
    }
    None
}

fn tor_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["tor.exe", "ghalbol-tor.exe", "tor"]
    }
    #[cfg(not(windows))]
    {
        &["tor", "ghalbol-tor"]
    }
}

fn webtunnel_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["webtunnel-client.exe", "webtunnel.exe", "webtunnel-client"]
    }
    #[cfg(not(windows))]
    {
        &["webtunnel-client", "webtunnel"]
    }
}

fn sibling_binary(names: &[&str]) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let dir = exe.parent()?;
    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate.into_os_string().into_string().ok();
        }
        let nested = dir.join("tor").join(name);
        if nested.is_file() {
            return nested.into_os_string().into_string().ok();
        }
    }
    None
}

/// A torrc plus the working directory Tor should run in (see `pt_exec_path`).
struct TorLaunch {
    /// Holds the torrc and Tor's data; removed when Tor does not start.
    dir: std::path::PathBuf,
    torrc_path: std::path::PathBuf,
    cwd: Option<std::path::PathBuf>,
}

/// Forward slashes: Tor reads `\` as an escape inside quoted values, and accepts `/` on
/// Windows too.
fn torrc_path_value(p: &std::path::Path) -> String {
    let s = p.display().to_string().replace('\\', "/");
    if s.chars().any(char::is_whitespace) {
        format!("\"{s}\"")
    } else {
        s
    }
}

/// `ClientTransportPlugin … exec <path>` splits on whitespace and has no quoting, and a
/// per-user Windows install lives under `…\Programs\Ghal Bol\`. When the path has a space,
/// run Tor from the plugin's folder and name the plugin relative to it.
fn pt_exec_path(client: &str) -> (String, Option<std::path::PathBuf>) {
    let path = std::path::Path::new(client);
    if !client.chars().any(char::is_whitespace) {
        return (client.replace('\\', "/"), None);
    }
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => (
            format!("./{}", name.to_string_lossy()),
            Some(dir.to_path_buf()),
        ),
        _ => (client.to_string(), None),
    }
}

fn write_temp_torrc(socks_port: u16) -> Result<TorLaunch, String> {
    let dir = create_private_temp_dir()?;
    let data_dir = dir.join("data");
    std::fs::create_dir(&data_dir).map_err(|e| e.to_string())?;
    // Own DataDirectory: never share (or lock out) a system Tor's ~/.tor.
    // __OwningControllerProcess: Tor exits when this app exits — no orphaned Tor.
    let mut torrc = format!(
        "SocksPort 127.0.0.1:{socks_port}\nClientOnly 1\nLog notice stderr\nDataDirectory {}\n__OwningControllerProcess {}\n",
        torrc_path_value(&data_dir),
        std::process::id()
    );
    let mut cwd = None;
    if let (Some(client), Some(mut bridge_line)) =
        (webtunnel_client_path(), webtunnel_bridge_line())
    {
        let client = client.trim();
        if client.is_empty() || bridge_line.is_empty() {
            return Err("WebTunnel client or bridge is empty".into());
        }
        if let Some(rest) = bridge_line.strip_prefix("Bridge ") {
            bridge_line = rest.to_string();
        }
        let (exec, exec_cwd) = pt_exec_path(client);
        cwd = exec_cwd;
        // Without `UseBridges 1` Tor ignores the Bridge line and dials public relays
        // directly — exactly what a censor blocks.
        torrc.push_str("UseBridges 1\n");
        torrc.push_str(&format!("ClientTransportPlugin webtunnel exec {exec}\n"));
        torrc.push_str(&format!("Bridge {bridge_line}\n"));
        native_log::info(
            "reachability",
            "tor spawn: WebTunnel client + bridge configured".to_string(),
        );
    }
    let torrc_path = dir.join("torrc");
    std::fs::write(&torrc_path, &torrc).map_err(|e| e.to_string())?;
    Ok(TorLaunch {
        dir,
        torrc_path,
        cwd,
    })
}

/// New folder in the system's temporary folder that only this user can open. The name cannot be
/// guessed and creating it fails if it exists, so another user of the computer cannot prepare it.
fn create_private_temp_dir() -> Result<std::path::PathBuf, String> {
    use rand_core::{OsRng, RngCore};
    let dir = std::env::temp_dir().join(format!(
        "ghalbol-tor-{:016x}{:016x}",
        OsRng.next_u64(),
        OsRng.next_u64()
    ));
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut private = builder;
        private.mode(0o700);
        private
    };
    builder.create(&dir).map_err(|e| format!("tor folder: {e}"))?;
    Ok(dir)
}

fn spawn_tor_subprocess(socks_port: u16) -> Result<SocketAddr, String> {
    let tor_bin = tor_binary_path().ok_or_else(|| {
        "no Tor SOCKS at 127.0.0.1:9050/9150 and no tor binary (set GHALBOL_TOR_SOCKS or GHALBOL_TOR_BINARY)"
            .to_string()
    })?;
    let launch = write_temp_torrc(socks_port)?;
    let started = run_tor(&tor_bin, &launch, socks_port);
    if started.is_err() {
        let _ = std::fs::remove_dir_all(&launch.dir);
    }
    started
}

fn run_tor(tor_bin: &str, launch: &TorLaunch, socks_port: u16) -> Result<SocketAddr, String> {
    let mut cmd = Command::new(tor_bin);
    cmd.arg("-f")
        .arg(&launch.torrc_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(dir) = &launch.cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        // GUI app: do not flash a console window for tor.exe.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("tor spawn failed ({tor_bin}): {e}"))?;
    // Tor logs to stderr for its whole life. Drain it on a thread: an undrained pipe fills
    // (~64 KiB) and Tor then blocks on its next log write. Keep the tail for early-exit errors.
    let tail = std::sync::Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = child.stderr.take() {
        let tail = std::sync::Arc::clone(&tail);
        let _ = std::thread::Builder::new()
            .name("ghalbol-tor-log".into())
            .spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                    native_log::debug("tor", line.clone());
                    if let Ok(mut t) = tail.lock() {
                        if t.len() > 4096 {
                            t.clear();
                        }
                        t.push_str(&line);
                        t.push('\n');
                    }
                }
            });
    }
    let socks = SocketAddr::from(([127, 0, 0, 1], socks_port));
    for _ in 0..40 {
        if tcp_accepts(socks, Duration::from_millis(250)) {
            native_log::info("reachability", format!("tor SOCKS listening on {socks}"));
            let mut slot = SPAWNED_TOR.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(SpawnedTor {
                _child: child,
                _socks: socks,
            });
            return Ok(socks);
        }
        if let Ok(Some(status)) = child.try_wait() {
            std::thread::sleep(Duration::from_millis(100));
            let err = tail.lock().map(|t| t.clone()).unwrap_or_default();
            return Err(format!("tor exited early ({status}): {}", err.trim()));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("tor SOCKS did not open in time".into())
}

/// Resolve a SOCKS5 address for alternate-path dials (cached while it still accepts).
pub fn ensure_alternate_socks() -> Result<SocketAddr, String> {
    let _one = RESOLVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cached = *RESOLVED_SOCKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(addr) = cached {
        // Orbot / Tor Browser can be closed under us: re-resolve instead of dialing a dead port.
        if tcp_accepts(addr, Duration::from_millis(400)) {
            return Ok(addr);
        }
        native_log::info("reachability", format!("cached SOCKS {addr} no longer accepts"));
        *RESOLVED_SOCKS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    if let Some(addr) = parse_socks_env() {
        native_log::info("reachability", format!("using GHALBOL_TOR_SOCKS={addr}"));
        cache_socks(addr);
        return Ok(addr);
    }
    if let Some(addr) = probe_default_socks_ports() {
        native_log::info("reachability", format!("using system Tor SOCKS at {addr}"));
        cache_socks(addr);
        return Ok(addr);
    }
    let port = pick_free_local_socks_port()?;
    let addr = spawn_tor_subprocess(port)?;
    cache_socks(addr);
    Ok(addr)
}

fn cache_socks(addr: SocketAddr) {
    *RESOLVED_SOCKS.lock().unwrap_or_else(|e| e.into_inner()) = Some(addr);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_socks_env_empty_is_none() {
        // env may be unset; just ensure helper does not panic on bad shapes.
        let _ = parse_socks_env();
    }

    #[test]
    fn tor_binary_names_are_nonempty() {
        assert!(!tor_binary_names().is_empty());
        assert!(!webtunnel_binary_names().is_empty());
    }

    #[test]
    fn sibling_lookup_does_not_panic() {
        let _ = sibling_binary(tor_binary_names());
        let _ = webtunnel_bridge_line();
        let _ = webtunnel_client_path();
        let _ = tor_binary_path();
    }

    #[test]
    fn tor_folder_is_new_and_private() {
        let a = create_private_temp_dir().unwrap();
        let b = create_private_temp_dir().unwrap();
        assert_ne!(a, b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&a).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        for dir in [a, b] {
            std::fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn pt_exec_path_avoids_spaces() {
        let (exec, cwd) = pt_exec_path("/opt/ghalbol/webtunnel-client");
        assert_eq!(exec, "/opt/ghalbol/webtunnel-client");
        assert!(cwd.is_none());
        let (exec, cwd) = pt_exec_path("/home/a b/Ghal Bol/webtunnel-client");
        assert_eq!(exec, "./webtunnel-client");
        assert_eq!(cwd.unwrap(), std::path::PathBuf::from("/home/a b/Ghal Bol"));
    }

    #[test]
    fn torrc_paths_are_quoted_when_needed() {
        assert_eq!(torrc_path_value(std::path::Path::new("/tmp/x")), "/tmp/x");
        assert_eq!(
            torrc_path_value(std::path::Path::new("/tmp/a b")),
            "\"/tmp/a b\""
        );
    }
}
