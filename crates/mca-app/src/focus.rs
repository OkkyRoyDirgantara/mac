//! Membawa jendela ke depan. GPUI `activate_window` saja tidak selalu cukup di
//! Windows (aturan foreground lock), jadi HWND dipulihkan + `SetForegroundWindow`.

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
        // SAFETY: HWND milik jendela GPUI yang masih hidup (dipinjam dari `window`).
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

/// Instance kedua mengizinkan instance pertama mengambil foreground sebelum
/// mengirim `Show` lewat IPC.
#[cfg(windows)]
pub fn allow_other_process_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: panggilan Win32 tanpa pointer.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

#[cfg(not(windows))]
pub fn allow_other_process_foreground() {}
