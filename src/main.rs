#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use minibook_toolkit::app::ToolkitApp;
use minibook_toolkit::backend::create_backend;
use minibook_toolkit::config::ConfigStore;
use minibook_toolkit::icon_render::render_mode_icon;
use minibook_toolkit::mode::Mode;
use minibook_toolkit::widget::WIDGET_SIZE;

fn main() -> eframe::Result<()> {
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
    // Panic-to-log hook BEFORE anything can panic: the application is a
    // windows-subsystem binary, so stderr goes nowhere and a panic is a
    // silent death — the round-20 validation instance died exactly that
    // way during a display mode reconfiguration, leaving no evidence.
    // Every panic now lands in the log with location and payload.
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_owned());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string payload".to_owned());
        minibook_toolkit::logging::log_line(&format!(
            "PANIC at {location}: {payload}"
        ));
    }));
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
