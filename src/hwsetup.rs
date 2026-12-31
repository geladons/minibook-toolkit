//! UI-side orchestration of the privileged hardware service lifecycle.
//!
//! The hardware service is a separate elevated binary (`minibook-toolkit-hw.exe`)
//! that normal users never invoke directly. This module gives the product UI
//! three honest capabilities:
//!
//! * detect where the service is in its lifecycle (missing binary, not
//!   installed, installed-but-stopped, running) without any privilege;
//! * deploy it (verified prerequisites + install + start) behind exactly one
//!   user-consented UAC elevation, through the service binary's composite
//!   `--provision-deploy` command;
//! * remove it behind the same single-consent shape (`--remove`).
//!
//! Detection never guesses from pipe reachability alone: the SCM state is
//! the deployment truth, the pipe is the operational truth, and the UI
//! renders both honestly. Deployment outcomes are verified by re-querying
//! the end state rather than trusting the elevated process's exit — the same
//! trust-but-verify posture as every hardware write in the project.

use std::fmt;
use std::path::PathBuf;
#[cfg(windows)]
use std::time::{Duration, Instant};

/// win32 ERROR_SERVICE_DOES_NOT_EXIST — the SCM's own absence evidence.
#[cfg(windows)]
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;

/// Where the hardware service is in its deployment lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceSetupState {
    /// `minibook-toolkit-hw.exe` does not exist next to the running MiniBook Toolkit
    /// executable. Nothing can be deployed; this is a packaging/deployment
    /// fact, not a user-actionable state.
    BinaryMissing,
    /// The binary exists but SCM has no `minibook-toolkit-hw` service.
    NotInstalled,
    /// Installed but not running (includes paused/pending transitional
    /// states reported conservatively as not-yet-running).
    Stopped,
    /// Installed and running per SCM.
    Running,
    /// The SCM query itself failed (access denied, service control manager
    /// unreachable). Surfaced honestly rather than silently mapped to
    /// anything else.
    Unknown(String),
}

impl fmt::Display for ServiceSetupState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BinaryMissing => f.write_str("service binary missing"),
            Self::NotInstalled => f.write_str("not installed"),
            Self::Stopped => f.write_str("installed, not running"),
            Self::Running => f.write_str("running"),
            Self::Unknown(detail) => write!(f, "state unknown ({detail})"),
        }
    }
}

/// Locate the service binary beside the current executable. Deployment
/// places both binaries in one directory; development runs them from
/// target/debug or target/release the same way.
pub fn service_binary_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("determine current executable path: {error}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "current executable has no parent directory".to_owned())?;
    Ok(dir.join("minibook-toolkit-hw.exe"))
}

#[cfg(windows)]
pub fn detect_setup_state() -> ServiceSetupState {
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    let binary = match service_binary_path() {
        Ok(path) => path,
        Err(error) => return ServiceSetupState::Unknown(error),
    };
    if !binary.exists() {
        return ServiceSetupState::BinaryMissing;
    }
    let manager = match ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT) {
        Ok(manager) => manager,
        Err(error) => {
            return ServiceSetupState::Unknown(format!("service control manager: {error}"));
        }
    };
    let service = match manager.open_service(crate::hwservice::SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(io_error))
            if io_error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
        {
            return ServiceSetupState::NotInstalled;
        }
        Err(error) => {
            return ServiceSetupState::Unknown(format!("open service: {error}"));
        }
    };
    match service.query_status() {
        Ok(status) => {
            if status.current_state == windows_service::service::ServiceState::Running {
                ServiceSetupState::Running
            } else {
                ServiceSetupState::Stopped
            }
        }
        Err(error) => ServiceSetupState::Unknown(format!("query service status: {error}")),
    }
}

/// Whether the pre-rebrand service identity is still registered in SCM.
/// Detection only needs CONNECT+QUERY access and never elevates. The
/// settings UI uses this to surface the migration state honestly: a legacy
/// entry means the machine carries a broken registration pointing at a
/// deleted binary, and redeploying the service cleans it up.
#[cfg(windows)]
pub fn legacy_service_present() -> bool {
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    let manager = match ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT) {
        Ok(manager) => manager,
        Err(_) => return false,
    };
    manager
        .open_service(crate::hwservice::LEGACY_SERVICE_NAME, ServiceAccess::QUERY_STATUS)
        .is_ok()
}

#[cfg(not(windows))]
pub fn legacy_service_present() -> bool {
    false
}

#[cfg(not(windows))]
pub fn detect_setup_state() -> ServiceSetupState {
    ServiceSetupState::Unknown("hardware service is unsupported on this platform".to_owned())
}

