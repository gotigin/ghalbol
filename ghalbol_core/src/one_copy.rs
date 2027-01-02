//! One running copy per account folder. The menu entry, an invitation link or the start at login
//! begins a second one: it hands over what it was started with to the first, and ends.
//!
//! Two copies would answer the same mailbox and write the same files.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A closing copy still holds its place for a moment. The new one waits for it this long.
const WAIT_FOR_CLOSING: Duration = Duration::from_secs(10);
const TRY_AGAIN: Duration = Duration::from_millis(100);
/// Longer than any link and token.
const MAX_BYTES: usize = 16 * 1024;
const TAKEN: &[u8] = b"ok";

static CLOSING: AtomicBool = AtomicBool::new(false);
static LINK: Mutex<Option<String>> = Mutex::new(None);

/// What the second copy tells the first.
#[derive(Debug, Default, PartialEq)]
struct Handover {
    /// The desktop's permission to come to the front (Linux). Empty when there is none.
    token: String,
    /// The invitation link that was opened. Empty when the app itself was.
    link: String,
}

impl Handover {
    fn to_bytes(&self) -> Vec<u8> {
        let line = |s: &str| s.replace(['\n', '\r'], "");
        format!("{}\n{}\n", line(&self.token), line(&self.link)).into_bytes()
    }

    /// `None` until both lines are complete.
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut lines = bytes.split_inclusive(|b| *b == b'\n').filter(|l| l.ends_with(b"\n"));
        let mut next = || {
            let line = lines.next()?;
            String::from_utf8(line[..line.len() - 1].to_vec()).ok()
        };
        Some(Self { token: next()?, link: next()? })
    }
}

/// True for the first copy, which now takes what later ones hand over. False: another copy has
/// taken `link`, and this one must end.
pub(crate) fn is_first(app_namespace: &str, link: Option<&str>) -> bool {
    let Some(place) = place_name(app_namespace) else {
        return true;
    };
    let handover = Handover {
        token: imp::raise_token(),
        link: link.unwrap_or_default().trim().to_string(),
    };
    let end = Instant::now() + WAIT_FOR_CLOSING;
    loop {
        match imp::take_place(&place, taken_over) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                crate::flow_log::warn("start", format!("cannot look for a running copy: {e}"));
                return true;
            }
        }
        if imp::hand_over(&place, &handover.to_bytes()).is_ok_and(|answer| answer == TAKEN) {
            return false;
        }
        if Instant::now() >= end {
            crate::flow_log::warn("start", "another copy is running and does not answer".to_string());
            return false;
        }
        std::thread::sleep(TRY_AGAIN);
    }
}

/// The app is closing: a copy started now waits for its end and then runs itself.
pub(crate) fn closing() {
    CLOSING.store(true, Ordering::Release);
}

