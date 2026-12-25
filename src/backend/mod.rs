use crate::mode::Mode;
use core::fmt;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub(crate) mod powrprof;
#[cfg(windows)]
pub mod windows;

pub type Result<T> = std::result::Result<T, BackendError>;

#[derive(Debug, Clone)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

impl From<String> for BackendError {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for BackendError {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Platform-neutral power mode control surface required by the product spec.
///
/// Backends are immutable after initialization and may be invoked from worker
/// threads. Keeping power calls off the UI thread prevents even a fast system
/// power-service round trip from becoming a visible interface freeze.
pub trait PowerBackend: Send + Sync {
    /// Exact mode matching: `Some(mode)` only when the system is verifiably in
    /// the mode's own backend state. Foreign/custom states return `None` so
    /// the UI can say Custom instead of inventing a mode (round-6 honesty
    /// model, validation defect D1).
    fn get_mode(&self) -> Option<Mode>;
    fn set_mode(&self, mode: Mode) -> Result<()>;
}

pub fn create_backend(
    config: &mut crate::config::Config,
) -> Result<std::sync::Arc<dyn PowerBackend>> {
    #[cfg(windows)]
    {
        return windows::WindowsPowerBackend::initialize(&mut config.windows)
            .map(|backend| std::sync::Arc::new(backend) as std::sync::Arc<dyn PowerBackend>);
    }

    #[cfg(target_os = "linux")]
    {
        let _ = config;
        return linux::LinuxPowerBackend::initialize()
            .map(|backend| std::sync::Arc::new(backend) as std::sync::Arc<dyn PowerBackend>);
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = config;
        Err(BackendError::from(
            "minibook-toolkit currently supports only Windows and Linux",
        ))
    }
}
