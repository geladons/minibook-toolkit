//! Windows service and ACL'd named-pipe runtime for the hardware broker.
//!
//! Security properties implemented here:
//!
//! * the pipe has an explicit protected DACL: full access for SYSTEM and
//!   Builtin Administrators, read/write for Authenticated Users, no remote
//!   clients;
//! * payloads are length-bounded strict versioned whitelist messages from
//!   `hwproto` — malformed input gets a shaped error and the connection closes;
//! * all backend operations serialize through one mutex, because hardware
//!   read-modify-write transactions must never race;
//! * SCM stop/preshutdown/power events are real service events, not UI poll
//!   inferences.

use crate::hwcore::{HardwareBackend, dispatch_request};
use crate::hwproto::{self, HwErrorCode, HwResponse, HwResponseEnvelope};
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};
use windows::core::PCWSTR;
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControlAccept, ServiceDependency,
    ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_control_handler, service_dispatcher};

pub const SERVICE_NAME: &str = "minibook-toolkit-hw";
pub const SERVICE_DISPLAY_NAME: &str = "MiniBook Toolkit hardware service";
pub const SERVICE_DESCRIPTION: &str =
    "Privileged hardware broker for MiniBook Toolkit. Exposes only versioned whitelist operations over an ACL'd local named pipe.";
/// Pre-rebrand service identity (power-mode ≤ 0.10.0). Upgraded machines
/// can carry this SCM entry pointing at a since-deleted binary path; both
/// composite lifecycle operations clean it up, and the settings UI surfaces
/// its presence honestly. Never used for anything but detection and removal.
pub const LEGACY_SERVICE_NAME: &str = "power-mode-hw";
/// Protected DACL. Generic read/write for authenticated local users is the
/// intended UI boundary; no Everyone, Anonymous or network principal appears.
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)";
const MAX_PIPE_CLIENTS: usize = 8;
const MAX_REQUESTS_PER_CONNECTION: usize = 64;

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn program_data_dir() -> PathBuf {
    let root = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    root.join("minibook-toolkit")
}

/// Pre-rebrand machine-wide state root. Migrated once per machine at broker
/// startup by [`migrate_legacy_program_data`]; never written afterwards.
pub fn legacy_program_data_dir() -> PathBuf {
    let root = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    root.join("power-mode")
}

/// Directory containing the privileged runtime copy of the service binary.
/// The SCM must never execute the copy beside the unprivileged UI: that
/// directory is user-writable, which would make the service a privilege-
/// escalation primitive, and a running service would also lock the file
/// against every application update. `%ProgramData%` is therefore part of
/// the security boundary, not merely a state location.
pub fn service_runtime_dir() -> PathBuf {
    program_data_dir().join("bin")
}

pub fn service_runtime_binary_path() -> PathBuf {
    service_runtime_dir().join("minibook-toolkit-hw.exe")
}

/// Round-11 service-side migration: the machine-wide state (hardware-state
/// records — the RAPL stock baseline and fan ownership evidence — plus the
/// pinned signed driver modules) moves to the rebranded root. The same
/// tested merge core as the per-user config migration is used, with no
/// renames: every file keeps its exact name, collisions are never
/// overwritten, and a converged legacy tree prunes itself. Runs at every
/// broker startup; idempotent and effectively free once converged.
pub fn migrate_legacy_program_data() {
    let legacy = legacy_program_data_dir();
    let target = program_data_dir();
    let outcome = crate::migrate::migrate_tree(&legacy, &target, &[]);
    if !matches!(outcome, crate::migrate::Migration::NotNeeded) {
        service_log_line(&format!("service: ProgramData rebrand migration: {outcome}"));
    }
}

pub fn service_log_line(message: &str) {
    let dir = program_data_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("hw-service.log"))
    {
        use std::io::Write;
        let _ = writeln!(file, "[{millis}] {message}");
    }
}

