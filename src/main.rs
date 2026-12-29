#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use minibook_toolkit::app::ToolkitApp;
use minibook_toolkit::backend::create_backend;
use minibook_toolkit::config::ConfigStore;
use minibook_toolkit::icon_render::render_mode_icon;
use minibook_toolkit::mode::Mode;
use minibook_toolkit::widget::WIDGET_SIZE;

fn main() -> eframe::Result<()> {
    // Panic capture before ANY branching: the short-lived worker processes
    // (elevated helpers, the refresh guard) are detached with null stdio,
    // so a panic inside them is just as invisible as one in the GUI. One
    // shared hook serves every flavor this binary can start as.
    minibook_toolkit::logging::install_panic_hook();
    // Elevated ThrottleStop companion helper. This branch intentionally runs
    // before config loading, logging setup, backend creation, tray registration
    // and eframe startup: the helper is a short-lived worker process, never a
    // second MiniBook Toolkit application instance.
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == minibook_toolkit::throttlestop::helper_cli_arg() {
        std::process::exit(minibook_toolkit::throttlestop::run_helper_cli(
            std::path::Path::new(&args[2]),
        ));
    }
    // Sleep remediation uses the same short-lived elevated-helper pattern:
    // closed operation in a job file, terminal result file, no app startup.
    if args.len() == 3 && args[1] == minibook_toolkit::sleepremediate::helper_cli_arg() {
        std::process::exit(minibook_toolkit::sleepremediate::run_helper_cli(
            std::path::Path::new(&args[2]),
        ));
    }
    // Refresh-trial watchdog: detached guard process that reverts an
    // experimental refresh rate unless the app confirms in time. Same
    // short-lived-worker shape as the elevated helpers — runs before any
    // GUI, tray or config machinery exists.
    if args.len() >= 2 && args[1] == minibook_toolkit::refreshguard::guard_cli_arg() {
        std::process::exit(minibook_toolkit::refreshguard::run_guard_cli(&args));
    }
    if args.len() == 3 && args[1] == minibook_toolkit::displayunlock::helper_cli_arg() {
        std::process::exit(minibook_toolkit::displayunlock::run_helper_cli(
            std::path::Path::new(&args[2]),
        ));
    }
    // Phoenix workers: the install/remove watcher that relaunches the app
    // after the elevated helper finishes, and the display-write worker that
    // performs recovery mode writes the GL process cannot survive. Same
    // short-lived detached shape as every worker above.
    if args.len() >= 2 && args[1] == minibook_toolkit::phoenix::watcher_cli_arg() {
        std::process::exit(minibook_toolkit::phoenix::run_watcher_cli(&args));
    }
    if args.len() >= 2 && args[1] == minibook_toolkit::phoenix::display_write_cli_arg() {
        std::process::exit(minibook_toolkit::phoenix::run_display_write_cli(&args));
    }

    // Validation-ceremony driver: write job + launch + poll in-process so
    // the elevated helper path resolves to this binary by construction.
    if args.len() >= 3 && args[1] == "--display-unlock-ceremony" {
        let op = match args[2].as_str() {
            "apply" => minibook_toolkit::displayunlock::OverrideOperation::Apply,
            "remove" => minibook_toolkit::displayunlock::OverrideOperation::Remove,
            _ => {
                eprintln!("usage: --display-unlock-ceremony apply factory | remove");
                std::process::exit(2);
            }
        };
        // Fail closed at the CLI boundary too: apply requires the literal
        // family "factory" — omitted, malformed or legacy family names are
        // rejected identically by the job writer and the elevated helper.
        // Remove accepts no family at all.
        let family_wire = match op {
            minibook_toolkit::displayunlock::OverrideOperation::Apply => {
                match args.get(3).map(String::as_str) {
                    Some("factory") => "factory".to_owned(),
                    other => {
                        eprintln!(
                            "apply requires the explicit family 'factory' (got '{}')",
                            other.unwrap_or("<omitted>")
                        );
                        std::process::exit(2);
                    }
                }
            }
            minibook_toolkit::displayunlock::OverrideOperation::Remove => {
                args.get(3).cloned().unwrap_or_else(|| "factory".to_owned())
            }
        };
        std::process::exit(minibook_toolkit::displayunlock::ceremony_cli(op, &family_wire));
    }

    // Single-instance gate. The phoenix design relaunches the application
    // after display operations, so a user double-click during the relaunch
    // window — or the watcher and a manual start racing — must collapse to
    // one instance rather than two competing toolkits. Validation safe mode
    // skips the gate entirely: validation instances run beside production
    // by design. The mutex handle is intentionally leaked — held until the
    // process dies, released by the kernel.
    #[cfg(windows)]
    if !minibook_toolkit::config::validation_safe_mode() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::CreateMutexW;
        let name: Vec<u16> = "MiniBookToolkit-SingleInstance-v1\0"
            .encode_utf16()
            .collect();
        unsafe {
            if let Ok(handle) = CreateMutexW(
                None,
                false,
                windows::core::PCWSTR(name.as_ptr()),
            ) {
                // ERROR_ALREADY_EXISTS (183): another instance holds it.
                if windows::Win32::Foundation::GetLastError().0 == 183 {
                    let _ = CloseHandle(handle);
                    std::process::exit(0);
                }
                // HANDLE in the windows crate has no Drop — simply never
                // closing it keeps the mutex held until process death.
            }
            // A mutex API failure fails open: the degraded old behavior of
            // possible double instances beats a toolkit that cannot start.
        }
    }

    // Round-11 rebrand migration is the very first filesystem touch of the
    // configuration directory: the wholesale move is only possible while
    // nothing (logging included) has created the new directory yet. The
    // outcome is logged once logging exists; ConfigStore::load re-runs the
    // migration defensively, which is a guaranteed no-op by idempotence.
    let migration = minibook_toolkit::migrate::migrate_legacy_config_dir();
    minibook_toolkit::logging::install_log_bridge();
    if !matches!(
        migration,
        minibook_toolkit::migrate::Migration::NotNeeded
    ) {
        minibook_toolkit::logging::log_line(&format!("rebrand migration: {migration}"));
    }
    #[cfg(windows)]
    minibook_toolkit::wintray::start_foreground_tracking();
    minibook_toolkit::logging::log_line("MiniBook Toolkit starting");

    let mut store = ConfigStore::load();
    // Validation safe mode is honored in every build flavor, not just
    // debug: the variable is explicit opt-in isolation, and validating the
    // release binary is precisely what the production-shaped flow needs.
    // Round-20 incident proving the point: a release dev instance launched
    // without isolation rewrote the production Run key to the dev path.
    let validation_safe_mode = minibook_toolkit::config::validation_safe_mode();
    if !validation_safe_mode {
        if store.config.autostart {
            if let Err(err) = minibook_toolkit::autostart::set_enabled(true) {
                minibook_toolkit::logging::log_line(&format!("autostart reconciliation failed: {err}"));
            }
        } else {
            // Autostart-off users never rewrite their Run value, so the legacy
            // pre-rebrand entry would survive forever without this sweep.
            minibook_toolkit::autostart::sweep_legacy_entry();
        }
    } else {
        minibook_toolkit::logging::log_line(
            "validation safe mode: autostart reconciliation and legacy sweep skipped",
        );
    }

    // Display-operation convergence: the phoenix design means trials and
    // install/remove operations complete while this process is dead, so
    // their outcomes land here at the next start. Consumed exactly once —
    // the files are single-use — and before the boot restore so a freshly
    // confirmed pin is honored in the same launch.
    if !validation_safe_mode {
        let mut converged = minibook_toolkit::refreshguard::converge_trial_outcomes(
            &mut store.config.display_unlock,
        );
        converged |= minibook_toolkit::displayunlock::converge_operation_results(
            &mut store.config.display_unlock,
        );
        if converged {
            if let Err(err) = store.save() {
                minibook_toolkit::logging::log_line(&format!(
                    "config save after display convergence failed: {err}"
                ));
            }
        }
    }

    // Boot convergence for a pinned 60 Hz — BEFORE eframe creates the GL
    // context. The round-30 incident established that display-mode writes
    // can kill the Intel GL driver inside the writing process; writing
    // here means no GL surface exists yet, so there is nothing to kill.
    // One synchronous conditional restore, no retry: it either applies
    // immediately or logs why it abstained.
    if !validation_safe_mode && store.config.display_unlock.boot_rate() == Some(60) {
        if let Err(err) = minibook_toolkit::displayctl::restore_confirmed_rate() {
            minibook_toolkit::logging::log_line(&format!(
                "display: skipped startup restore: {err}"
            ));
        }
    }

    let backend_result = create_backend(&mut store.config).map_err(|err| err.to_string());
    if backend_result.is_ok() {
        if let Err(err) = store.save() {
            minibook_toolkit::logging::log_line(&format!(
                "config save after backend setup failed: {err}"
            ));
        }
    }
    let icon_rgba = render_mode_icon(Mode::Normal, 64);
    let icon = eframe::egui::IconData {
        rgba: icon_rgba,
        width: 64,
        height: 64,
    };

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("MiniBook Toolkit")
        .with_inner_size(WIDGET_SIZE)
        .with_min_inner_size(WIDGET_SIZE)
        .with_max_inner_size(WIDGET_SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_visible(store.config.show_widget)
        // A widget should not consume a taskbar slot. In egui 0.38 the public
        // builder API is inverse (`with_taskbar(false)`); egui-winit translates
        // it to winit's Windows `with_skip_taskbar(true)` behavior.
        .with_taskbar(false)
        .with_window_level(if store.config.widget_always_on_top {
            eframe::egui::WindowLevel::AlwaysOnTop
        } else {
            eframe::egui::WindowLevel::Normal
        })
        .with_icon(icon);

    if let (Some(x), Some(y)) = (store.config.widget_x, store.config.widget_y) {
        if x.is_finite() && y.is_finite() && x.abs() < 100_000.0 && y.abs() < 100_000.0 {
            viewport = viewport.with_position(eframe::egui::pos2(x, y));
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        "MiniBook Toolkit",
        options,
        Box::new(
            move |cc| match ToolkitApp::new(cc, store, backend_result) {
                Ok(app) => Ok(Box::new(app)),
                Err(err) => Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    err,
                ))),
            },
        ),
    );
    match &result {
        Ok(()) => minibook_toolkit::logging::log_line("UI event loop ended"),
        Err(err) => minibook_toolkit::logging::log_line(&format!("UI event loop failed: {err}")),
    }
    result
}