/// What the user can be offered next, derived purely from the detected
/// state. Kept pure and separate from rendering so the degradation policy is
/// unit-testable without a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupAction {
    /// Nothing can be done from the UI; only an explanation is rendered.
    None,
    /// Offer the single-UAC deploy (install + start).
    Deploy,
    /// Offer the single-UAC removal.
    Remove,
    /// Both deploy-shaped and remove-shaped operations are meaningful
    /// (running service: remove; the deploy path is then a no-op repair).
    RemoveOnly,
}

pub fn offered_action(state: &ServiceSetupState) -> SetupAction {
    match state {
        ServiceSetupState::BinaryMissing => SetupAction::None,
        ServiceSetupState::NotInstalled => SetupAction::Deploy,
        ServiceSetupState::Stopped => SetupAction::Deploy,
        ServiceSetupState::Running => SetupAction::RemoveOnly,
        ServiceSetupState::Unknown(_) => SetupAction::None,
    }
}

/// Whether interactive hardware controls (fan modes, RAPL editing) may be
/// enabled. Pure policy: controls require BOTH a running service per SCM and
/// a proven pipe roundtrip. Anything else is greyed with the honest reason
/// visible. The pipe half is supplied by the caller because only the IPC
/// client can know it.
pub fn controls_enabled(state: &ServiceSetupState, pipe_reachable: bool) -> bool {
    matches!(state, ServiceSetupState::Running) && pipe_reachable
}

#[cfg(windows)]
fn shell_execute_error_message(code: isize) -> String {
    let explanation = match code {
        0 => "out of memory or resources",
        2 => "file not found",
        3 => "path not found",
        5 => "access denied",
        1223 => "the user canceled the UAC elevation prompt",
        _ => "ShellExecuteW failed",
    };
    format!("{explanation} (ShellExecuteW code {code})")
}

#[cfg(windows)]
fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Launch one elevated invocation of the service binary and return once the
/// shell accepts it. UAC consent happens inside this call, so it must run on
/// a worker thread, never the render thread.
#[cfg(windows)]
fn launch_service_binary_elevated(argument: &str) -> Result<(), String> {
    use core::ffi::c_void;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> isize;
    }

    let binary = service_binary_path()?;
    if binary.display().to_string().contains('"') {
        return Err(format!(
            "service binary path {} contains a quote and cannot be elevated safely",
            binary.display()
        ));
    }
    if !binary.exists() {
        return Err(format!(
            "service binary {} does not exist next to MiniBook Toolkit",
            binary.display()
        ));
    }
    let operation = wide_null("runas");
    let file = wide_null(&binary.display().to_string());
    let parameters = wide_null(argument);
    // Do not let the elevated process inherit the unprivileged caller's
    // potentially user-writable cwd. The helper uses absolute paths for all
    // real work; System32 is only the safe process working directory.
    let system32 = crate::process::system32_dir()?;
    let directory = wide_null(&system32.display().to_string());
    const SW_HIDE: i32 = 0;
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            directory.as_ptr(),
            SW_HIDE,
        )
    };
    if result <= 32 {
        return Err(shell_execute_error_message(result));
    }
    Ok(())
}

