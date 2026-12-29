//! Native Win32 countdown dialog for the refresh trial — the unkillable
//! confirmation UX.
//!
//! Why this exists: the round-30 incident proved that the toolkit's egui
//! surface cannot survive the display operations it initiates — the Intel
//! GL driver inside the process dies (twice measured: access violation in
//! igxelpicd64.dll worker threads), leaving a frozen shell that cannot
//! render the one dialog the user must answer within 15 seconds. This
//! dialog uses nothing but user32 and GDI — the same machinery the Windows
//! shell itself is built on, which demonstrably survives mode switches and
//! adapter restarts because the desktop never disappears either.
//!
//! The dialog is deliberately plain: system colors, stock controls, the
//! visual language of Windows' own "Keep these display settings?" prompt.
//! Familiar and trustworthy beats branded and fragile here.

/// What the user (or the clock) decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardChoice {
    /// Keep the experimental rate for this session only.
    KeepSession,
    /// Keep the experimental rate and pin it for Toolkit startup restore.
    KeepStartup,
    /// Revert to the stock rate now — explicit button or window close.
    Revert,
    /// Nobody answered in time — the deadline itself reverts.
    Timeout,
}

/// Localized strings the dialog needs — passed in rather than looked up
/// so this module stays independent of the i18n machinery's shape.
pub struct GuardStrings {
    pub title: String,
    pub question: String,
    /// Countdown template with `{n}` replaced by whole seconds remaining.
    pub countdown: String,
    pub keep_session: String,
    pub keep_startup: String,
    pub revert: String,
}

#[cfg(windows)]
mod imp {
    use super::{GuardChoice, GuardStrings};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::core::{BOOL, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, DeleteObject, HBRUSH, HGDIOBJ, CLIP_DEFAULT_PRECIS, COLOR_WINDOW,
        DEFAULT_CHARSET, DEFAULT_QUALITY, OUT_DEFAULT_PRECIS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
        GetMessageW, GetSystemMetrics, PostQuitMessage, RegisterClassW, SendMessageW,
        SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
        TranslateMessage, HMENU, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER, SW_SHOW,
        WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WM_TIMER, WNDCLASSW,
        WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU,
        WS_TABSTOP, WS_VISIBLE,
    };

    /// One dialog ever runs per guard process, so the window procedure can
    /// share state through statics instead of GWLP_USERDATA plumbing.
    static CHOICE: Mutex<Option<GuardChoice>> = Mutex::new(None);
    static DEADLINE: Mutex<Option<Instant>> = Mutex::new(None);
    static COUNTDOWN_HWND: Mutex<isize> = Mutex::new(0);
    static COUNTDOWN_TPL: Mutex<String> = Mutex::new(String::new());

