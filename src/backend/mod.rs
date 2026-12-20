use crate::mode::Mode;
use core::fmt;

#[cfg(windows)]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod linux;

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
pub trait PowerBackend {
    fn get_mode(&self) -> Mode;
    fn set_mode(&self, mode: Mode) -> Result<()>;
}

pub fn create_backend(
    config: &mut crate::config::Config,
) -> Result<Box<dyn PowerBackend>> {
    #[cfg(windows)]
    {
        return windows::WindowsPowerBackend::initialize(&mut config.windows)
            .map(|backend| Box::new(backend) as Box<dyn PowerBackend>);
    }

    #[cfg(target_os = "linux")]
    {
        let _ = config;
        return linux::LinuxPowerBackend::initialize()
            .map(|backend| Box::new(backend) as Box<dyn PowerBackend>);
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = config;
        Err(BackendError::from(
            "power-mode currently supports only Windows and Linux",
        ))
    }
}
