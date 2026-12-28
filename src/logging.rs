use std::fs::OpenOptions;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// Tiny append-only diagnostic log. It intentionally avoids a logging framework:
/// the application has only a handful of diagnostic events and every dependency
/// matters for this project's distribution constraints.
pub fn log_line(message: &str) {
    // Unit tests exercise migration and error paths that log by design; they
    // must not pollute the real user-facing diagnostic log of the machine the
    // suite happens to run on. The test harness keeps the same append-only
    // format in a throwaway temp file instead.
    let path = if cfg!(test) {
        std::env::temp_dir().join("minibook-toolkit-test.log")
    } else {
        let dir = crate::config::default_config_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        dir.join("minibook-toolkit.log")
    };
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{seconds}] {message}");
    }
}

/// Bridge from the `log` facade into [`log_line`]. eframe, winit and glutin
/// emit genuinely important diagnostics through the facade (window creation
/// failures, GL errors) that are otherwise invisible in a GUI-subsystem
/// application with no console. The bridge is a few lines and adds no new
/// crate to the dependency tree — `log` already arrives with eframe.
///
/// Noise control: only warnings and errors are forwarded. egui's debug/trace
/// output is voluminous and the file is meant to stay small and append-only.
struct BridgeLogger;

impl log::Log for BridgeLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            log_line(&format!(
                "{} {}: {}",
                record.level(),
                record.target(),
                record.args()
            ));
        }
    }

    fn flush(&self) {}
}

/// Install the bridge once. Failure means another logger beat us to it,
/// which is fine — diagnostics would still go somewhere.
pub fn install_log_bridge() {
    let _ = log::set_logger(&BridgeLogger);
    log::set_max_level(log::LevelFilter::Warn);
}
