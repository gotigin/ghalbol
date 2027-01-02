//! Getting the newer version from inside the app, after a tap on "Update" ([`crate::update_check`]
//! says whether there is one).
//!
//! Google Play and the Microsoft Store allow no other way than their own, so there the store
//! downloads and installs, started from here. The downloads for Linux and the Mac have no store:
//! [`crate::linux_update`] and [`crate::mac_update`] get the file, make sure that it is ours, and
//! install it. Apple's App Store cannot be started from an app, so there its page opens.
//!
//! The download runs beside everything else. Installing ends the app, so the app asks for it
//! ([`install`], [`restart`]) only after a tap and never during a call.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::update_check::Newer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// Nothing was started, or the person said no to the store.
    #[default]
    Offered,
    /// In hundredths of the whole, where that is known.
    Downloading(Option<u8>),
    /// All here; [`install`] is next.
    Ready,
    Installing,
    /// Installed; [`restart`] brings the new version.
    Restart,
    Failed,
}

struct State {
    stage: Stage,
    told: Option<fn()>,
}

static STATE: Mutex<State> = Mutex::new(State { stage: Stage::Offered, told: None });

pub fn stage() -> Stage {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).stage
}

/// `told` is called after every change, on any thread.
pub fn when_changed(told: fn()) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).told = Some(told);
}

pub(crate) fn set(stage: Stage) {
    let told = {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if state.stage == stage {
            return;
        }
        state.stage = stage;
        state.told
    };
    if let Some(told) = told {
        told();
    }
}

/// Takes the step unless another one is being taken.
fn step_to(next: Stage, from: &[Stage]) -> bool {
    {
        let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if !from.contains(&state.stage) {
            return false;
        }
    }
    set(next);
    true
}

/// Whether this copy can get a newer version from inside the app. Otherwise
/// [`crate::update_check::open_update`] shows where to get it.
pub fn is_possible() -> bool {
    imp::is_possible()
}

/// Whether the app may download without a tap, which the person can switch off. The stores have
/// their own switch for that.
pub fn has_switch() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos")) && is_possible()
}

/// Gets the newer version. The way goes on in [`stage`].
pub fn download(newer: &Newer) {
    if !step_to(Stage::Downloading(None), &[Stage::Offered, Stage::Failed]) {
        return;
    }
    let newer = newer.clone();
    in_background(move || imp::download(&newer));
}

/// A file that never comes whole is not fetched again every hour.
const TRIES_BY_ITSELF: usize = 3;
static FAILED_BY_ITSELF: AtomicUsize = AtomicUsize::new(0);

/// As [`download`], but without a tap: not where it would take long or cost much, and a failure
/// is no news to someone who did not ask: the button stays.
pub fn download_by_itself(newer: &Newer) {
    if !has_switch()
        || crate::reachability::tor_in_use().is_some()
        || FAILED_BY_ITSELF.load(Ordering::Relaxed) >= TRIES_BY_ITSELF
        || !step_to(Stage::Downloading(None), &[Stage::Offered])
    {
        return;
    }
    let newer = newer.clone();
    in_background(move || {
        imp::download(&newer).or_else(|e| {
            crate::flow_log::warn("update", e);
            FAILED_BY_ITSELF.fetch_add(1, Ordering::Relaxed);
            Ok(Stage::Offered)
        })
    });
}

/// Installs what was downloaded. May end the app, so not during a call.
pub fn install() {
    if step_to(Stage::Installing, &[Stage::Ready]) {
        in_background(imp::install);
    }
}

/// Starts the new version, which waits for the end of this one. The caller then closes the app.
pub fn restart() -> Result<(), String> {
    imp::restart()
}

/// Desktop, before the first window: puts a version in place that was downloaded earlier, and goes
/// on as that one.
pub fn finish_at_start(mine: &str) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    imp::finish_at_start(mine);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = mine;
}

fn in_background(step: impl FnOnce() -> Result<Stage, String> + Send + 'static) {
    let started = std::thread::Builder::new().name("ghalbol-update".into()).spawn(move || {
        set(step().unwrap_or_else(|e| {
            crate::flow_log::warn("update", e);
            Stage::Failed
        }));
    });
    if started.is_err() {
        set(Stage::Failed);
    }
}

/// Still here after that long: the store did not do it.
#[cfg(any(target_os = "android", target_os = "windows"))]
fn the_store_ends_the_app() -> Result<Stage, String> {
    std::thread::sleep(std::time::Duration::from_secs(120));
    Err("the store did not install the new version".into())
}

#[cfg(target_os = "linux")]
use crate::linux_update as imp;
#[cfg(target_os = "macos")]
use crate::mac_update as imp;

#[cfg(target_os = "windows")]
mod imp {
    use super::Stage;
    use crate::update_check::Newer;

    pub fn is_possible() -> bool {
        crate::windows_notice::is_packaged()
    }

    pub fn download(_newer: &Newer) -> Result<Stage, String> {
        // Otherwise only the Store's own page can do it.
        if !crate::windows_store::updates_silently() {
            crate::update_check::open_update()?;
            return Ok(Stage::Offered);
        }
        crate::windows_store::download().map_err(|e| format!("Microsoft Store: {e}"))?;
        Ok(Stage::Ready)
    }

    /// Windows ends the app and starts the new version.
    pub fn install() -> Result<Stage, String> {
        crate::windows_store::install().map_err(|e| format!("Microsoft Store: {e}"))?;
        super::the_store_ends_the_app()
    }

    pub fn restart() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::time::{Duration, Instant};

    use super::{Stage, set};
    use crate::incoming_call_android::{finish_play_update, from_play, play_update, start_play_update};
    use crate::update_check::Newer;

    const LOOK_AGAIN: Duration = Duration::from_secs(1);
    /// For the answer to Google Play's question, which the app does not hear of.
    const TO_ANSWER: Duration = Duration::from_secs(60);

    pub fn is_possible() -> bool {
        from_play().unwrap_or(false)
    }

    pub fn download(_newer: &Newer) -> Result<Stage, String> {
        set(Stage::Offered);
        if !start_play_update()? {
            crate::incoming_call_android::open_store()?;
            return Ok(Stage::Offered);
        }
        let mut quiet_since = Instant::now();
        loop {
            std::thread::sleep(LOOK_AGAIN);
            match play_update()? {
                Some(stage @ Stage::Downloading(_)) => {
                    quiet_since = Instant::now();
                    set(stage);
                }
                Some(stage) => return Ok(stage),
                None if quiet_since.elapsed() > TO_ANSWER => return Ok(Stage::Offered),
                None => {}
            }
        }
    }

    /// Google Play ends the app and starts the new version.
    pub fn install() -> Result<Stage, String> {
        finish_play_update()?;
        super::the_store_ends_the_app()
    }

    pub fn restart() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux", target_os = "macos")))]
mod imp {
    use super::Stage;
    use crate::update_check::Newer;

    pub fn is_possible() -> bool {
        false
    }

    pub fn download(_newer: &Newer) -> Result<Stage, String> {
        Ok(Stage::Offered)
    }

    pub fn install() -> Result<Stage, String> {
        Ok(Stage::Offered)
    }

    pub fn restart() -> Result<(), String> {
        Ok(())
    }
}