/// Construct the hardware backend. The backend itself degrades truthfully
/// when the driver, pinned modules, privileges or hardware qualification are
/// absent; transport must remain usable in every one of those states.
pub fn create_backend() -> Box<dyn HardwareBackend> {
    crate::hwbackend::create_backend()
}

pub type SharedBackend = Arc<Mutex<Box<dyn HardwareBackend>>>;

pub fn shared_backend() -> SharedBackend {
    Arc::new(Mutex::new(create_backend()))
}

struct PipeSecurity {
    descriptor: PSECURITY_DESCRIPTOR,
    attributes: SECURITY_ATTRIBUTES,
}

// The descriptor is immutable after creation and lives in process memory until
// pipe-server shutdown. Moving it to the accept thread is therefore sound;
// Drop is still owned by that thread.
unsafe impl Send for PipeSecurity {}

impl PipeSecurity {
    fn new() -> windows::core::Result<Self> {
        let sddl = wide_null(PIPE_SDDL);
        let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR::from_raw(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self {
            descriptor,
            attributes: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            },
        })
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.descriptor.is_invalid() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.descriptor.0)));
            }
        }
    }
}

use windows::Win32::Foundation::LocalFree;

struct PipeHandle(HANDLE);

// A pipe handle is a kernel handle, not a borrowed memory pointer. The RAII
// owner moves exactly once to the client worker thread.
unsafe impl Send for PipeHandle {}

impl PipeHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

fn create_pipe_instance(
    security: &PipeSecurity,
    first_instance: bool,
) -> windows::core::Result<PipeHandle> {
    let name = wide_null(hwproto::PIPE_NAME);
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first_instance {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR::from_raw(name.as_ptr()),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            (hwproto::MAX_FRAME_PAYLOAD + 4) as u32,
            (hwproto::MAX_FRAME_PAYLOAD + 4) as u32,
            0,
            Some(&security.attributes),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
        Err(windows::core::Error::from_thread())
    } else {
        Ok(PipeHandle(handle))
    }
}

fn connect_pipe(pipe: &PipeHandle) -> io::Result<()> {
    let result = unsafe { ConnectNamedPipe(pipe.raw(), None) };
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            // ConnectNamedPipe uses the odd documented FALSE+ERROR_PIPE_CONNECTED
            // success case when the client beat us to the connection.
            if unsafe { GetLastError() } == ERROR_PIPE_CONNECTED.0 {
                Ok(())
            } else {
                Err(io::Error::other(error))
            }
        }
    }
}

fn read_exact_pipe(pipe: &PipeHandle, buffer: &mut [u8]) -> io::Result<()> {
    let mut offset = 0;
    while offset < buffer.len() {
        let mut read = 0_u32;
        let result = unsafe {
            ReadFile(
                pipe.raw(),
                Some(&mut buffer[offset..]),
                Some(&mut read),
                None,
            )
        };
        match result {
            Ok(()) if read > 0 => offset += read as usize,
            Ok(()) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "named pipe returned zero bytes",
                ));
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    Ok(())
}

fn write_all_pipe(pipe: &PipeHandle, buffer: &[u8]) -> io::Result<()> {
    let mut offset = 0;
    while offset < buffer.len() {
        let mut written = 0_u32;
        let result = unsafe {
            WriteFile(
                pipe.raw(),
                Some(&buffer[offset..]),
                Some(&mut written),
                None,
            )
        };
        match result {
            Ok(()) if written > 0 => offset += written as usize,
            Ok(()) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "named pipe accepted zero bytes",
                ));
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    Ok(())
}