/// The link that a later copy was started with, once.
pub(crate) fn take_link() -> Option<String> {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// macOS gives a link to the running copy itself, or starts the app and then does.
#[cfg(target_os = "macos")]
pub(crate) fn link_opened(link: String) {
    taken_over(Handover { token: String::new(), link: link.trim().to_string() });
}

/// Reads one handover and says whether it was taken.
fn answer(mut client: impl std::io::Read + std::io::Write, taken: fn(Handover) -> bool) {
    let mut bytes = Vec::new();
    let mut part = [0u8; 1024];
    let handover = loop {
        match client.read(&mut part) {
            Ok(n) if n > 0 && bytes.len() + n <= MAX_BYTES => bytes.extend_from_slice(&part[..n]),
            _ => return,
        }
        if let Some(handover) = Handover::from_bytes(&bytes) {
            break handover;
        }
    };
    if taken(handover) {
        let _ = client.write_all(TAKEN).and_then(|()| client.flush());
    }
}

fn taken_over(handover: Handover) -> bool {
    if CLOSING.load(Ordering::Acquire) {
        return false;
    }
    let what = if handover.link.is_empty() { "the window" } else { "an invitation" };
    crate::flow_log::info("start", format!("started again, for {what}"));
    if !handover.link.is_empty() {
        *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(handover.link);
    }
    crate::desktop_wake::raise_window(handover.token);
    true
}

/// The same for every copy that uses the same account folder, and only for those.
fn place_name(app_namespace: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let folder = crate::storage::namespace_data_dir(&crate::host::cfg(app_namespace)).ok()?;
    let hash = Sha256::digest(folder.to_string_lossy().as_bytes());
    Some(format!("ghalbol-{}", hex::encode(&hash[..12])))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use super::{Handover, answer};
    use fs4::fs_std::FileExt;
    use std::io::{self, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::Duration;

    const CLIENT_LIMIT: Duration = Duration::from_secs(2);

    /// Private to this person, and emptied when they log out.
    #[cfg(target_os = "linux")]
    fn file(place: &str, ending: &str) -> io::Result<PathBuf> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|dir| !dir.is_empty())
            .ok_or_else(|| io::Error::other("no XDG_RUNTIME_DIR"))?;
        let dir = PathBuf::from(dir).join("ghalbol");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(format!("{place}.{ending}")))
    }

    /// Private to this person, in the app's own container too. The path of a socket has room for
    /// 103 bytes, and that folder takes about 50.
    #[cfg(target_os = "macos")]
    fn file(place: &str, ending: &str) -> io::Result<PathBuf> {
        let name = place.get(..20).unwrap_or(place);
        Ok(std::env::temp_dir().join(format!("{name}.{ending}")))
    }

    /// The lock decides, because the system frees it however the app ends. A socket stays behind.
    pub(super) fn take_place(place: &str, taken: fn(Handover) -> bool) -> io::Result<bool> {
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(file(place, "lock")?)?;
        if !lock.try_lock_exclusive()? {
            return Ok(false);
        }
        let socket = file(place, "socket")?;
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)?;
        std::thread::spawn(move || {
            // Held as long as the app runs.
            let _lock = lock;
            for client in listener.incoming() {
                let Ok(client) = client else {
                    std::thread::sleep(super::TRY_AGAIN);
                    continue;
                };
                let _ = client.set_read_timeout(Some(CLIENT_LIMIT));
                let _ = client.set_write_timeout(Some(CLIENT_LIMIT));
                answer(client, taken);
            }
        });
        Ok(true)
    }

    pub(super) fn hand_over(place: &str, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let mut stream = UnixStream::connect(file(place, "socket")?)?;
        stream.set_read_timeout(Some(CLIENT_LIMIT))?;
        stream.write_all(bytes)?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer)?;
        Ok(answer)
    }

    /// The menu gives a started program the permission to come to the front.
    pub(super) fn raise_token() -> String {
        ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|token| !token.is_empty()))
            .unwrap_or_default()
    }
}

#[cfg(windows)]
mod imp {
    use super::{Handover, answer};
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    use windows::core::{HSTRING, w};

    fn path(place: &str) -> String {
        format!(r"\\.\pipe\{place}")
    }

