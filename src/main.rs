#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use power_mode::app::PowerModeApp;
use power_mode::backend::create_backend;
use power_mode::config::ConfigStore;
use power_mode::icon_render::render_mode_icon;
use power_mode::mode::Mode;
use power_mode::widget::WIDGET_SIZE;

fn main() -> eframe::Result<()> {
    // Elevated ThrottleStop companion helper. This branch intentionally runs
    // before config loading, logging setup, backend creation, tray registration
    // and eframe startup: the helper is a short-lived worker process, never a
    // second power-mode application instance.
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == power_mode::throttlestop::helper_cli_arg() {
        std::process::exit(power_mode::throttlestop::run_helper_cli(
            std::path::Path::new(&args[2]),
        ));
    }
    // Sleep remediation uses the same short-lived elevated-helper pattern:
    // closed operation in a job file, terminal result file, no app startup.
    if args.len() == 3 && args[1] == power_mode::sleepremediate::helper_cli_arg() {
        std::process::exit(power_mode::sleepremediate::run_helper_cli(
            std::path::Path::new(&args[2]),
        ));
    }

    power_mode::logging::install_log_bridge();
    #[cfg(windows)]
    power_mode::wintray::start_foreground_tracking();
    power_mode::logging::log_line("power-mode starting");

    let mut store = ConfigStore::load();
    if store.config.autostart {
        if let Err(err) = power_mode::autostart::set_enabled(true) {
            power_mode::logging::log_line(&format!("autostart reconciliation failed: {err}"));
        }
    }

    let backend_result = create_backend(&mut store.config).map_err(|err| err.to_string());
    if backend_result.is_ok() {
        if let Err(err) = store.save() {
            power_mode::logging::log_line(&format!(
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
        .with_title("power-mode")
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

    eframe::run_native(
        "power-mode",
        options,
        Box::new(
            move |cc| match PowerModeApp::new(cc, store, backend_result) {
                Ok(app) => Ok(Box::new(app)),
                Err(err) => Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    err,
                ))),
            },
        ),
    )
}