fn protocol_error_response(error: hwproto::ProtocolError) -> HwResponse {
    match error {
        hwproto::ProtocolError::UnsupportedVersion(version) => HwResponse::error(
            HwErrorCode::UnsupportedVersion,
            format!("unsupported IPC version {version}; service supports {}", hwproto::PROTOCOL_VERSION),
        ),
        hwproto::ProtocolError::Validation(reason) => {
            HwResponse::error(HwErrorCode::ValidationFailed, reason)
        }
        hwproto::ProtocolError::TooLarge => HwResponse::error(
            HwErrorCode::MalformedRequest,
            "IPC frame exceeds the fixed size bound",
        ),
        hwproto::ProtocolError::Malformed | hwproto::ProtocolError::Serialize => {
            HwResponse::error(
                HwErrorCode::MalformedRequest,
                "IPC frame does not match the strict schema",
            )
        }
    }
}

fn handle_pipe_client(pipe: PipeHandle, backend: SharedBackend, active: Arc<AtomicUsize>) {
    for _ in 0..MAX_REQUESTS_PER_CONNECTION {
        let mut prefix = [0_u8; 4];
        if read_exact_pipe(&pipe, &mut prefix).is_err() {
            break;
        }
        let Some(length) = hwproto::parse_frame_length(prefix) else {
            service_log_line("ipc: closing client after invalid frame length");
            break;
        };
        let mut payload = vec![0_u8; length];
        if read_exact_pipe(&pipe, &mut payload).is_err() {
            break;
        }
        let (response, malformed) = match hwproto::decode_request_payload(&payload) {
            Ok(envelope) => {
                let response = match backend.lock() {
                    Ok(mut guard) => dispatch_request(guard.as_mut(), envelope.request),
                    Err(_) => HwResponse::error(
                        HwErrorCode::Internal,
                        "hardware backend lock is poisoned; service requires restart",
                    ),
                };
                (response, false)
            }
            Err(error) => (protocol_error_response(error), true),
        };
        let envelope = HwResponseEnvelope::new(response);
        let Ok(frame) = hwproto::encode_response(&envelope) else {
            service_log_line("ipc: backend produced an invalid response; closing client");
            break;
        };
        if write_all_pipe(&pipe, &frame).is_err() {
            break;
        }
        if malformed {
            // Strict fail-fast behavior makes protocol probing/debugging
            // unambiguous and prevents a malformed stream from being reparsed
            // at an attacker-chosen boundary.
            break;
        }
    }
    active.fetch_sub(1, Ordering::SeqCst);
}