/// Poll the setup state until `wanted` is satisfied or the bounded deadline
/// expires. The elevated process performs the real work asynchronously; the
/// end state in SCM is the only trustworthy completion evidence.
#[cfg(windows)]
fn await_state(
    wanted: fn(&ServiceSetupState) -> bool,
    timeout: Duration,
) -> Result<ServiceSetupState, String> {
    let started = Instant::now();
    let mut last = detect_setup_state();
    loop {
        if wanted(&last) {
            return Ok(last);
        }
        if started.elapsed() >= timeout {
            return Err(format!(
                "service state did not reach the expected end state within {} s; last observed: {last}",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(400));
        last = detect_setup_state();
    }
}


/// Wait for the elevated provisioning helper's token-matched terminal
/// result. Missing/stale evidence is retried because the helper may still be
/// installing the driver; malformed hardened evidence is terminal.
#[cfg(windows)]
fn await_bootstrap_result(
    token: &str,
    timeout: Duration,
) -> Result<crate::hwbootstrap::BootstrapResult, String> {
    let started = Instant::now();
    loop {
        match crate::hwbootstrap::read_bootstrap_result(token) {
            Ok(Some(result)) => return Ok(result),
            Ok(None) => {}
            Err(error) => return Err(error),
        }
        if started.elapsed() >= timeout {
            return Err(format!(
                "elevated prerequisite provisioning did not report completion within {} s",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Operational prerequisite truth required from the service's own capability
/// probe. Fan/RAPL control may still degrade for platform or conflict reasons,
/// but a bootstrap whose driver/device or signed modules did not load is not a
/// successful deployment merely because the pipe transport answered.
#[cfg(windows)]
fn missing_bootstrap_capability_details(
    capabilities: &crate::hwproto::ServiceCapabilities,
) -> Vec<String> {
    [
        ("PawnIO device", &capabilities.pawnio_device),
        ("IntelMSR module", &capabilities.msr_module),
        ("LpcACPIEC module", &capabilities.ec_module),
    ]
    .into_iter()
    .filter(|(_, capability)| capability.state != crate::hwproto::CapabilityState::Available)
    .map(|(name, capability)| format!("{name}: {}", capability.detail))
    .collect()
}

/// Independent UI-side completion evidence. The elevated helper's own report
/// is never enough: the shared driver service must exist, final pinned module
/// copies must hash correctly in the machine-wide directory, SCM must report
/// the Toolkit service running, and the ACL'd pipe must answer a real
/// versioned request.
#[cfg(windows)]
fn verify_deployed_hardware_stack() -> Result<(), String> {
    if !crate::hwbootstrap::pawnio_service_presence()? {
        return Err("PawnIO service is absent after provisioning".to_owned());
    }
    let modules = crate::hwbootstrap::machine_modules_dir();
    crate::pawnio::read_validated_module(&modules, crate::pawnio::INTEL_MSR_MODULE)
        .map_err(|error| format!("verify machine-wide IntelMSR module: {error}"))?;
    crate::pawnio::read_validated_module(&modules, crate::pawnio::LPC_ACPI_EC_MODULE)
        .map_err(|error| format!("verify machine-wide LpcACPIEC module: {error}"))?;
    await_state(
        |state| matches!(state, ServiceSetupState::Running),
        Duration::from_secs(20),
    )?;

    let started = Instant::now();
    let mut last_error = String::new();
    loop {
        if started.elapsed() >= Duration::from_secs(10) {
            return Err(format!(
                "hardware service pipe did not prove the just-deployed operational stack within 10 s; last error: {last_error}"
            ));
        }
        let identity_result = crate::hwclient::identity().map_err(|error| error.to_string());
        match identity_result {
            Ok(identity)
                if identity.service_version != env!("CARGO_PKG_VERSION")
                    || identity.protocol_version != crate::hwproto::PROTOCOL_VERSION =>
            {
                last_error = format!(
                    "pipe answered from service {} protocol {} instead of the just-deployed {} protocol {}",
                    identity.service_version,
                    identity.protocol_version,
                    env!("CARGO_PKG_VERSION"),
                    crate::hwproto::PROTOCOL_VERSION
                );
            }
            Ok(_) => match crate::hwclient::capabilities() {
                Ok(capabilities) => {
                    let unavailable = missing_bootstrap_capability_details(&capabilities);
                    if unavailable.is_empty() {
                        return Ok(());
                    }
                    last_error = format!(
                        "pipe answered but prerequisites are not operationally available ({})",
                        unavailable.join("; ")
                    );
                }
                Err(error) => last_error = error.to_string(),
            },
            Err(error) => last_error = error,
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Deploy the hardware prerequisites and service behind one user-consented
/// UAC elevation. The unprivileged half first downloads and hash-verifies
/// the pinned upstream artifacts; the elevated half receives only the staging
/// path and an operation token. Completion is proven by token-matched helper
/// evidence plus independent SCM/module/IPC verification.
#[cfg(windows)]
pub fn deploy_with_elevation() -> Result<String, String> {
    deploy_with_elevation_progress(|_| {})
}

/// Progress-reporting variant used by the GUI worker. The callback is
/// synchronous and cheap by contract: events are coarse stage/byte counters,
/// not a per-chunk UI storm.
#[cfg(windows)]
pub fn deploy_with_elevation_progress(
    mut progress: impl FnMut(crate::hwbootstrap::BootstrapProgress),
) -> Result<String, String> {
    let staging = crate::hwbootstrap::prepare_bootstrap(|event| {
        crate::logging::log_line(&format!("hardware bootstrap: {event}"));
        progress(event);
    })
    .map_err(|error| format!("prepare verified hardware prerequisites: {error}"))?;
    let token = crate::hwbootstrap::new_bootstrap_token();
    let arguments = format!("--provision-deploy \"{}\" {token}", staging.display());
    progress(crate::hwbootstrap::BootstrapProgress::ElevatedProvisioning);
    launch_service_binary_elevated(&arguments)?;
    let result = match await_bootstrap_result(&token, Duration::from_secs(240)) {
        Ok(result) => result,
        Err(error) => {
            // Result-evidence write failure must not erase real success. If
            // the independent end-to-end evidence already converged, report
            // it honestly instead of inventing a failure; otherwise surface
            // the missing terminal evidence as the failure.
            match verify_deployed_hardware_stack() {
                Ok(()) => {
                    return Ok(format!(
                        "hardware prerequisites and service are running (verified in SCM, module hashes and IPC); elevated result evidence was unreadable: {error}"
                    ));
                }
                Err(verify_error) => {
                    return Err(format!("{error}; independent verification also incomplete: {verify_error}"));
                }
            }
        }
    };
    if !result.ok {
        return Err(result.detail);
    }
    verify_deployed_hardware_stack()?;
    Ok(format!(
        "{}; verified independently in SCM, module hashes and IPC",
        result.detail
    ))
}

/// Remove the hardware service behind one user-consented UAC elevation.
/// Same end-state-verified shape as deployment.
#[cfg(windows)]
pub fn remove_with_elevation() -> Result<String, String> {
    launch_service_binary_elevated("--remove")?;
    await_state(
        |state| matches!(state, ServiceSetupState::NotInstalled),
        Duration::from_secs(30),
    )
    .map(|_| "hardware service stopped and uninstalled (verified in SCM)".to_owned())
}

#[cfg(not(windows))]
pub fn deploy_with_elevation() -> Result<String, String> {
    Err("hardware service deployment is unsupported on this platform".to_owned())
}

#[cfg(not(windows))]
pub fn deploy_with_elevation_progress(
    _progress: impl FnMut(crate::hwbootstrap::BootstrapProgress),
) -> Result<String, String> {
    Err("hardware service deployment is unsupported on this platform".to_owned())
}

#[cfg(not(windows))]
pub fn remove_with_elevation() -> Result<String, String> {
    Err("hardware service removal is unsupported on this platform".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_action_follows_deployment_truth() {
        assert_eq!(offered_action(&ServiceSetupState::BinaryMissing), SetupAction::None);
        assert_eq!(offered_action(&ServiceSetupState::NotInstalled), SetupAction::Deploy);
        assert_eq!(offered_action(&ServiceSetupState::Stopped), SetupAction::Deploy);
        assert_eq!(offered_action(&ServiceSetupState::Running), SetupAction::RemoveOnly);
        assert_eq!(
            offered_action(&ServiceSetupState::Unknown("x".to_owned())),
            SetupAction::None
        );
    }

    #[test]
    fn controls_require_running_service_and_proven_pipe() {
        assert!(controls_enabled(&ServiceSetupState::Running, true));
        assert!(!controls_enabled(&ServiceSetupState::Running, false));
        assert!(!controls_enabled(&ServiceSetupState::Stopped, true));
        assert!(!controls_enabled(&ServiceSetupState::NotInstalled, true));
        assert!(!controls_enabled(&ServiceSetupState::BinaryMissing, true));
        assert!(!controls_enabled(&ServiceSetupState::Unknown("x".to_owned()), true));
    }

    #[test]
    fn state_display_is_honest_and_compact() {
        assert_eq!(ServiceSetupState::NotInstalled.to_string(), "not installed");
        assert!(ServiceSetupState::Unknown("detail".to_owned())
            .to_string()
            .contains("detail"));
    }

    #[cfg(windows)]
    #[test]
    fn bootstrap_completion_requires_driver_and_both_modules() {
        let mut capabilities = crate::hwproto::ServiceCapabilities::default();
        assert_eq!(missing_bootstrap_capability_details(&capabilities).len(), 3);
        for capability in [
            &mut capabilities.pawnio_device,
            &mut capabilities.msr_module,
            &mut capabilities.ec_module,
        ] {
            *capability = crate::hwproto::Capability::new(
                crate::hwproto::CapabilityState::Available,
                "available",
            );
        }
        assert!(missing_bootstrap_capability_details(&capabilities).is_empty());
        capabilities.ec_module = crate::hwproto::Capability::new(
            crate::hwproto::CapabilityState::Unavailable,
            "hash mismatch",
        );
        let missing = missing_bootstrap_capability_details(&capabilities);
        assert_eq!(missing.len(), 1);
        assert!(missing[0].contains("LpcACPIEC"));
        assert!(missing[0].contains("hash mismatch"));
    }
}