    /// Whoever is logged in here may knock, also when the running copy was started by the
    /// installer with more rights. Nobody over the network.
    fn pipe(place: &str, first: bool) -> windows::core::Result<File> {
        let mut rights = PSECURITY_DESCRIPTOR::default();
        let open = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
        // SAFETY: the strings and the attributes outlive the calls; the descriptor is freed once,
        // after the pipe has copied it; the new handle belongs to the returned `File` alone.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;GRGW;;;IU)"),
                SDDL_REVISION_1,
                &mut rights,
                None,
            )?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: rights.0,
                bInheritHandle: false.into(),
            };
            let handle = CreateNamedPipeW(
                &HSTRING::from(path(place)),
                PIPE_ACCESS_DUPLEX | open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                1024,
                1024,
                0,
                Some(&attributes),
            );
            let failed = handle.is_invalid().then(windows::core::Error::from_thread);
            LocalFree(Some(HLOCAL(rights.0)));
            match failed {
                Some(e) => Err(e),
                None => Ok(File::from_raw_handle(handle.0)),
            }
        }
    }

    /// The first pipe of this name decides. The system removes it however the app ends.
    pub(super) fn take_place(place: &str, taken: fn(Handover) -> bool) -> io::Result<bool> {
        let mut waiting = match pipe(place, true) {
            Ok(pipe) => pipe,
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => return Ok(false),
            Err(e) => return Err(io::Error::other(e)),
        };
        let place = place.to_string();
        std::thread::spawn(move || {
            loop {
                // SAFETY: the handle is open as long as `waiting`.
                let come = unsafe { ConnectNamedPipe(HANDLE(waiting.as_raw_handle()), None) };
                let come = match come {
                    Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
                    Ok(()) => true,
                };
                // Made before the old one closes, so that the place is never free.
                let next = loop {
                    match pipe(&place, false) {
                        Ok(pipe) => break pipe,
                        Err(_) => std::thread::sleep(super::TRY_AGAIN),
                    }
                };
                let client = std::mem::replace(&mut waiting, next);
                if come {
                    // On its own: one that says nothing must not keep the others waiting.
                    std::thread::spawn(move || answer(client, taken));
                }
            }
        });
        Ok(true)
    }

    pub(super) fn hand_over(place: &str, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let opened = File::options().read(true).write(true).open(path(place));
        let mut pipe = match opened {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                std::thread::sleep(super::TRY_AGAIN);
                File::options().read(true).write(true).open(path(place))?
            }
            other => other?,
        };
        let mut server = 0;
        // SAFETY: the handle is open as long as `pipe`. The person started this copy, so it may
        // come to the front, and passes that on.
        unsafe {
            if GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut server).is_ok() {
                let _ = AllowSetForegroundWindow(server);
            }
        }
        pipe.write_all(bytes)?;
        let mut answer = vec![0; super::TAKEN.len()];
        pipe.read_exact(&mut answer)?;
        Ok(answer)
    }

    pub(super) fn raise_token() -> String {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handover_is_read_when_it_is_complete() {
        let sent = Handover { token: "t-1".into(), link: "ghalbol://connect/02ab?alias=Asha\n".into() };
        let bytes = sent.to_bytes();
        assert_eq!(Handover::from_bytes(&bytes[..bytes.len() - 1]), None);
        let read = Handover::from_bytes(&bytes).unwrap();
        assert_eq!((read.token.as_str(), read.link.as_str()), ("t-1", "ghalbol://connect/02ab?alias=Asha"));
        assert_eq!(Handover::from_bytes(&Handover::default().to_bytes()), Some(Handover::default()));
    }

    #[test]
    fn copies_with_other_folders_do_not_meet() {
        let one = place_name("com.ghalbol").unwrap();
        assert_eq!(one, place_name("com.ghalbol").unwrap());
        assert_ne!(one, place_name("com.ghalbol.debug").unwrap());
    }

    #[test]
    fn the_first_copy_takes_what_the_second_was_started_with() {
        static GOT: Mutex<Vec<Handover>> = Mutex::new(Vec::new());
        fn take(handover: Handover) -> bool {
            let closing = handover.link == "closing";
            GOT.lock().unwrap().push(handover);
            !closing
        }
        let place = format!("test-{}", std::process::id());
        // A machine without a login session has no private place for it.
        let Ok(first) = imp::take_place(&place, take) else { return };
        assert!(first);
        assert!(!imp::take_place(&place, take).unwrap());
        for _ in 0..3 {
            let handover = Handover { token: "t".into(), link: "ghalbol://connect/x".into() };
            assert_eq!(imp::hand_over(&place, &handover.to_bytes()).unwrap(), TAKEN);
        }
        let refused = Handover { token: String::new(), link: "closing".into() };
        assert!(!imp::hand_over(&place, &refused.to_bytes()).is_ok_and(|a| a == TAKEN));
        assert_eq!(GOT.lock().unwrap().len(), 4);
        assert!(!imp::take_place(&place, take).unwrap());
    }
}