fn pipe_accept_loop(
    first_pipe: PipeHandle,
    security: PipeSecurity,
    backend: SharedBackend,
    stop: Arc<AtomicBool>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    let mut pending = Some(first_pipe);
    while !stop.load(Ordering::SeqCst) {
        let Some(pipe) = pending.take() else {
            match create_pipe_instance(&security, false) {
                Ok(pipe) => {
                    pending = Some(pipe);
                    continue;
                }
                Err(error) => {
                    service_log_line(&format!("ipc: pipe instance creation failed: {error}"));
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
            }
        };
        if connect_pipe(&pipe).is_err() {
            continue;
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if active.load(Ordering::SeqCst) >= MAX_PIPE_CLIENTS {
            service_log_line("ipc: rejecting client because the bounded worker cap is full");
            continue;
        }
        active.fetch_add(1, Ordering::SeqCst);
        let client_backend = Arc::clone(&backend);
        let client_active = Arc::clone(&active);
        let _ = std::thread::Builder::new()
            .name("minibook-toolkit-hw-ipc-client".to_owned())
            .spawn(move || handle_pipe_client(pipe, client_backend, client_active));
    }
    service_log_line("ipc: accept loop stopped");
}

pub struct PipeServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    pub fn start(backend: SharedBackend) -> Result<Self, String> {
        let security = PipeSecurity::new()
            .map_err(|error| format!("pipe security descriptor creation failed: {error}"))?;
        // First-instance creation doubles as a broker single-instance check:
        // a second broker cannot silently attach additional pipe instances and
        // race hardware access.
        let first_pipe = create_pipe_instance(&security, true)
            .map_err(|error| format!("named pipe creation failed: {error}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("minibook-toolkit-hw-ipc-accept".to_owned())
            .spawn(move || pipe_accept_loop(first_pipe, security, backend, thread_stop))
            .map_err(|error| format!("failed to spawn IPC accept thread: {error}"))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking ConnectNamedPipe by making one harmless connection.
        // The accept loop checks the stop flag before spawning a client.
        if let Ok(_file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(hwproto::PIPE_NAME)
        {
            // Dropping it immediately is sufficient.
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.stop();
        }
    }
}

fn service_status(state: ServiceState, controls: ServiceControlAccept, exit_code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: controls,
        exit_code: ServiceExitCode::Win32(exit_code),
        checkpoint: 0,
        wait_hint: if state == ServiceState::StopPending {
            Duration::from_secs(5)
        } else {
            Duration::default()
        },
        process_id: None,
    }
}

pub fn run_console() -> Result<(), String> {
    // Migration deliberately precedes the first service log write: otherwise
    // creating `hw-service.log` in the new root would force the merge path
    // and permanently strand the legacy log as a collision survivor.
    migrate_legacy_program_data();
    service_log_line("console: starting hardware broker pipe");
    let backend = shared_backend();
    let _server = PipeServer::start(Arc::clone(&backend))?;
    service_log_line("console: broker ready");
    println!("minibook-toolkit-hw console broker running on {}; press Ctrl+C to exit", hwproto::PIPE_NAME);
    println!("note: Ctrl+C is a hard kill; ownership recovery runs at the next start by design");
    let mut tick_counter = 0_u32;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        tick_counter = tick_counter.wrapping_add(1);
        if tick_counter % 2 == 0 {
            if let Ok(mut guard) = backend.lock() {
                guard.tick();
            }
        }
    }
}

define_windows_service!(ffi_service_main, service_main);

pub fn run_service() -> windows_service::Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(error) = service_main_inner() {
        service_log_line(&format!("service: fatal error: {error}"));
    }
}

fn service_main_inner() -> windows_service::Result<()> {
    // Round-11 rebrand migration of the machine-wide state runs before the
    // first write into the new root and before the backend touches any of it.
    // Idempotent; a converged machine pays one directory-existence check per boot.
    migrate_legacy_program_data();
    service_log_line("service: starting");
    // Round-17 boot-layer dead-man's switch: if a display-breaking EDID
    // override is ever present at boot, remove it and restart the adapter
    // before the user has spent minutes at a black screen. Cheap no-op on
    // every healthy boot — one registry read after the settling delay.
    crate::displayguard::boot_watchdog_thread(|line| service_log_line(line));
    let backend = shared_backend();
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
    let event_backend = Arc::clone(&backend);
    let event_handler = move |control_event| -> service_control_handler::ServiceControlHandlerResult {
        use windows_service::service::{PowerEventParam, ServiceControl};
        match control_event {
            ServiceControl::Interrogate => service_control_handler::ServiceControlHandlerResult::NoError,
            ServiceControl::Stop | ServiceControl::Preshutdown | ServiceControl::Shutdown => {
                let _ = shutdown_tx.send(());
                service_control_handler::ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(PowerEventParam::Suspend) => {
                // Hardware release must not travel through the IPC queue. This
                // is the prepared direct path with the serialized backend lock;
                // backend implementations bound their transaction deadlines.
                if let Ok(mut guard) = event_backend.lock() {
                    guard.prepare_for_power_transition();
                }
                service_control_handler::ServiceControlHandlerResult::NoError
            }
            ServiceControl::PowerEvent(PowerEventParam::ResumeAutomatic)
            | ServiceControl::PowerEvent(PowerEventParam::ResumeSuspend) => {
                // Firmware may reset power-limit registers across sleep. Owned
                // state is re-verified and restored through the same bounded
                // direct path; the backend decides per-feature whether any
                // write is needed at all.
                if let Ok(mut guard) = event_backend.lock() {
                    guard.resumed_from_power_transition();
                }
                service_control_handler::ServiceControlHandlerResult::NoError
            }
            _ => service_control_handler::ServiceControlHandlerResult::NotImplemented,
        }
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, event_handler)?;
    let controls = ServiceControlAccept::STOP
        | ServiceControlAccept::PRESHUTDOWN
        | ServiceControlAccept::POWER_EVENT;
    status_handle.set_service_status(service_status(ServiceState::Running, controls, 0))?;

    let server_result = PipeServer::start(Arc::clone(&backend));
    let mut server = match server_result {
        Ok(server) => {
            service_log_line("service: IPC broker ready");
            Some(server)
        }
        Err(error) => {
            service_log_line(&format!("service: IPC broker failed to start: {error}"));
            status_handle.set_service_status(service_status(
                ServiceState::Stopped,
                ServiceControlAccept::empty(),
                1,
            ))?;
            return Err(windows_service::Error::Winapi(io::Error::other(
                "hardware broker IPC pipe failed to start",
            )));
        }
    };

    // The control-loop tick runs at ~1 Hz (every second 500 ms wakeup). It
    // shares the single backend mutex with IPC handlers and power events:
    // this is the serialization the fan ownership contract requires — no
    // concurrent stop/power-event/heartbeat paths ever run independent
    // hardware sequences.
    let mut tick_counter = 0_u32;
    loop {
        match shutdown_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                tick_counter = tick_counter.wrapping_add(1);
                if tick_counter % 2 == 0 {
                    if let Ok(mut guard) = backend.lock() {
                        guard.tick();
                    }
                }
            }
        }
    }

    service_log_line("service: stop requested; releasing hardware before stopped state");
    status_handle.set_service_status(service_status(
        ServiceState::StopPending,
        ServiceControlAccept::empty(),
        0,
    ))?;
    if let Some(server) = server.as_mut() {
        server.stop();
    }
    if let Ok(mut guard) = backend.lock() {
        guard.release_on_shutdown();
    }
    status_handle.set_service_status(service_status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        0,
    ))?;
    service_log_line("service: stopped");
    Ok(())
}

