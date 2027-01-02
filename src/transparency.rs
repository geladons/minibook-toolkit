//! Windows transparent-window presentation setup.
//!
//! Transparent winit/egui windows can sit above a legacy GDI redirection
//! bitmap. Windows initializes that backing surface white, which is one of
//! the ways a transparent application can turn into an opaque white sheet
//! after compositor or driver trouble. winit does not expose
//! `WS_EX_NOREDIRECTIONBITMAP` through eframe viewport creation, but it does
//! call `DwmEnableBlurBehindWindow` for transparent windows. On such windows
//! a black class background brush is treated as transparent by DWM.
//!
//! This module deliberately contains only that small presentation-local
//! hardening. A full wgpu/DX12 migration was validated and rejected: on the
//! MiniBook it cost disproportionate private/GPU memory and CPU, while a real
//! display-adapter restart still destroyed the wgpu device and panicked the
//! process. The mature glow renderer therefore remains the production path.

/// Make the GDI redirection bitmap behind transparent windows harmless by
/// replacing the shared window-class background brush with the stock black
/// brush. Returns false when the root HWND cannot be obtained; rendering can
/// still continue, but transparent regions may show the underlying white
/// redirection bitmap on affected Windows versions.
#[cfg(windows)]
pub fn prepare_transparent_window_class(cc: &eframe::CreationContext<'_>) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH};
    use windows::Win32::UI::WindowsAndMessaging::{SetClassLongPtrW, GCLP_HBRBACKGROUND};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Some(window) = cc.winit_window() else {
        crate::logging::log_line("transparent-window setup: root winit window unavailable");
        return false;
    };
    let Ok(handle) = window.window_handle() else {
        crate::logging::log_line("transparent-window setup: root window handle unavailable");
        return false;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        crate::logging::log_line("transparent-window setup: root handle is not Win32");
        return false;
    };

    unsafe {
        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        let brush = GetStockObject(BLACK_BRUSH);
        let previous = SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush.0 as isize);
        crate::logging::log_line(&format!(
            "transparent-window setup: black class brush applied (previous=0x{previous:x})"
        ));
    }
    true
}