    const ID_KEEP_SESSION: usize = 100;
    const ID_KEEP_STARTUP: usize = 101;
    const ID_REVERT: usize = 102;
    const TIMER_ID: usize = 1;

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn decide(choice: GuardChoice) {
        if let Ok(mut c) = CHOICE.lock() {
            if c.is_none() {
                *c = Some(choice);
            }
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TIMER => {
                let remaining = DEADLINE
                    .lock()
                    .ok()
                    .and_then(|d| *d)
                    .map(|x| x.saturating_duration_since(Instant::now()))
                    .unwrap_or_default();
                if remaining.is_zero() {
                    decide(GuardChoice::Timeout);
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
                let secs = (remaining.as_millis() as u64 + 999) / 1000;
                if let (Ok(raw), Ok(tpl)) = (COUNTDOWN_HWND.lock(), COUNTDOWN_TPL.lock()) {
                    if *raw != 0 {
                        let text = wide(&tpl.replace("{n}", &secs.to_string()));
                        let ctl = HWND(*raw as *mut core::ffi::c_void);
                        let _ = SetWindowTextW(ctl, PCWSTR(text.as_ptr()));
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                let choice = match id {
                    x if x == ID_KEEP_SESSION => Some(GuardChoice::KeepSession),
                    x if x == ID_KEEP_STARTUP => Some(GuardChoice::KeepStartup),
                    x if x == ID_REVERT => Some(GuardChoice::Revert),
                    _ => None,
                };
                if let Some(ch) = choice {
                    decide(ch);
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CLOSE => {
                // Closing the window is never a confirmation — a dialog
                // that disappears unanswered must take the safe branch.
                decide(GuardChoice::Revert);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe extern "system" fn apply_font_proc(child: HWND, font: LPARAM) -> BOOL {
        let _ = SendMessageW(
            child,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        BOOL(1)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_control(
        parent: HWND,
        class: &str,
        text: &[u16],
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        hinstance: HINSTANCE,
    ) -> HWND {
        let class_w = wide(class);
        let style = if class == "BUTTON" {
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
        } else {
            WS_CHILD | WS_VISIBLE
        };
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR(text.as_ptr()),
                style,
                x,
                y,
                w,
                h,
                Some(parent),
                if id == 0 {
                    None
                } else {
                    Some(HMENU(id as *mut core::ffi::c_void))
                },
                Some(hinstance),
                None,
            )
            .unwrap_or_default()
        }
    }

    /// Show the countdown dialog and return the user's (or the clock's)
    /// choice. Never returns before either a click or the full timeout —
    /// the trial contract needs a definite answer either way.
    pub fn run_countdown_dialog(timeout: Duration, strings: &GuardStrings) -> GuardChoice {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        }
        if let Ok(mut d) = DEADLINE.lock() {
            *d = Some(Instant::now() + timeout);
        }
        if let Ok(mut t) = COUNTDOWN_TPL.lock() {
            *t = strings.countdown.clone();
        }

        let class_name = wide("MiniBookToolkitGuardWindow");
        let hmodule = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let hinstance = HINSTANCE(hmodule.0);
        // System color brush: COLOR_WINDOW + 1, the documented encoding of
        // a SYS_COLOR_INDEX as an HBRUSH.
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut core::ffi::c_void),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }

        // Fixed-size dialog centred on the primary display — the trial only
        // ever runs with the internal panel as the active topology, so the
        // primary display is the panel the user is judging. The base size is
        // a 96-DPI design size scaled below: the font is DPI-scaled, so the
        // geometry must scale with it or text outgrows its controls exactly
        // proportional to the panel's display scaling (measured clipped at
        // 175% in the round-30 probe).
        let (screen_w, screen_h) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let x = ((screen_w - 580) / 2).max(0);
        let y = ((screen_h - 200) / 3).max(0);
        let title = wide(&strings.title);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
                x,
                y,
                580,
                200,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .unwrap_or_default();
        if hwnd.0.is_null() {
            // The safe fallback for a dialog that cannot exist is the same
            // as the user never answering: the deadline reverts.
            return GuardChoice::Timeout;
        }

        // Resize the just-created window to the DPI-scaled design size
        // before any control exists. GetSystemMetrics is physical pixels
        // under SYSTEM_AWARE, so the centering is in the same unit space.
        let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
        let scale = move |v: i32| v * dpi / 96;
        let width = scale(580);
        let height = scale(200);
        let x = ((screen_w - width) / 2).max(0);
        let y = ((screen_h - height) / 3).max(0);
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, width, height, SWP_NOZORDER);
        }
        // Segoe UI scaled to the window's DPI — sharp text on the panel's
        // 175% scaling instead of the bitmap stock font. Failure is not
        // fatal: controls then render with their default font.
        let facename = wide("Segoe UI");
        let font = unsafe {
            CreateFontW(
                -((11 * dpi) / 72),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                DEFAULT_QUALITY,
                0,
                PCWSTR(facename.as_ptr()),
            )
        };

        let margin = scale(16);
        let ctl_width = width - margin * 2 - scale(16);
        // Question text (two lines tall), countdown line, then the buttons.
        let question = wide(&strings.question);
        create_control(
            hwnd,
            "STATIC",
            &question,
            margin,
            scale(14),
            ctl_width,
            scale(42),
            0,
            hinstance,
        );
        let initial = wide(
            &strings
                .countdown
                .replace("{n}", &timeout.as_secs().to_string()),
        );
        let countdown_ctl = create_control(
            hwnd,
            "STATIC",
            &initial,
            margin,
            scale(62),
            ctl_width,
            scale(22),
            0,
            hinstance,
        );
        if let Ok(mut slot) = COUNTDOWN_HWND.lock() {
            *slot = countdown_ctl.0 as isize;
        }

        let bw = (ctl_width - scale(16)) / 3;
        let gap = scale(8);
        let btn_y = scale(100);
        let btn_h = scale(34);
        let keep_s = wide(&strings.keep_session);
        let keep_st = wide(&strings.keep_startup);
        let revert = wide(&strings.revert);
        create_control(
            hwnd,
            "BUTTON",
            &keep_s,
            margin,
            btn_y,
            bw,
            btn_h,
            ID_KEEP_SESSION,
            hinstance,
        );
        create_control(
            hwnd,
            "BUTTON",
            &keep_st,
            margin + bw + gap,
            btn_y,
            bw,
            btn_h,
            ID_KEEP_STARTUP,
            hinstance,
        );
        create_control(
            hwnd,
            "BUTTON",
            &revert,
            margin + (bw + gap) * 2,
            btn_y,
            bw,
            btn_h,
            ID_REVERT,
            hinstance,
        );

        // One font pass over all controls now that everything exists.
        if !font.0.is_null() {
            unsafe {
                let _ =
                    EnumChildWindows(Some(hwnd), Some(apply_font_proc), LPARAM(font.0 as isize));
            }
        }

        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_ID, 200, None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
            if !font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }

        CHOICE
            .lock()
            .ok()
            .and_then(|c| *c)
            .unwrap_or(GuardChoice::Timeout)
    }
}

#[cfg(windows)]
pub use imp::run_countdown_dialog;

/// Non-Windows fallback: the display feature is Windows-only, so the
/// dialog can never be needed — answer with the safe branch.
#[cfg(not(windows))]
pub fn run_countdown_dialog(
    _timeout: std::time::Duration,
    _strings: &GuardStrings,
) -> GuardChoice {
    GuardChoice::Timeout
}