fn open_service_for_change(service_manager: &ServiceManager) -> windows_service::Result<windows_service::service::Service> {
    service_manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_CONFIG
            | ServiceAccess::CHANGE_CONFIG
            | ServiceAccess::QUERY_STATUS
            | ServiceAccess::START
            | ServiceAccess::STOP
            | ServiceAccess::DELETE,
    )
}

fn service_info(executable_path: PathBuf) -> ServiceInfo {
    ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path,
        launch_arguments: vec![OsString::from("--service")],
        // PawnIO is demand-start. Depending on it makes driver startup part of
        // broker startup rather than racing first use; the service still treats
        // device absence as a degraded capability after bounded probing.
        dependencies: vec![ServiceDependency::Service(OsString::from("PawnIO"))],
        account_name: None,
        account_password: None,
    }
}

fn service_access_full() -> ServiceAccess {
    ServiceAccess::QUERY_CONFIG
        | ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::DELETE
}

/// Install or repair the SCM registration so it points at the hardened
/// runtime binary. Re-running this against an existing service is not a
/// passive no-op: ChangeServiceConfig2-style metadata is refreshed AND the
/// executable path is corrected, because upgrades move the supported binary
/// location away from the user-writable application directory.
fn install_service_at(
    manager: &ServiceManager,
    executable_path: PathBuf,
) -> windows_service::Result<()> {
    let info = service_info(executable_path);
    let access = service_access_full();
    let service = match manager.create_service(&info, access) {
        Ok(service) => service,
        Err(_) => {
            let service = open_service_for_change(manager)?;
            service.change_config(&info)?;
            service
        }
    };
    service.set_description(SERVICE_DESCRIPTION)?;
    service.set_preshutdown_timeout(Duration::from_secs(8))?;
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(2),
            },
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            },
            ServiceAction {
                action_type: ServiceActionType::None,
                delay: Duration::default(),
            },
        ]),
    })?;
    service.set_failure_actions_on_non_crash_failures(true)?;
    println!("installed service {SERVICE_NAME}");
    Ok(())
}

