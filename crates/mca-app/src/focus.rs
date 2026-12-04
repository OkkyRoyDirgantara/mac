//! Brings windows to the front. GPUI's `activate_window` alone is not always enough on
//! Windows (foreground lock rules), so the HWND is restored + `SetForegroundWindow`.

use gpui_kit::Window;

#[cfg(windows)]
pub fn bring_to_front(window: &mut Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    window.activate_window();
    let Ok(handle) = HasWindowHandle::window_handle(&*window) else {
        return;
    };
    if let RawWindowHandle::Win32(h) = handle.as_raw() {
        let hwnd = HWND(h.hwnd.get() as *mut core::ffi::c_void);
        // SAFETY: the HWND belongs to a live GPUI window (borrowed from `window`).
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
pub fn bring_to_front(window: &mut Window) {
    window.activate_window();
}

/// The second instance allows the first instance to take the foreground before
/// sending `Show` over IPC.
#[cfg(windows)]
pub fn allow_other_process_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: a Win32 call without pointers.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

#[cfg(not(windows))]
pub fn allow_other_process_foreground() {}
