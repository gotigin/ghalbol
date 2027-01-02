//! The app's window on Windows, from outside the user interface.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
};
use windows::core::BOOL;

/// In front and focused, also when it was minimized. Windows allows it to a program that the
/// person has just used, or that such a program passed it on to.
pub(crate) fn raise() {
    let Some(window) = main_window() else { return };
    // SAFETY: plain calls; a window that is gone by now makes them fail.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

pub(crate) fn main_window() -> Option<HWND> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        let mut process = 0;
        // SAFETY: `found` is the `HWND` below, alive during the enumeration.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            // Menus and question boxes belong to the main window. A development build has a
            // console too.
            let main = process == GetCurrentProcessId()
                && window != GetConsoleWindow()
                && IsWindowVisible(window).as_bool()
                && GetWindow(window, GW_OWNER).is_err();
            if main {
                *(found.0 as *mut HWND) = window;
            }
            (!main).into()
        }
    }
    let mut found = HWND::default();
    // SAFETY: the callback runs only during this call. It reports the early stop as an error.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
    (!found.is_invalid()).then_some(found)
}