fn same_windows_path(left: &PathBuf, right: &PathBuf) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
    }
}

/// Copy the just-launched service binary into the hardened runtime directory.
/// The copy is crash-atomic at the final name: write a complete `.new` file,
/// flush it, then rename over the old service binary only after the caller
/// has verifiably stopped the service. A power failure therefore leaves the
/// old complete binary or the new complete binary, never a truncated image.
fn stage_service_binary() -> Result<PathBuf, String> {
    // Harden both the product root and the bin child. Hardening only the
    // child would still be insufficient if a standard user had pre-created
    // the parent: directory rename/delete rights are controlled by the parent.
    crate::hwstate::harden_state_dir(&program_data_dir())?;
    let runtime_dir = service_runtime_dir();
    crate::hwstate::harden_state_dir(&runtime_dir)?;
    let target = service_runtime_binary_path();
    let source = std::env::current_exe()
        .map_err(|error| format!("determine current service binary path: {error}"))?;
    if same_windows_path(&source, &target) {
        return Ok(target);
    }
    let tmp = target.with_extension("exe.new");
    std::fs::copy(&source, &tmp).map_err(|error| {
        format!(
            "copy service binary {} -> {}: {error}",
            source.display(),
            tmp.display()
        )
    })?;
    if let Ok(file) = std::fs::File::open(&tmp) {
        let _ = file.sync_data();
    }
    std::fs::rename(&tmp, &target).map_err(|error| {
        format!(
            "move service binary {} -> {}: {error}",
            tmp.display(),
            target.display()
        )
    })?;
    Ok(target)
}

fn service_error_text(error: String) -> windows_service::Error {
    windows_service::Error::Winapi(io::Error::new(io::ErrorKind::Other, error))
}

/// Stop the current-identity service when present. Returns whether a service
/// registration existed. Absence is success; every real control failure is
/// surfaced because replacing the binary underneath a running service would
/// violate the update contract.
fn stop_current_service_if_present(manager: &ServiceManager) -> windows_service::Result<bool> {
    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    let service = match open_service_for_change(manager) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
        {
            return Ok(false)
        }
        Err(error) => return Err(error),
    };
    if let Ok(status) = service.query_status() {
        if status.current_state != ServiceState::Stopped {
            if status.current_state != ServiceState::StopPending {
                let _ = service.stop();
            }
            wait_for_stopped(&service, Duration::from_secs(12))?;
        }
    }
    Ok(true)
}

/// Low-level elevated install command. Production uses `--deploy`; this entry
/// point nevertheless follows the same safe runtime-copy contract so a manual
/// repair cannot accidentally register the user-writable development copy.
pub fn install_service() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let _ = stop_current_service_if_present(&manager)?;
    let runtime_binary = stage_service_binary().map_err(service_error_text)?;
    install_service_at(&manager, runtime_binary)
}

