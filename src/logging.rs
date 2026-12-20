use std::fs::OpenOptions;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// Tiny append-only diagnostic log. It intentionally avoids a logging framework:
/// the application has only a handful of diagnostic events and every dependency
/// matters for this project's distribution constraints.
pub fn log_line(message: &str) {
    let dir = crate::config::default_config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("power-mode.log");
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{seconds}] {message}");
    }
}
