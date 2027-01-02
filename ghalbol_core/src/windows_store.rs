//! What the Microsoft Store knows about this copy of the app, and its updates.

use windows::ApplicationModel::Package;
use windows::Foundation::Collections::IVectorView;
use windows::Services::Store::{StoreContext, StorePackageUpdate, StorePackageUpdateState};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Recovery::{
    RESTART_NO_CRASH, RESTART_NO_HANG, RESTART_NO_REBOOT, RegisterApplicationRestart,
};
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::core::{Error, Interface, Result};

/// The version the Store has ready for this person, if it is newer than this copy. Waits for the
/// Store. A copy that did not come as a Store package has none.
pub(crate) fn newer() -> Result<Option<String>> {
    if !crate::windows_notice::is_packaged() {
        return Ok(None);
    }
    let own = Package::Current()?.Id()?;
    for update in updates(&store()?)? {
        let id = update.Package()?.Id()?;
        if id.Name()? == own.Name()? {
            let v = id.Version()?;
            return Ok(Some(format!("{}.{}.{}", v.Major, v.Minor, v.Build)));
        }
    }
    Ok(None)
}

/// Whether the Store may update this copy without its own window: not when the person switched
/// automatic updates off there, and not on a connection that costs money.
pub(crate) fn updates_silently() -> bool {
    store().and_then(|s| s.CanSilentlyDownloadStorePackageUpdates()).unwrap_or(false)
}

/// Downloads the newer version and leaves it there. Waits for the end.
pub(crate) fn download() -> Result<()> {
    let store = store()?;
    let done = store.TrySilentDownloadStorePackageUpdatesAsync(&updates(&store)?)?.join()?;
    completed(done.OverallState()?)
}

/// Installs it. Windows ends the app for that and starts it again.
pub(crate) fn install() -> Result<()> {
    let store = store()?;
    let updates = updates(&store)?;
    // SAFETY: plain call; no arguments for the next start.
    unsafe { RegisterApplicationRestart(None, RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT)? };
    let done = store.TrySilentDownloadAndInstallStorePackageUpdatesAsync(&updates)?.join()?;
    completed(done.OverallState()?)
}

fn completed(state: StorePackageUpdateState) -> Result<()> {
    if state == StorePackageUpdateState::Completed {
        return Ok(());
    }
    Err(Error::new(E_FAIL, format!("state {}", state.0)))
}

fn updates(store: &StoreContext) -> Result<IVectorView<StorePackageUpdate>> {
    store.GetAppAndOptionalStorePackageUpdatesAsync()?.join()
}

fn store() -> Result<StoreContext> {
    // SAFETY: plain call on a thread of our own; that it was done before is no fault.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let store = StoreContext::GetDefault()?;
    // Without a window the Store refuses desktop apps, though it shows nothing here.
    if let Some(window) = crate::windows_window::main_window() {
        // SAFETY: the window belongs to this process.
        unsafe { store.cast::<IInitializeWithWindow>()?.Initialize(window)? };
    }
    Ok(store)
}