fn wait_for_stopped(service: &windows_service::service::Service, timeout: Duration) -> windows_service::Result<()> {
    let started = Instant::now();
    loop {
        let status = service.query_status()?;
        if status.current_state == ServiceState::Stopped {
            return Ok(());
        }
        if started.elapsed() >= timeout {
            return Err(windows_service::Error::Winapi(io::Error::new(
                io::ErrorKind::TimedOut,
                "service did not reach stopped state before the bounded deadline",
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

pub fn uninstall_service() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = open_service_for_change(&manager)?;
    if let Ok(status) = service.query_status() {
        if status.current_state != ServiceState::Stopped {
            let _ = service.stop();
            let _ = wait_for_stopped(&service, Duration::from_secs(12));
        }
    }
    service.delete()?;
    if let Some(note) = remove_runtime_binary() {
        println!("{note}");
    }
    println!("uninstalled service {SERVICE_NAME}; hardware ownership evidence under %ProgramData%\\minibook-toolkit was preserved");
    Ok(())
}

pub fn start_service() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = open_service_for_change(&manager)?;
    service.start::<&str>(&[])?;
    println!("start requested for {SERVICE_NAME}");
    Ok(())
}

pub fn stop_service() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = open_service_for_change(&manager)?;
    service.stop()?;
    println!("stop requested for {SERVICE_NAME}");
    Ok(())
}

/// Bounded wait for the running state, mirroring `wait_for_stopped`. The
/// 1053 investigation established that the service reaches IPC-ready in
/// milliseconds once the process starts, so 15 s is generous rather than
/// tight; the deadline exists because SCM start failures must surface to the
/// deploying user as honest terminal errors, not hangs.
fn wait_for_running(service: &windows_service::service::Service, timeout: Duration) -> windows_service::Result<()> {
    let started = Instant::now();
    loop {
        let status = service.query_status()?;
        if status.current_state == ServiceState::Running {
            return Ok(());
        }
        if started.elapsed() >= timeout {
            return Err(windows_service::Error::Winapi(io::Error::new(
                io::ErrorKind::TimedOut,
                "service did not reach running state before the bounded deadline",
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}


/// Removal of the pre-rebrand service identity. This is not best-effort in
/// the deployment path: two brokers may never race the same hardware, so an
/// undeletable legacy registration is a hard blocker there. Absence is
/// `Ok(None)`; successful migration carries the user-visible note.
fn remove_legacy_service(manager: &ServiceManager) -> Result<Option<String>, String> {
    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::STOP
        | ServiceAccess::DELETE;
    let service = match manager.open_service(LEGACY_SERVICE_NAME, access) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
        {
            return Ok(None)
        }
        Err(error) => {
            return Err(format!(
                "open legacy {LEGACY_SERVICE_NAME} service: {error}"
            ))
        }
    };
    let status = service
        .query_status()
        .map_err(|error| format!("query legacy {LEGACY_SERVICE_NAME} service: {error}"))?;
    if status.current_state != ServiceState::Stopped {
        if status.current_state != ServiceState::StopPending {
            service
                .stop()
                .map_err(|error| format!("stop legacy {LEGACY_SERVICE_NAME} service: {error}"))?;
        }
        wait_for_stopped(&service, Duration::from_secs(12))
            .map_err(|error| format!("wait for legacy {LEGACY_SERVICE_NAME} service stop: {error}"))?;
    }
    service
        .delete()
        .map_err(|error| format!("delete legacy {LEGACY_SERVICE_NAME} service: {error}"))?;
    Ok(Some(format!(
        "legacy {LEGACY_SERVICE_NAME} service removed (rebrand migration)"
    )))
}

/// Composite product operation behind one elevation: install (idempotently)
/// and start the service, waiting for the running state. The UI elevates
/// exactly this one command so the user sees a single UAC prompt for the
/// whole deployment. Re-running against an already-deployed service is a
/// honest no-op report, not an error.
pub fn deploy_service() -> Result<String, String> {
    // Rebrand migration is part of deployment: the legacy pre-rebrand
    // service must never run side-by-side with the new one (both would
    // claim the same hardware), and deployment is the one elevated moment
    // where cleaning it up is possible at all.
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(|error| format!("open service manager: {error}"))?;
    let legacy_note = remove_legacy_service(&manager)
        .map_err(|error| format!("legacy service cleanup failed: {error}"))?;

    // Deployment is also the update/repair path. Stop first, replace the
    // hardened runtime copy, correct the SCM executable path, then start.
    // This ordering is what makes application updates possible while the
    // service exists: the running image is no longer the user-installer file.
    let existed = stop_current_service_if_present(&manager)
        .map_err(|error| format!("stop existing service before runtime update: {error}"))?;
    let runtime_binary = stage_service_binary()?;
    install_service_at(&manager, runtime_binary)
        .map_err(|error| format!("install service: {error}"))?;

    let service = open_service_for_change(&manager)
        .map_err(|error| format!("open installed service: {error}"))?;
    service
        .start::<&str>(&[])
        .map_err(|error| format!("start service: {error}"))?;
    wait_for_running(&service, Duration::from_secs(15))
        .map_err(|error| format!("service start did not complete: {error}"))?;
    let action = if existed { "updated and running" } else { "installed and running" };
    Ok(match legacy_note {
        Some(note) => format!("{SERVICE_NAME} {action}; {note}"),
        None => format!("{SERVICE_NAME} {action}"),
    })
}

/// Remove the privileged runtime image without touching ownership evidence.
/// The binary is executable attack surface and therefore not part of the
/// preserved state contract; `hwstate` records and pinned modules are.
fn remove_runtime_binary() -> Option<String> {
    let binary = service_runtime_binary_path();
    if !binary.exists() {
        return None;
    }
    match std::fs::remove_file(&binary) {
        Ok(()) => {
            let _ = std::fs::remove_dir(service_runtime_dir());
            Some("privileged runtime binary removed".to_owned())
        }
        Err(error) => Some(format!(
            "privileged runtime binary removal failed: {error}"
        )),
    }
}

/// Composite removal behind one elevation: stop if needed, then delete.
/// Absence of the service is the desired end state, so an already-absent
/// service reports success rather than failing — the user asked for no
/// service, and there is no service.
pub fn remove_service() -> Result<String, String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|error| format!("open service manager: {error}"))?;
    let mut result = match open_service_for_change(&manager) {
        Ok(service) => {
            if let Ok(status) = service.query_status() {
                if status.current_state != ServiceState::Stopped {
                    let _ = service.stop();
                    let _ = wait_for_stopped(&service, Duration::from_secs(12));
                }
            }
            service
                .delete()
                .map_err(|error| format!("delete service: {error}"))?;
            Ok(format!(
                "{SERVICE_NAME} stopped and uninstalled; hardware ownership evidence under %ProgramData%\\minibook-toolkit was preserved"
            ))
        }
        Err(_) => Ok(format!("{SERVICE_NAME} is not installed; nothing to remove")),
    };
    if let Ok(text) = &mut result {
        // The runtime image is removed even when SCM registration was already
        // absent: orphaned privileged executables must not accumulate.
        if let Some(note) = remove_runtime_binary() {
            text.push_str(&format!("; {note}"));
        }
    }
    // Removal is the machine-cleaning operation: the pre-rebrand identity
    // goes with it whenever it exists. A cleanup failure must not retroactively
    // undo the successful current-service removal, but it is never hidden.
    let legacy_note = match remove_legacy_service(&manager) {
        Ok(note) => note,
        Err(error) => Some(format!(
            "legacy {LEGACY_SERVICE_NAME} service cleanup failed: {error}"
        )),
    };
    if let Some(note) = legacy_note {
        if let Ok(text) = &mut result {
            text.push_str(&format!("; {note}"));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn pipe_acl_has_no_anonymous_everyone_or_remote_grant() {
        assert!(super::PIPE_SDDL.contains("(A;;GA;;;SY)"));
        assert!(super::PIPE_SDDL.contains("(A;;GA;;;BA)"));
        assert!(super::PIPE_SDDL.contains("(A;;GRGW;;;AU)"));
        assert!(!super::PIPE_SDDL.contains(";;;AN"));
        assert!(!super::PIPE_SDDL.contains(";;;WD"));
        assert!(super::PIPE_SDDL.starts_with("D:P"));
    }
}
