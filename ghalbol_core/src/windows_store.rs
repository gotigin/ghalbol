//! What the Microsoft Store knows about this copy of the app.

use windows::ApplicationModel::Package;
use windows::Services::Store::StoreContext;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::core::{Interface, Result};

/// The version the Store has ready for this person, if it is newer than this copy. Waits for the
/// Store. A copy that did not come as a Store package has none.
pub(crate) fn newer() -> Result<Option<String>> {
    if !crate::windows_notice::is_packaged() {
        return Ok(None);
    }
    // SAFETY: plain call on a thread of our own; that it was done before is no fault.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let store = StoreContext::GetDefault()?;
    // Without a window the Store refuses desktop apps, though it shows nothing here.
    if let Some(window) = crate::windows_window::main_window() {
        // SAFETY: the window belongs to this process.
        unsafe { store.cast::<IInitializeWithWindow>()?.Initialize(window)? };
    }
    let own = Package::Current()?.Id()?;
    for update in store.GetAppAndOptionalStorePackageUpdatesAsync()?.join()? {
        let id = update.Package()?.Id()?;
        if id.Name()? == own.Name()? {
            let v = id.Version()?;
            return Ok(Some(format!("{}.{}.{}", v.Major, v.Minor, v.Build)));
        }
    }
    Ok(None)
}
