use crate::backend::PowerBackend;
use crate::config::ConfigStore;
use crate::mode::Mode;
use crate::panel::PanelState;
use crate::power_button::PowerButtonAction;
use crate::settings::{SettingsAction, SettingsState};
use crate::tray::{create_tray, TrayCommand, TrayController};
use crate::watcher::WatchEvent;
use crate::widget::{show_widget, WidgetAction, WidgetState, ABOUT_SIZE, WIDGET_SIZE};
use eframe::egui;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Validation escape hatch shared by app-shell write paths. This is the
/// same opt-in isolation flag `config::validation_safe_mode` defines —
/// honored in every build flavor since round 20, because validating a
/// release binary beside a production installation is exactly what the
/// flag exists for.
fn validation_safe_mode() -> bool {
    crate::config::validation_safe_mode()
}

#[cfg(debug_assertions)]
fn validation_surface() -> Option<String> {
    std::env::var("MINIBOOK_TOOLKIT_VALIDATION_SURFACE")
        .ok()
        .map(|surface| surface.to_ascii_lowercase())
        .filter(|surface| !surface.is_empty())
}

#[cfg(not(debug_assertions))]
fn validation_surface() -> Option<String> {
    None
}

/// Apply the configured per-mode RAPL profile through the hardware service.
/// Blocking IPC — must only run on background workers. Returns None when the
/// feature is disabled; otherwise the service's verified detail or an honest
/// error. Validation failures are local: nothing is sent to the service for
/// a profile the IPC layer would reject anyway.
fn rapl_apply_task(mode: Mode, hardware: &crate::config::HardwareConfig) -> Option<Result<String, String>> {
    if !hardware.rapl_control_enabled {
        return None;
    }
    let profile = hardware.profile_for(mode);
    if let Err(error) = profile.validate() {
        return Some(Err(format!(
            "RAPL profile for {mode} is invalid in config ({error}); not applied — fix the wattage in settings"
        )));
    }
    Some(
        crate::hwclient::apply_rapl_profile(
            crate::hwproto::HwMode::from_mode(mode),
            profile.to_wire(),
        )
        .map_err(|error| error.to_string()),
    )
}

/// Thin worker-side wrapper for the driver-hub report export, factored so
/// the spawn closure stays a one-liner and the implemention lives with the
/// curated knowledge base.
#[cfg(not(windows))]
fn fetch_stable_gfx_driver_impl(
    _tx: &std::sync::mpsc::Sender<BackendEvent>,
    _egui_ctx: &egui::Context,
) -> Result<String, String> {
    Err("driver catalog downloads are a Windows-only feature".to_owned())
}

#[cfg(not(windows))]
fn fetch_factory_package_impl(
    _tx: &std::sync::mpsc::Sender<BackendEvent>,
    _egui_ctx: &egui::Context,
) -> Result<String, String> {
    Err("factory package downloads are a Windows-only feature".to_owned())
}

/// Round-23 worker body: search the catalog for the curated stable version,
/// pick the display-classified row, resolve and download the payload with
/// hash verification. Every stage reports through progress events so the UI
/// never looks dead during the multi-hundred-MB transfer.
#[cfg(windows)]
fn fetch_stable_gfx_driver_impl(
    tx: &std::sync::mpsc::Sender<BackendEvent>,
    egui_ctx: &egui::Context,
) -> Result<String, String> {
    let client = crate::driverfetch::CatalogClient::new()?;
    let query = format!("\"{}\"", crate::driverfetch::STABLE_GFX_VERSION);
    let entries = client.search(&query)?;
    let picked = crate::driverfetch::pick_display_entry(&entries, crate::driverfetch::STABLE_GFX_VERSION)
        .ok_or_else(|| format!("no display-classified row for {} among {} entries", crate::driverfetch::STABLE_GFX_VERSION, entries.len()))?;
    let infos = client.resolve_download(&picked.guid)?;
    let info = infos
        .first()
        .ok_or_else(|| "download dialog resolved to zero payloads".to_owned())?;
    let dir = dirs::download_dir()
        .or_else(dirs::document_dir)
        .unwrap_or_else(std::env::temp_dir);
    let dest = dir.join(&info.file_name);
    // Progress events throttled to one per second — the transfer is hundreds
    // of megabytes and per-chunk events would flood the event queue.
    let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(2);
    client.download_verified(info, &dest, |done, total| {
        if last_emit.elapsed() >= std::time::Duration::from_secs(1) {
            last_emit = std::time::Instant::now();
            let _ = tx.send(BackendEvent::GfxDriverFetchProgress { done, total });
            egui_ctx.request_repaint();
        }
    })?;
    Ok(dest.display().to_string())
}

fn export_device_report_impl(scan: &crate::devhealth::DeviceScan) -> Result<String, String> {
    crate::driverdb::export_report(scan)
}

/// Round-24 worker body: the factory channel. Resolve the machine's own
/// serial against the CHUWI support portal, pick the Drivers entry, resolve
/// the pCloud publink to its direct payload and stream it down. pCloud
/// publishes no hash — the truncation check of download_verified is the
/// integrity floor, and the zip's own crc32 verifies every member at
/// install time.
#[cfg(windows)]
fn fetch_factory_package_impl(
    tx: &std::sync::mpsc::Sender<BackendEvent>,
    egui_ctx: &egui::Context,
) -> Result<String, String> {
    let serial = crate::chuwiportal::machine_serial()?;
    let client = crate::chuwiportal::live::PortalClient::new()?;
    let downloads = client.factory_downloads(&serial)?;
    let (_entry, file) = downloads
        .iter()
        .find(|(e, _f)| e.name.eq_ignore_ascii_case("drivers"))
        .or_else(|| downloads.first())
        .ok_or_else(|| "portal resolved zero download entries".to_owned())?;
    let url = file.url();
    let name = url
        .rsplit('/')
        .next()
        .filter(|n| n.ends_with(".zip"))
        .unwrap_or("chuwi-factory-drivers.zip")
        .to_owned();
    let dir = dirs::download_dir()
        .or_else(dirs::document_dir)
        .unwrap_or_else(std::env::temp_dir);
    let dest = dir.join(&name);
    let info = crate::driverfetch::DownloadInfo {
        url,
        file_name: name,
        sha256_base64: None,
    };
    let catalog = crate::driverfetch::CatalogClient::new()?;
    let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(2);
    catalog.download_verified(&info, &dest, |done, total| {
        if last_emit.elapsed() >= std::time::Duration::from_secs(1) {
            last_emit = std::time::Instant::now();
            let _ = tx.send(BackendEvent::FactoryFetchProgress { done, total });
            egui_ctx.request_repaint();
        }
    })?;
    Ok(dest.display().to_string())
}

#[cfg_attr(not(windows), allow(dead_code))]
enum BackendEvent {
    SwitchFinished {
        mode: Mode,
        result: Result<(), String>,
        elapsed: Duration,
        /// Energy-saver preference application for this switch. In round 6 the
        /// publication runs FIRST in the worker, before the scheme/overlay
        /// writes, so the asynchronous UMPO processing overlaps the slower
        /// power-service round trips instead of trailing them (validation
        /// defect D10 — measured desync was up to ~350 ms after the scheme).
        energy_saver: Option<crate::energysaver::ApplyReport>,
        /// Round-9 RAPL per-mode apply, performed in the same worker right
        /// after the scheme/overlay writes engaged. `None` means the feature
        /// is disabled in config; `Some` carries the service's verified
        /// detail or the honest failure. A RAPL failure never fails the mode
        /// switch itself — the power scheme is the primary product behavior.
        rapl: Option<Result<String, String>>,
        /// Per-mode fan intent assertion riding the same atomic switch.
        /// `None` means no fan control is configured in any mode; `Some`
        /// carries the service's verified detail or the honest failure.
        /// Like RAPL, a fan failure never fails the mode switch itself.
        fan: Option<Result<String, String>>,
    },
    /// Standalone RAPL apply outside a mode switch: the startup enforcement
    /// that re-asserts the configured per-mode profile after a reboot or
    /// service restart, plus future manual re-apply actions.
    RaplApplyFinished {
        mode: Mode,
        result: Result<String, String>,
    },
    RefreshFinished {
        mode: Option<Mode>,
        scheme_guid: Option<String>,
        revision: u64,
    },
    /// First phase of the agent-mode enable chain: original STANDBYIDLE
    /// values read from every target scheme. Must reach the config backup
    /// before any zero is written, so the apply phase is spawned only here.
    /// (The LIDACTION half moved to the lid resolver chain in round 7.)
    AgentCaptureFinished {
        captured: crate::agent::CaptureResult,
    },
    /// Second phase of the enable chain: zeros written, active scheme
    /// reactivated. This completes the logical enable operation.
    LidApplyFinished {
        result: Result<(), String>,
        elapsed: Duration,
    },
    /// Agent-mode disable operation: original values written back.
    LidRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// First phase of a power-button apply chain. `branches` is the
    /// operation's AC/DC target pair, not necessarily the latest config
    /// value if the user clicked again while powercfg was running.
    PowerButtonCaptureFinished {
        branches: (PowerButtonAction, PowerButtonAction),
        captured: BTreeMap<String, [u32; 2]>,
        errors: Vec<String>,
    },
    PowerButtonApplyFinished {
        branches: (PowerButtonAction, PowerButtonAction),
        result: Result<(), String>,
        elapsed: Duration,
    },
    PowerButtonRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// Lid resolver chain (round 7): originals captured before the first
    /// write of any lid writer (agent mode, custom lid action, native lid
    /// configuration — they share the single LIDACTION setting).
    LidResolverCaptureFinished {
        intent: crate::lid::LidIntent,
        captured: BTreeMap<String, [u32; 2]>,
        errors: Vec<String>,
    },
    LidResolverApplyFinished {
        intent: crate::lid::LidIntent,
        result: Result<(), String>,
        purged: Vec<String>,
        elapsed: Duration,
    },
    LidResolverRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// Sleep-guardian RTCWAKE chain. Capture must be merged and persisted
    /// before the apply worker writes anything; the event boundary is what
    /// keeps a crash between capture and write recoverable.
    RtcwakeCaptureFinished {
        thresholds: crate::sleepguardian::GuardianThresholds,
        captured: crate::rtcwake::CaptureResult,
    },
    RtcwakeApplyFinished {
        thresholds: crate::sleepguardian::GuardianThresholds,
        result: Result<crate::rtcwake::ApplyReport, String>,
        elapsed: Duration,
    },
    RtcwakeRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// Read-only journal/capability aggregation finished. Carrying the whole
    /// immutable snapshot keeps rendering synchronous and worker-free.
    SleepForensicsFinished {
        result: Result<crate::sleepforensics::SleepForensicsSnapshot, String>,
        elapsed: Duration,
    },
    /// Read-only active-battery journal/session aggregation finished. This is
    /// cheaper than the sleep snapshot (no powercfg subprocesses) but remains
    /// worker-bound because journal files can grow over months of use.
    BatteryForensicsFinished {
        result: Result<crate::batteryforensics::BatteryForensicsSnapshot, String>,
        elapsed: Duration,
    },
    /// Fresh unelevated prerequisite probe for one forward remediation. The
    /// elevated write is spawned only after this event has been persisted as
    /// rollback state.
    SleepRemediationProbeFinished {
        area: crate::sleepremediate::RemediationArea,
        operation: crate::sleepremediate::RemediationOperation,
        prepared: Result<crate::sleepremediate::PrepareOutcome, String>,
    },
    /// Elevated remediation helper finished. `rollback` means the operation
    /// was the reverse write and successful completion may clear its backup.
    SleepRemediationFinished {
        area: crate::sleepremediate::RemediationArea,
        operation: crate::sleepremediate::RemediationOperation,
        rollback: bool,
        result: Result<crate::sleepremediate::RemediationReport, String>,
        elapsed: Duration,
    },
    /// Explicitly requested powercfg HTML diagnostics completed.
    DetailedSleepReportFinished {
        result: Result<crate::sleepreport::DetailedReportResult, String>,
        elapsed: Duration,
    },
    /// Elevated ThrottleStop helper completed (or failed before/during
    /// elevation). The operation is asynchronous because UAC consent and the
    /// stop/patch/restart protocol must never block UI input.
    ThrottleStopConfigureFinished {
        result: Result<crate::throttlestop::ConfigureReport, String>,
        elapsed: Duration,
    },
    /// Hardware-service UI snapshot query completed. Read-only IPC; spawned
    /// on section visit, after control actions and on manual refresh — never
    /// a periodic background poll while hidden.
    HwSnapshotFinished {
        result: Result<HwUiSnapshot, String>,
        /// SCM deployment truth detected in the same worker: the pipe answer
        /// is the operational truth and the service state is the deployment
        /// truth; rendering both is what makes degradation honest.
        setup: crate::hwsetup::ServiceSetupState,
        /// Whether the pre-rebrand SCM registration still exists. Queried in
        /// the same bounded worker so the settings surface never performs a
        /// hidden per-frame SCM poll.
        legacy_service_present: bool,
    },
    /// Fan mode apply completed: carries the verified service detail or the
    /// honest refusal/failure text.
    HwFanApplyFinished {
        mode: crate::config::FanModeConfig,
        result: Result<String, String>,
    },
    /// Supervised fan recovery completed.
    HwRecoveryFinished {
        result: Result<String, String>,
    },
    /// Coarse hardware-setup progress. Download/extract stages are exact;
    /// once UAC begins the event is only an honest waiting state because the
    /// elevated helper intentionally exposes no meaningful percentage.
    HwSetupProgress {
        progress: crate::hwbootstrap::BootstrapProgress,
    },
    /// Elevated service deploy/remove completed. The result text is already
    /// end-state-verified inside hwsetup; the UI additionally refreshes the
    /// snapshot afterwards because the operational truth is the pipe.
    HwSetupOpFinished {
        result: Result<String, String>,
    },
    /// Reset-to-stock RAPL operation completed.
    HwRaplResetFinished {
        result: Result<String, String>,
    },
    /// Round-10 driver hub: fast presence/problem scan completed. The driver
    /// enrichment stage trails as a separate event so the first paint is fast.
    DeviceScanFinished {
        result: Result<crate::devhealth::DeviceScan, String>,
    },
    /// Driver-metadata enrichment completed; carries the full scan replacing
    /// the unenriched snapshot wholesale (never a merge of partial state).
    DeviceEnrichFinished {
        scan: crate::devhealth::DeviceScan,
    },
    /// Driver-hub report export completed; payload is the written file path.
    DeviceReportFinished {
        result: Result<String, String>,
    },
    /// Round-23 driver-fetch progress: bytes done, total when the server
    /// declared one. Throttled by the worker to roughly one event per second.
    GfxDriverFetchProgress {
        done: u64,
        total: Option<u64>,
    },
    /// Round-23 driver-fetch terminal state; payload is the verified file
    /// path or the honest failure string.
    GfxDriverFetchFinished {
        result: Result<String, String>,
    },
    /// Round-24 factory-channel transfer progress — same shape as the
    /// catalog fetch, separate state so the two can never tear each other.
    FactoryFetchProgress {
        done: u64,
        total: Option<u64>,
    },
    FactoryFetchFinished {
        result: Result<String, String>,
    },
    /// Hotkey fan-override cycle worker completed: the queried-then-applied
    /// fan preset or the honest failure (service absent/refusing). Separate
    /// from the settings-triggered fan apply because the trigger differs.
    HotkeyFanCycleFinished {
        result: Result<String, String>,
    },
    /// Quick-control write worker completed (radio toggle, brightness/
    /// volume level, mute). Carries the control for in-flight bookkeeping
    /// and error attribution; state readback arrives through the panel's
    /// own telemetry, which is the single measurement truth.
    QuickControlFinished {
        kind: crate::syscontrol::QuickControlKind,
        result: Result<String, String>,
    },
    /// One-shot startup presence probe completed. Runs once per process at
    /// startup — NOT a panel-open trigger — because the first probe pays
    /// ~640 ms of cold COM/WMI initialization (measured) and the panel's
    /// anchored position depends on row count being known BEFORE open;
    /// sizing the window for rows that pop in a second later grows the
    /// panel past the screen edge (round-10 validation defect).
    QuickPresenceProbed {
        presence: [bool; 4],
    },
}

/// UI-facing hardware-service snapshot: capabilities plus live fan state.
/// The snapshot is a point-in-time truth copy; rendering never re-queries.
#[derive(Debug, Clone)]
pub struct HwUiSnapshot {
    pub identity: crate::hwproto::ServiceIdentity,
    pub capabilities: crate::hwproto::ServiceCapabilities,
    pub fan: crate::hwproto::FanState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SleepRemediationStatusKind {
    AlreadySatisfied,
    Completed,
    Failed,
}

/// Structured remediation outcome for localized rendering. `detail` is raw
/// technical evidence from Windows/powercfg and intentionally remains
/// diagnostic text; the state and area themselves are translated in the UI.
#[derive(Debug, Clone)]
pub(crate) struct SleepRemediationUiStatus {
    pub area: crate::sleepremediate::RemediationArea,
    pub kind: SleepRemediationStatusKind,
    pub rollback: bool,
    pub detail: String,
}

pub struct ToolkitApp {
    pub(crate) store: ConfigStore,
    backend: Option<Arc<dyn PowerBackend>>,
    backend_error: Option<String>,
    tray: Option<TrayController>,
    rx: mpsc::Receiver<TrayCommand>,
    backend_tx: mpsc::Sender<BackendEvent>,
    backend_rx: mpsc::Receiver<BackendEvent>,
    watcher_rx: mpsc::Receiver<WatchEvent>,
    lid_rx: mpsc::Receiver<crate::lid::LidEvent>,
    sleepmonitor_rx: mpsc::Receiver<crate::sleepmonitor::SleepMonitorEvent>,
    egui_ctx: egui::Context,
    switch_in_progress: bool,
    queued_mode: Option<Mode>,
    refresh_in_progress: bool,
    mode_revision: u64,

    // -- round-6 honesty model ------------------------------------------------
    /// Exact product mode derived from the actual active scheme; `None` means
    /// the machine runs a foreign/custom scheme and the UI must say so rather
    /// than inventing a mode (validation defect D1).
    pub(crate) effective_mode: Option<Mode>,
    /// In-flight user intent while a switch worker runs; drives the
    /// "Switching…" affordance in the panel.
    pub(crate) switching_to: Option<Mode>,
    /// Kernel-effective energy-saver state from the watcher (D9).
    pub(crate) es_effective: Option<bool>,
    /// Effective overlay GUID string from the watcher (D9).
    pub(crate) effective_overlay: Option<String>,
    /// Last active-scheme GUID seen, for exact-match derivation.
    active_scheme_guid: Option<String>,
    /// Round-9: the startup RAPL enforcement has not run yet in this session.
    /// It fires once, when the first refresh establishes the honest effective
    /// mode and no user switch is in flight. After a reboot the firmware
    /// limits are stock while the user's mode is unchanged; without this the
    /// configured per-mode profile would not exist in hardware until the next
    /// manual switch.
    rapl_startup_pending: bool,

    // -- worker concurrency guards ---------------------------------------------
    lid_op_in_progress: bool,
    lid_resolver_op_in_progress: bool,
    power_button_op_in_progress: bool,
    rtcwake_op_in_progress: bool,
    pub(crate) throttlestop_op_in_progress: bool,
    pub(crate) throttlestop_status: Option<String>,

    // -- round-9 hardware service UI state ---------------------------------------
    pub(crate) hw_snapshot: Option<HwUiSnapshot>,
    pub(crate) hw_snapshot_error: Option<String>,
    pub(crate) hw_snapshot_loading: bool,
    /// Static machine specification sheet, collected lazily on the first
    /// hardware-page visit of a settings session. None means not yet
    /// collected — the page fills it exactly once.
    pub(crate) sysinfo_cache: Option<crate::sysinfo::SystemInfo>,
    /// SCM deployment truth: whether the service binary exists, the service
    /// is installed, and whether it runs. Refreshed together with every
    /// snapshot query — cheap, unprivileged, and never a poll of its own.
    pub(crate) hw_setup_state: Option<crate::hwsetup::ServiceSetupState>,
    /// Pre-rebrand service registration presence from the latest explicit
    /// snapshot worker. `false` means either absent or not yet refreshed —
    /// never proof of absence before the first worker completes.
    pub(crate) hw_legacy_service_present: bool,
    pub(crate) hw_setup_op_in_progress: bool,
    pub(crate) hw_setup_progress: Option<crate::hwbootstrap::BootstrapProgress>,
    pub(crate) hw_setup_op_result: Option<Result<String, String>>,
    pub(crate) hw_rapl_reset_in_progress: bool,
    pub(crate) hw_rapl_reset_result: Option<Result<String, String>>,
    pub(crate) hw_fan_apply_in_progress: bool,
    pub(crate) hw_fan_apply_result: Option<(crate::config::FanModeConfig, Result<String, String>)>,
    hw_recovery_in_progress: bool,
    pub(crate) hw_recovery_result: Option<Result<String, String>>,
    /// Two-click confirmation arming for supervised recovery: the first
    /// click arms for five seconds, only the second click within the window
    /// spawns the operation. This is the UI expression of the dossier's
    /// explicit-user-confirmation requirement.
    pub(crate) hw_recovery_armed_until: Option<Instant>,

    // -- round-10 driver hub state ----------------------------------------------
    /// Immutable device scan snapshot; replaced wholesale on rescan/enrich.
    pub(crate) device_scan: Option<crate::devhealth::DeviceScan>,
    /// Graphics-driver/panel health verdict derived from the scan. Computed
    /// once per scan arrival — the analysis touches the registry and must
    /// never run per-frame.
    pub(crate) gfx_report: Option<crate::gfxhealth::GfxHealthReport>,
    /// Round-23 catalog driver fetch: in-flight guard, last progress event
    /// and terminal result for the devices-page rendering.
    pub(crate) gfx_fetch_in_progress: bool,
    pub(crate) gfx_fetch_progress: Option<(u64, Option<u64>)>,
    pub(crate) gfx_fetch_result: Option<Result<String, String>>,
    /// Round-24 factory-channel fetch: separate state so both channels can
    /// run without tearing each other's progress display.
    pub(crate) factory_fetch_in_progress: bool,
    pub(crate) factory_fetch_progress: Option<(u64, Option<u64>)>,
    pub(crate) factory_fetch_result: Option<Result<String, String>>,
    pub(crate) device_scan_error: Option<String>,
    pub(crate) device_scan_loading: bool,
    pub(crate) device_export_in_progress: bool,
    pub(crate) device_export_result: Option<Result<String, String>>,

    // -- round-10 hotkeys ---------------------------------------------------------
    /// Rebind handle of the registration thread; `None` only if spawning
    /// failed at startup (logged, feature honestly dead for the session).
    hotkey_handle: Option<crate::hotkeys::HotkeyHandle>,
    hotkey_rx: mpsc::Receiver<crate::hotkeys::HotkeyEvent>,
    /// Latest per-binding registration outcomes from the thread. External
    /// conflicts (combo owned by another application) surface here and the
    /// settings UI renders them per row — never silently dropped.
    pub(crate) hotkey_registration: Vec<(crate::hotkeys::HotkeyAction, Result<(), String>)>,
    /// Single-flight guard for the fan-override cycle worker: the press is
    /// coalesced while a query+apply roundtrip runs, matching every other
    /// blocking-IPC operation in the product.
    hotkey_fan_cycle_in_progress: bool,
    // -- round-10 per-app automation ------------------------------------------------
    /// The pure automation state machine — see appautomate.rs for the
    /// transition-only / manual-always-wins contract. Lives on the UI
    /// thread; all evaluations happen in the update loop.
    pub(crate) automation_automaton: crate::appautomate::Automaton,
    /// The foreground monitor thread — exists strictly while the feature
    /// is enabled, so a disabled feature costs literally nothing.
    automation_monitor: Option<crate::appautomate::ForegroundMonitor>,
    automation_tx: mpsc::Sender<crate::appautomate::SettledForeground>,
    automation_rx: mpsc::Receiver<crate::appautomate::SettledForeground>,
    /// Why the machine runs the mode it runs — the spec-mandated "why"
    /// indication. Reset to Manual by every manual switch; set to the
    /// rule evidence or the restore explanation on automation switches.
    pub(crate) mode_reason: crate::appautomate::ModeReason,

    // -- round-10 quick controls (panel radios/brightness/volume) --------------
    /// Which quick controls verifiably exist on this machine, indexed by
    /// `QuickControlKind::index`. Presence accumulates monotonically within
    /// the process: once seen, the row persists — later disappearance
    /// renders as an honest unavailable row rather than a vanishing one.
    pub(crate) quick_presence: [bool; 4],
    /// Write-in-flight flags per control, indexed likewise. Single-flight
    /// per control: a second click while the radio flip or slider write is
    /// still running is coalesced, which is also what enforces the
    /// brightness pacing hazard window across user gestures.
    pub(crate) quick_in_flight: [bool; 4],
    /// Latest quick-control write failure, attributed and timestamped.
    /// Rendered inline in the row subtitle for six seconds — write errors
    /// must reach the user who clicked, not just the log.
    pub(crate) quick_error: Option<(crate::syscontrol::QuickControlKind, String, Instant)>,

    // -- round-8 sleep UI state --------------------------------------------------
    /// Latest immutable forensics snapshot. Loading is event-driven (window
    /// opening plus durable sleep transitions), never a periodic background
    /// probe while the app is hidden.
    pub(crate) sleep_snapshot: Option<crate::sleepforensics::SleepForensicsSnapshot>,
    pub(crate) sleep_snapshot_error: Option<String>,
    pub(crate) sleep_snapshot_loading: bool,
    /// A durable sleep/remediation transition arrived while the previous
    /// immutable snapshot was still being assembled. Coalesce those
    /// invalidations into exactly one follow-up load; dropping them would
    /// leave the UI stale for an entire suspend/resume cycle.
    sleep_snapshot_refresh_pending: bool,
    /// Latest immutable active-battery runtime snapshot. Loading is
    /// event-driven (control-center open plus durable power/sleep transitions),
    /// never a hidden per-minute UI wake.
    pub(crate) battery_snapshot: Option<Arc<crate::batteryforensics::BatteryForensicsSnapshot>>,
    pub(crate) battery_snapshot_error: Option<String>,
    pub(crate) battery_snapshot_loading: bool,
    battery_snapshot_refresh_pending: bool,
    /// Product-mode truth shared with the battery monitor. The monitor treats
    /// it as context for correlation records; the app remains the single owner
    /// of mode derivation.
    battery_mode_state: Arc<Mutex<Option<Mode>>>,
    /// Area currently waiting on probe, UAC or the elevated helper. Only one
    /// remediation runs at a time: the writes are rare, serialized machine
    /// state transitions, and a single lane makes backup ownership obvious.
    pub(crate) sleep_remediation_in_progress: Option<crate::sleepremediate::RemediationArea>,
    pub(crate) sleep_remediation_status: Option<SleepRemediationUiStatus>,
    pub(crate) detailed_report_in_progress: bool,
    pub(crate) detailed_report_result:
        Option<Result<crate::sleepreport::DetailedReportResult, String>>,

    // -- windows ----------------------------------------------------------------
    pub(crate) widget: WidgetState,
    pub(crate) panel: Option<PanelState>,
    pub(crate) panel_anchor: Option<egui::Pos2>,
    pub(crate) settings: Option<SettingsState>,
    /// First-run wizard runtime state. The durable one-shot lifecycle lives
    /// in `config.onboarding`; this is only the currently open viewport and
    /// its pure navigation state.
    pub(crate) onboarding: Option<crate::onboarding::OnboardingState>,

    // -- widget live data (sampled at 1 Hz strictly while visible) -----------------
    pub(crate) widget_live: crate::widget::WidgetLive,
    widget_cpu: crate::sysmon::CpuSampler,
    widget_last_sample: Instant,

    // -- cross-viewport deferred actions -----------------------------------------
    /// Immediate viewports render nested inside the root pass; opening or
    /// closing other windows mid-render would re-enter the viewport
    /// machinery, so cross-window actions are flags consumed afterwards.
    pub(crate) panel_close_requested: bool,
    pub(crate) settings_close_requested: bool,
    pub(crate) open_settings_clicked: bool,
    pub(crate) toggle_widget_clicked: bool,
    pub(crate) settings_actions: Vec<SettingsAction>,

    // -- misc ----------------------------------------------------------------------
    pub(crate) lang: crate::i18n::Lang,
    pub(crate) last_tray_click_rect: Option<(f64, f64, f64, f64)>,
    config_file_stamp: Option<(u64, u64)>,
    pending_config_reload: Option<Instant>,
    status_message: Option<String>,
    /// Expiry bookkeeping for transient status messages: a consumer product
    /// must not show "Switching to Eco…" or "Eco active" forever. The
    /// snapshot/freshness pair detects content changes without touching the
    /// ~30 mutation sites; startup errors (backend unavailable, config
    /// warnings) begin sticky and expire only once replaced.
    status_snapshot: Option<String>,
    status_fresh_at: Option<Instant>,
    status_sticky: bool,
    exit_requested: bool,
}

impl ToolkitApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: ConfigStore,
        backend_result: Result<Arc<dyn PowerBackend>, String>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        crate::transparency::prepare_transparent_window_class(cc);
        cc.egui_ctx.set_visuals(dark_visuals());
        crate::fonts::install(&cc.egui_ctx);
        let (backend, backend_error) = match backend_result {
            Ok(backend) => (Some(backend), None),
            Err(err) => (None, Some(err)),
        };
        let initial_mode = backend.as_ref().and_then(|backend| backend.get_mode());

        let lang = crate::i18n::resolve(store.config.language);

        let (tx, rx) = mpsc::channel();
        let (backend_tx, backend_rx) = mpsc::channel();
        let (watcher_tx, watcher_rx) = mpsc::channel();
        crate::watcher::spawn(
            watcher_tx,
            cc.egui_ctx.clone(),
            Some(store.path().to_path_buf()),
        );
        // Lid open/close monitor (round 7): message-only window registered
        // for GUID_LIDSWITCH_STATE_CHANGE. Spawns unconditionally because the
        // cost is one thread and one hidden window; events are acted on only
        // when a custom lid action is configured.
        let (lid_tx, lid_rx) = mpsc::channel();
        crate::lid::spawn(lid_tx, cc.egui_ctx.clone());

        // Sleep/battery guardian measurement monitor. It is unconditional for
        // the same reason as the lid monitor: one hidden broadcast window and
        // no periodic polling. Recording endpoints costs milliseconds at an
        // already disruptive power transition and gives later drain statistics
        // live precision rather than relying only on the quantized event log.
        let (sleepmonitor_tx, sleepmonitor_rx) = mpsc::channel();
        let sleep_journal_path = store.path().with_file_name("sleep-journal.jsonl");
        crate::sleepmonitor::spawn(
            sleep_journal_path,
            store.path().to_path_buf(),
            sleepmonitor_tx,
            cc.egui_ctx.clone(),
        );

        // Active-battery runtime monitor. It owns only cheap power-state reads
        // while plugged in; the costlier brightness/foreground context is sampled
        // strictly on battery and reduced to one-minute durable records.
        let battery_journal_path = store
            .path()
            .with_file_name(crate::batteryjournal::BATTERY_JOURNAL_FILE_NAME);
        let battery_mode_state = Arc::new(Mutex::new(initial_mode));
        crate::batterymonitor::spawn(battery_journal_path, battery_mode_state.clone());

        // Boot convergence for a pinned 60 Hz lives in main.rs, BEFORE
        // eframe creates this process's GL context — a display-mode write
        // with live GL surfaces is precisely the round-30 fatality.
        // Global hotkeys (round 10): registration thread with the initial
        // effective binding set. Empty-by-default config means zero keys are
        // captured out of the box; rebinding flows through the handle on
        // every config edit/reload. On non-Windows the spawn is an honest
        // no-op and the settings UI renders the unsupported explanation.
        let (hotkey_tx, hotkey_rx) = mpsc::channel();
        let (initial_bindings, initial_dropped) = store.config.hotkeys.effective_bindings();
        if !initial_dropped.is_empty() {
            crate::logging::log_line(&format!(
                "hotkeys: internal duplicate conflicts at startup, dropped: {initial_dropped:?}"
            ));
        }
        let hotkey_handle = Some(crate::hotkeys::spawn_hotkeys(
            hotkey_tx,
            initial_bindings,
            cc.egui_ctx.clone(),
        ));

        // Per-app automation monitor (round 10, phase 5): the channel always
        // exists; the monitor thread spawns strictly when the feature is
        // enabled, so an opted-out install carries zero automation cost.
        // Rules are read live from config at each evaluation, so rule edits
        // never require a monitor restart — only the enable switch does.
        let (automation_tx, automation_rx) = mpsc::channel();

        // One-shot quick-control presence probe (round 10). The first
        // radio/brightness/volume probe pays ~640 ms of cold COM+WMI
        // initialization (measured) — far too slow to run synchronously at
        // panel open, and async-after-open growth breaks the tray anchoring
        // (the panel is bottom-anchored, so late rows push the window past
        // the screen edge). Probing once at startup means the presence bits
        // are virtually always settled before the first tray click. This
        // is a terminating worker, not a hidden periodic poll: zero idle
        // cost after completion.
        {
            let tx = backend_tx.clone();
            let egui_ctx = cc.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("minibook-toolkit-quick-presence".to_owned())
                .spawn(move || {
                    let snapshot = crate::syscontrol::read_snapshot();
                    let presence = [
                        snapshot.wifi.is_some(),
                        snapshot.bluetooth.is_some(),
                        snapshot.brightness.is_some(),
                        snapshot.volume.is_some(),
                    ];
                    crate::logging::log_line(&format!(
                        "quick control presence probe: wifi={} bt={} brightness={} volume={}",
                        presence[0], presence[1], presence[2], presence[3]
                    ));
                    let _ = tx.send(BackendEvent::QuickPresenceProbed { presence });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                crate::logging::log_line(&format!("quick presence probe spawn failed: {err}"));
            }
        }

        // The tray power-button menu expresses one action for both supply
        // branches. When the branches diverge (configurable per-branch in
        // settings since round 7) no tray item is checked — honest, because
        // the tray cannot represent that state.
        let uniform_tray_action = if store.config.power_button_action_ac
            == store.config.power_button_action_dc
        {
            store.config.power_button_action_ac
        } else {
            PowerButtonAction::SystemDefault
        };
        let tray = create_tray(
            cc.egui_ctx.clone(),
            initial_mode,
            store.config.show_widget,
            store.config.autostart,
            store.config.agent_mode,
            store.config.keep_screen_on,
            uniform_tray_action,
            lang,
            tx,
        )?;
        // winit/Windows can physically show a newly created window even when the
        // initial builder flag requested it hidden, while eframe's logical state
        // believes it is invisible and skips normal painting. Reasserting the
        // state after startup avoids that mismatch and is harmless when the
        // builder already honored it.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Visible(store.config.show_widget));
        // The initial window geometry suffers the same builder unreliability:
        // on this Windows/winit combination the requested inner size and
        // position are dropped during creation, so the window appears at a
        // Windows-chosen default placement covering most of the screen (the
        // translucent plate then dims the whole desktop). Reassert both after
        // startup. The size is additionally re-asserted on every logic pass
        // while the widget is visible — the window is fixed-size by design,
        // so reassertion can never fight the user — while the position is
        // asserted once per show because the user can drag the widget
        // afterwards and the drag persistence owns it from then on.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                WIDGET_SIZE[0],
                WIDGET_SIZE[1],
            )));
        if let (Some(x), Some(y)) = (store.config.widget_x, store.config.widget_y) {
            if x.is_finite() && y.is_finite() && x.abs() < 100_000.0 && y.abs() < 100_000.0 {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
            }
        }

        let mut status_message = backend_error
            .as_ref()
            .map(|err| format!("Backend unavailable: {err}"));
        if let Some(warning) = store.load_warning() {
            crate::logging::log_line(warning);
            status_message = Some(warning.to_owned());
        }

        let config_file_stamp = config_stamp(store.path());
        let rapl_startup_pending = store.config.hardware.rapl_control_enabled
            || store.config.hardware.any_fan_control();

        let mut app = Self {
            widget: WidgetState::new(store.config.show_widget),
            store,
            backend,
            backend_error,
            tray: Some(tray),
            rx,
            backend_tx,
            backend_rx,
            watcher_rx,
            lid_rx,
            sleepmonitor_rx,
            egui_ctx: cc.egui_ctx.clone(),
            switch_in_progress: false,
            queued_mode: None,
            refresh_in_progress: false,
            mode_revision: 0,
            effective_mode: initial_mode,
            switching_to: None,
            es_effective: None,
            effective_overlay: None,
            active_scheme_guid: None,
            rapl_startup_pending,
            lid_op_in_progress: false,
            lid_resolver_op_in_progress: false,
            power_button_op_in_progress: false,
            rtcwake_op_in_progress: false,
            throttlestop_op_in_progress: false,
            throttlestop_status: None,
            hw_snapshot: None,
            hw_snapshot_error: None,
            sysinfo_cache: None,
            hw_snapshot_loading: false,
            hw_setup_state: None,
            hw_legacy_service_present: false,
            hw_setup_op_in_progress: false,
            hw_setup_progress: None,
            hw_setup_op_result: None,
            hw_rapl_reset_in_progress: false,
            hw_rapl_reset_result: None,
            hw_fan_apply_in_progress: false,
            hw_fan_apply_result: None,
            hw_recovery_in_progress: false,
            hw_recovery_result: None,
            hw_recovery_armed_until: None,
            device_scan: None,
            gfx_report: None,
            gfx_fetch_in_progress: false,
            gfx_fetch_progress: None,
            gfx_fetch_result: None,
            factory_fetch_in_progress: false,
            factory_fetch_progress: None,
            factory_fetch_result: None,
            device_scan_error: None,
            device_scan_loading: false,
            device_export_in_progress: false,
            device_export_result: None,
            hotkey_handle,
            hotkey_rx,
            hotkey_registration: Vec::new(),
            hotkey_fan_cycle_in_progress: false,
            automation_automaton: crate::appautomate::Automaton::default(),
            automation_monitor: None,
            automation_tx,
            automation_rx,
            mode_reason: crate::appautomate::ModeReason::Manual,
            quick_presence: [false; 4],
            quick_in_flight: [false; 4],
            quick_error: None,
            sleep_snapshot: None,
            sleep_snapshot_error: None,
            sleep_snapshot_loading: false,
            sleep_snapshot_refresh_pending: false,
            battery_snapshot: None,
            battery_snapshot_error: None,
            battery_snapshot_loading: false,
            battery_snapshot_refresh_pending: false,
            battery_mode_state,
            sleep_remediation_in_progress: None,
            sleep_remediation_status: None,
            detailed_report_in_progress: false,
            detailed_report_result: None,
            panel: None,
            panel_anchor: None,
            settings: None,
            onboarding: None,
            widget_live: crate::widget::WidgetLive::default(),
            widget_cpu: crate::sysmon::CpuSampler::default(),
            widget_last_sample: Instant::now() - Duration::from_secs(2),
            panel_close_requested: false,
            settings_close_requested: false,
            open_settings_clicked: false,
            toggle_widget_clicked: false,
            settings_actions: Vec::new(),
            lang,
            last_tray_click_rect: None,
            config_file_stamp,
            pending_config_reload: None,
            status_sticky: status_message.is_some(),
            status_snapshot: status_message.clone(),
            status_fresh_at: status_message.as_ref().map(|_| Instant::now()),
            status_message,
            exit_requested: false,
        };
        // Genuine first-run onboarding. The decision uses the load-time
        // installation evidence captured before the initial config file was
        // created, plus the durable lifecycle state; a migrated power-mode
        // config therefore never triggers it. Validation screenshots of
        // other surfaces suppress it explicitly so one env pair is enough to
        // capture a clean panel/settings/window state.
        let validation_surface = validation_surface();
        let suppress_for_validation = validation_safe_mode()
            && validation_surface.as_deref().is_some_and(|surface| surface != "onboarding");
        if !suppress_for_validation
            && crate::onboarding::should_auto_open(
                app.store.is_fresh_install(),
                app.store.config.onboarding.status,
            )
        {
            app.open_onboarding();
        }
        if validation_safe_mode() {
            match validation_surface.as_deref() {
                Some("panel") => app.open_panel(&cc.egui_ctx),
                Some("settings") => app.open_settings(),
                Some("settings-powerbutton") => {
                    app.open_settings();
                    if let Some(state) = app.settings.as_mut() {
                        state.section = crate::settings::Section::PowerButton;
                    }
                }
                Some("settings-panelwidget") => {
                    app.open_settings();
                    if let Some(state) = app.settings.as_mut() {
                        state.section = crate::settings::Section::Widget;
                    }
                }
                Some("settings-sleep") => {
                    app.open_settings();
                    if let Some(state) = app.settings.as_mut() {
                        state.section = crate::settings::Section::SleepBattery;
                    }
                }
                Some("widget") => app.set_widget_visible(&cc.egui_ctx, true),
                Some("onboarding") => app.open_onboarding(),
                Some("panel-settings") => {
                    app.open_panel(&cc.egui_ctx);
                    app.open_settings();
                }
                Some(other) => crate::logging::log_line(&format!(
                    "validation safe mode: unknown surface '{other}', opening none"
                )),
                None => {}
            }
        }
        app.reassert_power_toggles_at_startup();
        app.reconfigure_automation_monitor();
        Ok(app)
    }

    /// Monitor lifecycle for the per-app automation (round 10, phase 5).
    /// The thread exists strictly while the feature is enabled on Windows;
    /// toggling the settings switch or reloading the config re-converges
    /// here. Disabling also disengages the automaton quietly — turning the
    /// feature off is itself a manual act, so nothing is restored. Rule
    /// edits intentionally do NOT converge here: rules are read live at
    /// every evaluation, so edits apply on the next settled foreground
    /// situation with no thread restart.
    fn reconfigure_automation_monitor(&mut self) {
        // No backend gate: backend absence is itself a degraded state with a
        // visible error, and the engagement bookkeeping must stay correct
        // through backend reinitialization. The monitor cost is microscopic
        // and bounded; missing transitions would corrupt the state machine.
        let should_run = cfg!(windows) && self.store.config.automation.enabled;
        let running = self.automation_monitor.is_some();
        if should_run == running {
            return;
        }
        if should_run {
            let monitor = crate::appautomate::spawn_foreground_monitor(
                self.automation_tx.clone(),
                self.egui_ctx.clone(),
                std::time::Duration::from_secs(2),
            );
            match monitor {
                Some(monitor) => {
                    crate::logging::log_line("automation: foreground monitor started");
                    self.automation_monitor = Some(monitor);
                }
                None => {
                    crate::logging::log_line("automation: monitor thread failed to spawn");
                    self.automation_monitor = None;
                }
            }
        } else {
            crate::logging::log_line("automation: foreground monitor stopped");
            self.automation_monitor = None;
            self.automation_automaton.disengage();
        }
    }

    /// One settled foreground evaluation from the monitor. The automaton
    /// decides; any resulting switch rides the standard machinery through
    /// apply_mode_inner with the automation reason recorded first — the
    /// manual path is deliberately NOT taken here.
    fn process_automation_event(&mut self, settled: crate::appautomate::SettledForeground) {
        // Transitions are rare by design (settled process changes only), so
        // one trace line per event is diagnostic value without log noise:
        // the difference between "monitor never reported" and "rule did
        // not match" is exactly the split support needs.
        crate::logging::log_line(&format!(
            "automation: settled foreground {:?} (enabled={})",
            settled.process, self.store.config.automation.enabled
        ));
        if !self.store.config.automation.enabled {
            return;
        }
        let (rules, _) = self.store.config.automation.effective_rules();
        let request = self.automation_automaton.foreground(
            settled.process.as_deref(),
            &rules,
            self.effective_mode,
        );
        let Some(request) = request else {
            return;
        };
        match request {
            crate::appautomate::SwitchRequest::Apply { mode, process } => {
                crate::logging::log_line(&format!(
                    "automation: rule {} in foreground; applying {}",
                    process,
                    mode.label()
                ));
                self.mode_reason = crate::appautomate::ModeReason::AutomationRule { process };
                self.apply_mode_inner(mode);
            }
            crate::appautomate::SwitchRequest::Restore { mode } => {
                crate::logging::log_line(&format!(
                    "automation: rule disengaged; restoring baseline {}",
                    mode.label()
                ));
                self.mode_reason = crate::appautomate::ModeReason::AutomationRestore;
                self.apply_mode_inner(mode);
            }
        }
    }

    /// Startup re-assertion of the two independent power toggles. The
    /// execution-state half is dynamic and dies with the process, so it is
    /// re-applied on this (long-lived UI) thread at every start. The
    /// persistent LIDACTION/STANDBYIDLE half converges through the same
    /// worker machinery the toggles use: enabled agent mode rewrites and
    /// re-captures idempotently, while a leftover backup with agent mode off
    /// means an interrupted restore that is completed now.
    fn reassert_power_toggles_at_startup(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line(
                "validation safe mode: startup power-setting convergence and execution-state assertions skipped",
            );
            return;
        }
        if self.store.config.agent_mode || self.store.config.keep_screen_on {
            if let Err(err) = crate::execstate::apply(
                self.store.config.agent_mode,
                self.store.config.keep_screen_on,
            ) {
                self.status_message = Some(format!("Power assertions unavailable: {err}"));
            }
        }
        self.start_lid_op();
        self.start_power_button_op();
        // Round 7: the unified lid resolver converges its own backup state.
        // A legacy migrated backup with no current lid management completes
        // its interrupted restore here; managed intents rewrite idempotently.
        self.start_lid_resolver_op();
        // Round 8: the guardian's wake timers depend on RTCWAKE. Converge it
        // through the capture/backup/apply state machine before trusting any
        // future suspend arming; a leftover backup with disabled thresholds is
        // an interrupted restore and is completed here.
        self.start_rtcwake_op();
    }

    /// Open or focus the main control-center window. This is the left-click
    /// tray action: the primary path must lead to the document window users
    /// expect, not hide it behind a flyout icon. Repeated clicks focus the
    /// already-open window instead of looking dead.
    pub(crate) fn open_control_center(&mut self, ctx: &egui::Context) {
        if self.panel.is_some() {
            self.close_panel(ctx);
        }
        if self.settings.is_none() {
            self.open_settings();
        }
        let viewport = egui::ViewportId::from_hash_of(crate::settings::SETTINGS_VIEWPORT_ID);
        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
    }

    /// Open the rendering-independent native menu. The custom panel is the
    /// normal right-click surface, but it must never become the only way to
    /// reach core operations: Shift+right-click and the render-failure
    /// watchdog both land here. The native menu runs a modal nested loop and
    /// returns only after it closes.
    pub(crate) fn open_native_menu(&mut self, ctx: &egui::Context) {
        if self.panel.is_some() {
            self.close_panel(ctx);
        }
        #[cfg(windows)]
        crate::wintray::watch_menu_and_restore_focus();
        if let Some(tray) = self.tray.as_ref() {
            crate::logging::log_line("native menu fallback: opening");
            tray.show_native_menu();
            crate::logging::log_line("native menu fallback: closed");
        } else {
            crate::logging::log_line("native menu requested while the tray controller is absent");
        }
    }

    /// Rebuild a missing shell registration after the recovery worker wakes us.
    /// The worker probes cheaply in the background; this second probe immediately
    /// before the rebuild prevents a delayed duplicate request from deleting a
    /// registration that recovered in the meantime. Validation safe mode is
    /// excluded because multiple validation/production instances make shell
    /// registration ownership ambiguous by design.
    fn recover_tray_registration(&mut self) {
        #[cfg(windows)]
        {
            if crate::config::validation_safe_mode() {
                return;
            }
            let guid = crate::tray::effective_tray_icon_guid();
            if crate::tray::shell_registration_present(guid) {
                return;
            }
            if let Some(tray) = &mut self.tray {
                crate::logging::log_line("tray shell registration still missing; rebuilding");
                if let Err(err) = tray.recover_registration() {
                    crate::logging::log_line(&format!("tray registration rebuild failed: {err}"));
                }
            } else {
                crate::logging::log_line(
                    "tray registration recovery requested while controller is absent",
                );
            }
        }
    }

    fn process_command(&mut self, ctx: &egui::Context, command: TrayCommand) {
        match command {
            TrayCommand::SetMode(mode) => self.apply_mode(mode),
            TrayCommand::RefreshMode => self.refresh_mode(),
            TrayCommand::TogglePanel => self.toggle_panel(ctx),
            TrayCommand::ClosePanel => self.close_panel(ctx),
            TrayCommand::ToggleWidget => self.set_widget_visible(ctx, !self.widget.visible),
            TrayCommand::OpenSettings => self.open_control_center(ctx),
            TrayCommand::OpenNativeMenu => self.open_native_menu(ctx),
            TrayCommand::RecoverRegistration => self.recover_tray_registration(),
            TrayCommand::ToggleAutostart => self.toggle_autostart(),
            TrayCommand::ToggleAgentMode => self.set_agent_mode(!self.store.config.agent_mode),
            TrayCommand::ToggleKeepScreenOn => {
                self.set_keep_screen_on(!self.store.config.keep_screen_on)
            }
            TrayCommand::DisplayOffNow => self.display_off_now(),
            TrayCommand::SetPowerButtonAction(action) => self.set_power_button_action(action),
            TrayCommand::ConfigureThrottleStop => self.configure_throttlestop(),
            TrayCommand::OpenConfig => self.open_config(),
            TrayCommand::TrayClickRect { x, y, w, h } => {
                self.last_tray_click_rect = Some((x, y, w, h));
            }
            TrayCommand::About => {
                self.widget.about_open = true;
                self.set_widget_visible(ctx, true);
                self.resize_window(ctx);
            }
            TrayCommand::Exit => self.request_exit(ctx),
        }
    }

    /// Manual mode entry point — every tray/panel/widget/hotkey/lid-action
    /// caller funnels through here. Two consequences beyond the switch
    /// itself: the per-app automation yields instantly and unconditionally
    /// (manual override always wins, round-10 phase-5 contract), and the
    /// "why this mode" reason resets to Manual.
    pub(crate) fn apply_mode(&mut self, mode: Mode) {
        self.automation_automaton.manual_mode();
        self.mode_reason = crate::appautomate::ModeReason::Manual;
        self.apply_mode_inner(mode);
    }

    /// The switch machinery without the manual-override bookkeeping. The
    /// ONLY legitimate non-manual caller is the per-app automation, which
    /// sets its own reason before delegating here.
    fn apply_mode_inner(&mut self, mode: Mode) {
        if self.backend.is_none() {
            let err = self
                .backend_error
                .clone()
                .unwrap_or_else(|| "backend is not initialized".to_owned());
            self.status_message = Some(format!("Cannot switch: {err}"));
            return;
        }

        if self.switch_in_progress {
            // Coalesce bursts of clicks instead of racing concurrent writes to
            // the power service. The latest request is the user's final intent.
            self.queued_mode = Some(mode);
            self.switching_to = Some(mode);
            let strings = crate::i18n::strings(self.lang);
            self.status_message = Some(format!(
                "{} {}…",
                strings.status_switching,
                mode.label()
            ));
            return;
        }
        self.start_mode_switch(mode);
    }

    fn start_mode_switch(&mut self, mode: Mode) {
        let Some(backend) = self.backend.as_ref().map(Arc::clone) else {
            return;
        };
        self.mode_revision = self.mode_revision.wrapping_add(1);
        self.switch_in_progress = true;
        self.switching_to = Some(mode);
        let strings = crate::i18n::strings(self.lang);
        self.status_message = Some(format!("{} {mode}…", strings.status_switching));

        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        // Captured now, on the UI thread that owns the config: the worker only
        // receives the immutable decision. Applying the preference is part of
        // this one switch — never a continuous enforcement.
        let es_preference = if validation_safe_mode() {
            crate::config::EnergySaverPreference::None
        } else {
            self.store.config.modes.preference_for(mode)
        };
        // Captured now on the UI thread with the rest of the immutable switch
        // decision: the worker never reads live config. Validation safe mode
        // strips every machine-hardware side effect while keeping the UI
        // state machine itself real.
        let hardware = if validation_safe_mode() {
            crate::config::HardwareConfig::default()
        } else {
            self.store.config.hardware
        };
        let thread_name = format!("minibook-toolkit-switch-{mode}");
        let spawn_result = thread::Builder::new().name(thread_name).spawn(move || {
            let started = Instant::now();
            // D10 batch ordering: the energy-saver WNF publication is
            // effectively instant (~0.05 ms locally) but the system applies
            // it asynchronously over the following tens of milliseconds. By
            // publishing BEFORE the scheme/overlay writes, that asynchronous
            // processing overlaps the slow power-service round trips instead
            // of trailing them — measured desync shrinks by the overlay write
            // duration. If the mode never engages, the inverse preference is
            // published as a best-effort undo so a failed switch leaves no
            // energy-saver side effect behind.
            use crate::config::EnergySaverPreference;
            let early_report = match es_preference {
                EnergySaverPreference::None => None,
                pref => Some(crate::energysaver::apply_preference(pref)),
            };
            let result = backend.set_mode(mode).map_err(|err| err.to_string());
            // RAPL ownership rides the mode switch atomically from the user's
            // perspective: one click, one worker, one completion report. It
            // only runs when the scheme switch actually engaged — a failed
            // switch must leave no hardware side effects behind anywhere.
            let rapl = if result.is_ok() {
                rapl_apply_task(mode, &hardware)
            } else {
                None
            };
            // Fan ownership is part of the same atomic mode switch: the
            // per-mode intent (including Auto-as-release) is asserted right
            // after the power limits, in the same worker, before the single
            // completion report. Independent of the RAPL master enable —
            // the features are separately opt-in. Like RAPL, it only runs
            // when the scheme switch actually engaged.
            let fan = if result.is_ok() && hardware.any_fan_control() {
                Some(
                    crate::hwclient::set_fan_mode(hardware.fan_for(mode).to_wire())
                        .map_err(|error| error.to_string()),
                )
            } else {
                None
            };
            let elapsed = started.elapsed();
            let energy_saver = match (result.is_ok(), early_report, es_preference) {
                (true, report, _) => report,
                (false, Some(report), EnergySaverPreference::On) if report.outcome == crate::energysaver::ApplyOutcome::Written => {
                    // Best-effort undo: the mode never engaged, so its
                    // energy-saver side effect must not survive either.
                    let _ = crate::energysaver::apply_preference(EnergySaverPreference::Off);
                    Some(report)
                }
                (false, Some(report), EnergySaverPreference::Off) if report.outcome == crate::energysaver::ApplyOutcome::Written => {
                    let _ = crate::energysaver::apply_preference(EnergySaverPreference::On);
                    Some(report)
                }
                (false, report, _) => report,
            };
            let _ = tx.send(BackendEvent::SwitchFinished {
                mode,
                result,
                elapsed,
                energy_saver,
                rapl,
                fan,
            });
            egui_ctx.request_repaint();
        });
        if let Err(err) = spawn_result {
            self.switch_in_progress = false;
            self.switching_to = None;
            self.status_message = Some(format!("Could not start switch worker: {err}"));
            crate::logging::log_line(&format!("switch worker spawn failed: {err}"));
        }
    }

    fn refresh_mode(&mut self) {
        let Some(backend) = self.backend.as_ref().map(Arc::clone) else {
            return;
        };
        if self.refresh_in_progress || self.switch_in_progress {
            return;
        }
        self.refresh_in_progress = true;
        let revision = self.mode_revision;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-refresh".to_owned())
            .spawn(move || {
                let mode = backend.get_mode();
                #[cfg(windows)]
                let scheme_guid = crate::backend::windows::active_scheme_guid_string().ok();
                #[cfg(not(windows))]
                let scheme_guid = None;
                let _ = tx.send(BackendEvent::RefreshFinished {
                    mode,
                    scheme_guid,
                    revision,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.refresh_in_progress = false;
            crate::logging::log_line(&format!("refresh worker spawn failed: {err}"));
        }
    }

    /// One-shot startup enforcement of the configured per-mode RAPL profile.
    /// Runs exactly once per session, only when the refresh-established mode
    /// is a real product mode (never for a foreign/custom scheme — guessing a
    /// profile for a scheme the user manages elsewhere would be invention)
    /// and only while no user switch is in flight. The apply itself is a
    /// small blocking IPC, so it runs on a named worker like every other
    /// backend operation.
    fn maybe_spawn_startup_rapl(&mut self, refreshed_mode: Option<Mode>) {
        if !self.rapl_startup_pending || self.switch_in_progress {
            return;
        }
        let Some(mode) = refreshed_mode else {
            return;
        };
        self.rapl_startup_pending = false;
        let hardware = self.store.config.hardware;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-rapl-startup".to_owned())
            .spawn(move || {
                let mut reported = false;
                if let Some(result) = rapl_apply_task(mode, &hardware) {
                    let _ = tx.send(BackendEvent::RaplApplyFinished { mode, result });
                    reported = true;
                }
                // Fan startup enforcement rides the same one-shot worker:
                // the service deliberately does not remember user intent
                // across restarts, so the UI-side owner re-asserts it. The
                // current mode's intent is sent even when it is Auto whenever
                // any mode carries fan control at all: a previous session may
                // have ended while owning manual control, and Auto is then
                // the release the user means. With every mode on Auto no fan
                // IPC ever happens — the feature is fully off.
                if hardware.any_fan_control() {
                    let fan_mode = hardware.fan_for(mode);
                    let result = crate::hwclient::set_fan_mode(fan_mode.to_wire())
                        .map_err(|error| error.to_string());
                    let _ = tx.send(BackendEvent::HwFanApplyFinished {
                        mode: fan_mode,
                        result,
                    });
                    reported = true;
                }
                if reported {
                    egui_ctx.request_repaint();
                }
            });
        if let Err(err) = spawn_result {
            crate::logging::log_line(&format!("rapl startup worker spawn failed: {err}"));
        }
    }

    /// Query the hardware service snapshot for the settings UI. Guarded
    /// single-flight: a service that is slow or absent must never stack
    /// workers. Runs only on explicit triggers (section visit, post-action,
    /// manual refresh) — there is no hidden periodic polling.
    pub(crate) fn request_hw_snapshot(&mut self) {
        if self.hw_snapshot_loading {
            return;
        }
        self.hw_snapshot_loading = true;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-hw-snapshot".to_owned())
            .spawn(move || {
                let result = (|| {
                    let identity = crate::hwclient::identity()
                        .map_err(|error| error.to_string())?;
                    let capabilities = crate::hwclient::capabilities()
                        .map_err(|error| error.to_string())?;
                    let fan = crate::hwclient::fan_state().map_err(|error| error.to_string())?;
                    Ok(HwUiSnapshot { identity, capabilities, fan })
                })();
                let setup = crate::hwsetup::detect_setup_state();
                let legacy_service_present = crate::hwsetup::legacy_service_present();
                let _ = tx.send(BackendEvent::HwSnapshotFinished {
                    result,
                    setup,
                    legacy_service_present,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hw_snapshot_loading = false;
            crate::logging::log_line(&format!("hw snapshot worker spawn failed: {err}"));
        }
    }

    /// Round-10 driver hub scan. Single-flight worker: stage A (fast
    /// presence/problem pass) ships as its own event, then the same worker
    /// runs the slower driver-metadata enrichment and ships a second event.
    /// Triggered by section visits and the manual rescan button — never a
    /// hidden periodic poll.
    pub(crate) fn request_device_scan(&mut self) {
        if self.device_scan_loading {
            return;
        }
        self.device_scan_loading = true;
        self.device_scan_error = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-device-scan".to_owned())
            .spawn(move || {
                match crate::devhealth::scan_fast() {
                    Ok(scan) => {
                        let _ = tx.send(BackendEvent::DeviceScanFinished { result: Ok(scan.clone()) });
                        egui_ctx.request_repaint();
                        // Stage B trails by design: the signed-driver table
                        // costs ~4-5 s measured and must not gate first paint.
                        let enriched = crate::devhealth::enrich_drivers(scan);
                        let _ = tx.send(BackendEvent::DeviceEnrichFinished { scan: enriched });
                    }
                    Err(error) => {
                        let _ = tx.send(BackendEvent::DeviceScanFinished { result: Err(error) });
                    }
                }
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.device_scan_loading = false;
            crate::logging::log_line(&format!("device scan worker spawn failed: {err}"));
        }
    }

    /// Round-23: fetch the curated known-stable graphics driver from the
    /// Microsoft Update Catalog, SHA-256-verified, into the user's Downloads
    /// folder. Runs on a worker; progress rides backend events. Nothing here
    /// installs anything — the artifact lands for the explicitly consented
    /// install step.
    pub(crate) fn fetch_stable_gfx_driver(&mut self) {
        if self.gfx_fetch_in_progress {
            return;
        }
        self.gfx_fetch_in_progress = true;
        self.gfx_fetch_result = None;
        self.gfx_fetch_progress = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-gfx-fetch".to_owned())
            .spawn(move || {
                let result = fetch_stable_gfx_driver_impl(&tx, &egui_ctx);
                let _ = tx.send(BackendEvent::GfxDriverFetchFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.gfx_fetch_in_progress = false;
            crate::logging::log_line(&format!("gfx fetch worker spawn failed: {err}"));
        }
    }

    /// Round-24 factory channel — same worker shape as the catalog fetch.
    pub(crate) fn fetch_factory_package(&mut self) {
        if self.factory_fetch_in_progress {
            return;
        }
        self.factory_fetch_in_progress = true;
        self.factory_fetch_result = None;
        self.factory_fetch_progress = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-factory-fetch".to_owned())
            .spawn(move || {
                let result = fetch_factory_package_impl(&tx, &egui_ctx);
                let _ = tx.send(BackendEvent::FactoryFetchFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.factory_fetch_in_progress = false;
            crate::logging::log_line(&format!("factory fetch worker spawn failed: {err}"));
        }
    }

    /// Export the driver-hub report. Runs on a worker because the write plus
    /// shell-open must never block input; the scan snapshot it renders is
    /// cloned at spawn time so a rescan during export cannot tear the data.
    pub(crate) fn export_device_report(&mut self) {
        if self.device_export_in_progress {
            return;
        }
        let Some(scan) = self.device_scan.clone() else {
            self.device_export_result = Some(Err("no scan data yet".to_owned()));
            return;
        };
        self.device_export_in_progress = true;
        self.device_export_result = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-device-report".to_owned())
            .spawn(move || {
                let result = export_device_report_impl(&scan);
                let _ = tx.send(BackendEvent::DeviceReportFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.device_export_in_progress = false;
            crate::logging::log_line(&format!("device report worker spawn failed: {err}"));
        }
    }

    /// Deploy or remove the hardware service behind one user-consented UAC
    /// elevation. ShellExecute blocks behind consent, so the whole operation
    /// lives on a worker; completion refreshes the snapshot because the
    /// operational truth (the pipe) is what the controls degrade on.
    pub(crate) fn hw_setup_op(&mut self, deploy: bool) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: service deploy/remove skipped");
            return;
        }
        if self.hw_setup_op_in_progress {
            return;
        }
        self.hw_setup_op_in_progress = true;
        self.hw_setup_progress = None;
        self.hw_setup_op_result = None;
        crate::logging::log_line(&format!(
            "hardware service {} requested from settings",
            if deploy { "deploy" } else { "removal" }
        ));
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-hw-setup".to_owned())
            .spawn(move || {
                let result = if deploy {
                    let progress_tx = tx.clone();
                    let progress_ctx = egui_ctx.clone();
                    crate::hwsetup::deploy_with_elevation_progress(move |progress| {
                        let _ = progress_tx.send(BackendEvent::HwSetupProgress { progress });
                        progress_ctx.request_repaint();
                    })
                } else {
                    crate::hwsetup::remove_with_elevation()
                };
                let _ = tx.send(BackendEvent::HwSetupOpFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hw_setup_op_in_progress = false;
            crate::logging::log_line(&format!("hw setup worker spawn failed: {err}"));
        }
    }

    /// Reset the machine's power limits to the captured stock baseline. This
    /// is the user's explicit undo for every RAPL write minibook-toolkit has ever
    /// made; the service verifies the readback either way.
    pub(crate) fn reset_rapl_to_stock(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: rapl reset skipped");
            return;
        }
        if self.hw_rapl_reset_in_progress {
            return;
        }
        self.hw_rapl_reset_in_progress = true;
        self.hw_rapl_reset_result = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-rapl-reset".to_owned())
            .spawn(move || {
                let result = crate::hwclient::reset_rapl_to_stock()
                    .map_err(|error| error.to_string());
                let _ = tx.send(BackendEvent::HwRaplResetFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hw_rapl_reset_in_progress = false;
            crate::logging::log_line(&format!("rapl reset worker spawn failed: {err}"));
        }
    }

    /// Apply a fan mode through the hardware service and persist the intent.
    /// Persisting happens BEFORE the worker spawns: the intent is the user's
    /// regardless of whether this particular machine accepts it right now,
    /// and startup enforcement re-asserts it next session either way.
    /// Persist one minibook-toolkit's fan intent. The atomic enforcement happens
    /// at mode switches and startup like every per-mode hardware setting;
    /// additionally, when the edited mode IS the currently effective one,
    /// the new intent applies immediately so the click is never a dead
    /// promise. Editing a non-current mode is pure config — correctly,
    /// because its hardware expression belongs to its own mode switch.
    pub(crate) fn apply_fan_mode(&mut self, mode: Mode, fan_mode: crate::config::FanModeConfig) {
        *self.store.config.hardware.fan_mut(mode) = fan_mode;
        self.save_config();
        // Validation safe mode must strip the hardware write here too —
        // the stripped-config mechanism only covers mode-switch workers,
        // while this path carries the live edit. Round-14 validation
        // session evidence: an unguarded click through this path did
        // reach the real service before the hole was closed.
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: fan apply hardware write skipped");
            return;
        }
        if self.effective_mode != Some(mode) || self.hw_fan_apply_in_progress {
            return;
        }
        self.hw_fan_apply_in_progress = true;
        self.hw_fan_apply_result = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-fan-apply".to_owned())
            .spawn(move || {
                let result = crate::hwclient::set_fan_mode(fan_mode.to_wire())
                    .map_err(|error| error.to_string());
                let _ = tx.send(BackendEvent::HwFanApplyFinished { mode: fan_mode, result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hw_fan_apply_in_progress = false;
            crate::logging::log_line(&format!("fan apply worker spawn failed: {err}"));
        }
    }

    /// Two-click armed supervised recovery. Returns whether this click was
    /// the confirming second one (used by the UI for honest labeling only).
    pub(crate) fn click_supervised_recovery(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: supervised recovery skipped");
            return;
        }
        let now = Instant::now();
        let armed = self
            .hw_recovery_armed_until
            .is_some_and(|until| now < until);
        if !armed {
            self.hw_recovery_armed_until = Some(now + Duration::from_secs(5));
            return;
        }
        self.hw_recovery_armed_until = None;
        if self.hw_recovery_in_progress {
            return;
        }
        self.hw_recovery_in_progress = true;
        self.hw_recovery_result = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-fan-recovery".to_owned())
            .spawn(move || {
                let result = crate::hwclient::supervised_fan_recovery()
                    .map_err(|error| error.to_string());
                let _ = tx.send(BackendEvent::HwRecoveryFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hw_recovery_in_progress = false;
            crate::logging::log_line(&format!("fan recovery worker spawn failed: {err}"));
        }
    }

    // -- round-10 quick-control writes -------------------------------------------
    // Shared shape: single-flight per control, spawn-per-action worker,
    // result over the backend channel with an explicit repaint. None of
    // these operations is hardware-whitelist work — radios/brightness/
    // volume are unprivileged documented OS surfaces (see syscontrol).

    /// Toggle a Wi-Fi/Bluetooth radio. The click is coalesced while a
    /// previous write for the same control runs: radio flips take ~1 s to
    /// propagate, and contradictory queued flips would be worse UX than a
    /// briefly non-repeating switch.
    pub(crate) fn start_quick_radio_write(&mut self, radio: crate::syscontrol::RadioKind, on: bool) {
        use crate::syscontrol::{QuickControlKind, RadioKind};
        let kind = match radio {
            RadioKind::WiFi => QuickControlKind::WiFi,
            RadioKind::Bluetooth => QuickControlKind::Bluetooth,
        };
        if self.quick_in_flight[kind.index()] {
            return;
        }
        self.quick_in_flight[kind.index()] = true;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-quick-radio".to_owned())
            .spawn(move || {
                let result = crate::syscontrol::set_radio_state(radio, on);
                crate::logging::log_line(&format!(
                    "quick radio write {radio:?} -> {on}: {}",
                    result.as_deref().unwrap_or("error")
                ));
                let _ = tx.send(BackendEvent::QuickControlFinished { kind, result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.quick_in_flight[kind.index()] = false;
            crate::logging::log_line(&format!("quick radio worker spawn failed: {err}"));
        }
    }

    /// Write a brightness/volume level. Only ever called from the panel's
    /// debounce flush, which owns pacing; this method enforces the
    /// single-flight half of the contract.
    pub(crate) fn start_quick_level_write(&mut self, kind: crate::syscontrol::QuickControlKind, percent: u32) {
        if self.quick_in_flight[kind.index()] {
            return;
        }
        self.quick_in_flight[kind.index()] = true;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-quick-level".to_owned())
            .spawn(move || {
                let result = match kind {
                    crate::syscontrol::QuickControlKind::Brightness => {
                        crate::syscontrol::write_brightness(percent)
                    }
                    _ => crate::syscontrol::write_volume(percent),
                };
                let _ = tx.send(BackendEvent::QuickControlFinished { kind, result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.quick_in_flight[kind.index()] = false;
            crate::logging::log_line(&format!("quick level worker spawn failed: {err}"));
        }
    }

    /// Toggle master mute (the volume icon click). Shares the volume
    /// control's in-flight slot: mute and level writes target the same
    /// endpoint object and must not interleave.
    pub(crate) fn start_quick_mute_write(&mut self, muted: bool) {
        let kind = crate::syscontrol::QuickControlKind::Volume;
        if self.quick_in_flight[kind.index()] {
            return;
        }
        self.quick_in_flight[kind.index()] = true;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-quick-mute".to_owned())
            .spawn(move || {
                let result = crate::syscontrol::write_mute(muted);
                let _ = tx.send(BackendEvent::QuickControlFinished { kind, result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.quick_in_flight[kind.index()] = false;
            crate::logging::log_line(&format!("quick mute worker spawn failed: {err}"));
        }
    }

    fn process_watcher_event(&mut self, event: WatchEvent) {
        // Validation safe mode owns an in-memory machine model. Real scheme,
        // overlay and energy-saver notifications would immediately overwrite
        // that model with the host machine's state and make screenshots lie
        // about what the validation backend did.
        if validation_safe_mode() {
            return;
        }
        match event {
            WatchEvent::ActiveScheme(guid) => {
                let previous = self.active_scheme_guid.clone();
                self.active_scheme_guid = Some(guid.clone());
                if previous.as_deref() == Some(guid.as_str()) {
                    return;
                }
                // Derive the honest exact mode. During our own switch the
                // watcher simply confirms the target a little early or late;
                // both directions converge to the same state.
                let mode = self.exact_mode_for_scheme(&guid);
                if mode != self.effective_mode {
                    crate::logging::log_line(&format!(
                        "active scheme changed externally or by switch confirmation: {guid} -> mode {}",
                        mode.map(|m| m.label()).unwrap_or("Custom")
                    ));
                }
                self.effective_mode = mode;
                self.update_tray_mode();
            }
            WatchEvent::EnergySaver(state) => {
                self.es_effective = state;
            }
            WatchEvent::EffectiveOverlay(overlay) => {
                self.effective_overlay = overlay;
            }
            WatchEvent::ConfigEdit => {
                // The watcher observed a config-file stamp change while the
                // app might be fully hidden (no other frames would happen).
                // `maybe_reload_config` — now running on every logic pass —
                // performs the actual self-write/foreign-edit distinction;
                // nothing else is needed here.
            }
        }
    }

    /// Exact-mode derivation against the configured scheme GUIDs. Kept as a
    /// method so watcher and refresh paths share one implementation.
    fn exact_mode_for_scheme(&self, guid: &str) -> Option<Mode> {
        let windows = &self.store.config.windows;
        let lower = guid.to_ascii_lowercase();
        for (mode, configured) in [
            (Mode::Eco, &windows.eco_scheme),
            (Mode::Normal, &windows.normal_scheme),
            (Mode::Max, &windows.max_scheme),
        ] {
            if let Some(configured) = configured {
                if configured.eq_ignore_ascii_case(&lower) {
                    return Some(mode);
                }
            }
        }
        None
    }

    fn process_backend_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::SwitchFinished {
                mode,
                result,
                elapsed,
                energy_saver,
                rapl,
                fan,
            } => {
                self.switch_in_progress = false;
                if self.switching_to == Some(mode) && self.queued_mode.is_none() {
                    self.switching_to = None;
                }
                match result {
                    Ok(()) => {
                        self.effective_mode = Some(mode);
                        if let Some(report) = &energy_saver {
                            // `Unsupported` is the documented Linux inert path
                            // and needs no per-switch noise; every other
                            // outcome — including the deliberate NotManaged of
                            // a `none` preference — is positive evidence in
                            // the log.
                            if report.outcome != crate::energysaver::ApplyOutcome::Unsupported {
                                crate::logging::log_line(&format!(
                                    "energy saver preference for {mode}: {}",
                                    report.describe()
                                ));
                            }
                        }
                        let hook_result =
                            crate::hooks::run_for_mode(&self.store.config.hooks, mode);
                        let strings = crate::i18n::strings(self.lang);
                        let mut message = format!("{} {}", mode.label(), strings.status_mode_active);
                        if let Err(err) = hook_result {
                            message.push_str(&format!("; hook failed: {err}"));
                            crate::logging::log_line(&format!("hook failure: {err}"));
                        }
                        if let Some(rapl_result) = rapl {
                            match rapl_result {
                                Ok(detail) => {
                                    crate::logging::log_line(&format!(
                                        "rapl per-mode apply for {mode}: {detail}"
                                    ));
                                }
                                Err(error) => {
                                    crate::logging::log_line(&format!(
                                        "rapl per-mode apply for {mode} failed: {error}"
                                    ));
                                    message.push_str(&format!("; RAPL: {error}"));
                                }
                            }
                        }
                        if let Some(fan_result) = fan {
                            match fan_result {
                                Ok(detail) => {
                                    crate::logging::log_line(&format!(
                                        "fan per-mode apply for {mode}: {detail}"
                                    ));
                                }
                                Err(error) => {
                                    crate::logging::log_line(&format!(
                                        "fan per-mode apply for {mode} failed/refused: {error}"
                                    ));
                                    message.push_str(&format!("; fan: {error}"));
                                }
                            }
                        }
                        crate::logging::log_line(&format!(
                            "switched to {} mode; backend set_mode+es elapsed {:.1} ms",
                            mode,
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message = Some(message);
                        self.update_tray_mode();
                    }
                    Err(err) => {
                        let message = format!("Could not switch to {mode}: {err}");
                        crate::logging::log_line(&message);
                        self.status_message = Some(message);
                        self.refresh_mode();
                    }
                }

                if let Some(next) = self.queued_mode.take() {
                    self.start_mode_switch(next);
                }
            }
            BackendEvent::RaplApplyFinished { mode, result } => {
                match result {
                    Ok(detail) => {
                        crate::logging::log_line(&format!(
                            "rapl startup enforcement for {mode}: {detail}"
                        ));
                    }
                    Err(error) => {
                        crate::logging::log_line(&format!(
                            "rapl startup enforcement for {mode} failed: {error}"
                        ));
                        self.status_message = Some(format!("RAPL startup apply: {error}"));
                    }
                }
            }
            BackendEvent::RefreshFinished {
                mode,
                scheme_guid,
                revision,
            } => {
                self.refresh_in_progress = false;
                // A refresh can overlap the beginning of a user-initiated
                // switch. Dropping stale generations prevents an old external
                // state from briefly overwriting the mode the user just chose.
                if revision != self.mode_revision {
                    return;
                }
                if let Some(guid) = scheme_guid {
                    self.active_scheme_guid = Some(guid);
                }
                self.maybe_spawn_startup_rapl(mode);
                if mode != self.effective_mode {
                    self.effective_mode = mode;
                }
                self.update_tray_mode();
            }
            BackendEvent::AgentCaptureFinished { captured } => {
                for err in &captured.errors {
                    crate::logging::log_line(&format!("agent capture: {err}"));
                }
                // Round 7: the capture is STANDBYIDLE-only. The LIDACTION
                // half belongs to the lid resolver chain, which runs in
                // parallel and owns the unified lid backup.
                let sleep_inserted = crate::agent::merge_backup(
                    &mut self.store.config.windows.agent_sleep_backup,
                    &captured.sleep,
                );
                crate::logging::log_line(&format!(
                    "agent capture: {} sleep schemes read, {sleep_inserted} new backup entries",
                    captured.sleep.len()
                ));
                self.save_config();
                // The apply phase writes zeros exactly to backup-covered
                // schemes: never to a scheme whose original value is unknown.
                let schemes: Vec<String> = self
                    .store
                    .config
                    .windows
                    .agent_sleep_backup
                    .keys()
                    .cloned()
                    .collect();
                if schemes.is_empty() {
                    self.lid_op_in_progress = false;
                    let message =
                        "Agent mode: no values could be captured; schemes untouched".to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_lid_ops_if_needed(true);
                } else {
                    self.spawn_lid_apply(schemes);
                }
            }
            BackendEvent::LidApplyFinished { result, elapsed } => {
                self.lid_op_in_progress = false;
                match &result {
                    Ok(()) => {
                        crate::logging::log_line(&format!(
                            "agent mode apply finished in {:.1} ms",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(strings.status_agent_on.to_owned());
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("agent apply failed: {err}"));
                        self.status_message = Some(format!("Agent mode writes failed: {err}"));
                    }
                }
                self.continue_lid_ops_if_needed(true);
            }
            BackendEvent::LidRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.lid_op_in_progress = false;
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "agent restore: scheme {scheme} no longer exists; dropping backup entries"
                    ));
                    self.store.config.windows.agent_sleep_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.agent_sleep_backup.clear();
                        crate::logging::log_line(&format!(
                            "agent mode restore finished in {:.1} ms; backups cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(strings.status_agent_off.to_owned());
                    }
                    Err(err) => {
                        // The backup is deliberately kept: the next startup's
                        // convergence logic retries the incomplete restore.
                        crate::logging::log_line(&format!("agent restore incomplete: {err}"));
                        self.status_message = Some(format!("Agent restore incomplete: {err}"));
                    }
                }
                self.save_config();
                self.continue_lid_ops_if_needed(false);
            }
            BackendEvent::PowerButtonCaptureFinished {
                branches,
                captured,
                errors,
            } => {
                for err in &errors {
                    crate::logging::log_line(&format!("power-button capture: {err}"));
                }
                let inserted = crate::power_button::merge_backup(
                    &mut self.store.config.windows.power_button_backup,
                    &captured,
                );
                crate::logging::log_line(&format!(
                    "power-button capture for AC={} DC={}: {} schemes read, {inserted} new backup entries",
                    branches.0.menu_label(),
                    branches.1.menu_label(),
                    captured.len()
                ));
                self.save_config();
                // Apply only to backup-covered schemes. A setting whose original
                // value could not be captured is never written, because it could
                // not be restored by System default later.
                let schemes: Vec<String> = self
                    .store
                    .config
                    .windows
                    .power_button_backup
                    .keys()
                    .cloned()
                    .collect();
                if schemes.is_empty() {
                    self.power_button_op_in_progress = false;
                    let message =
                        "Power button action: no values could be captured; schemes untouched"
                            .to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_power_button_ops_if_needed(branches);
                } else {
                    self.spawn_power_button_apply(schemes, branches);
                }
            }
            BackendEvent::PowerButtonApplyFinished {
                branches,
                result,
                elapsed,
            } => {
                self.power_button_op_in_progress = false;
                match &result {
                    Ok(()) => {
                        crate::logging::log_line(&format!(
                            "power-button action AC={} DC={} apply finished in {:.1} ms",
                            branches.0.menu_label(),
                            branches.1.menu_label(),
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message = Some(format!(
                            "Power button action: {} (AC) / {} (battery)",
                            branches.0.menu_label(),
                            branches.1.menu_label()
                        ));
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("power-button apply failed: {err}"));
                        self.status_message = Some(format!("Power button writes failed: {err}"));
                    }
                }
                self.continue_power_button_ops_if_needed(branches);
            }
            BackendEvent::PowerButtonRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.power_button_op_in_progress = false;
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "power-button restore: scheme {scheme} no longer exists; dropping backup entry"
                    ));
                    self.store.config.windows.power_button_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.power_button_backup.clear();
                        crate::logging::log_line(&format!(
                            "power-button restore finished in {:.1} ms; backup cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some("Power button action: system default restored".to_owned());
                    }
                    Err(err) => {
                        // Keep the backup for the next startup convergence retry.
                        crate::logging::log_line(&format!(
                            "power-button restore incomplete: {err}"
                        ));
                        self.status_message =
                            Some(format!("Power button restore incomplete: {err}"));
                    }
                }
                self.save_config();
                self.continue_power_button_ops_if_needed((
                    PowerButtonAction::SystemDefault,
                    PowerButtonAction::SystemDefault,
                ));
            }
            BackendEvent::LidResolverCaptureFinished {
                intent,
                captured,
                errors,
            } => {
                for err in &errors {
                    crate::logging::log_line(&format!("lid resolver capture: {err}"));
                }
                let inserted = crate::lid::merge_backup(
                    &mut self.store.config.windows.lid_backup,
                    &captured,
                );
                crate::logging::log_line(&format!(
                    "lid resolver capture for {intent:?}: {} schemes read, {inserted} new backup entries",
                    captured.len()
                ));
                self.save_config();
                // Apply only to backup-covered schemes: a setting whose
                // original could not be captured is never written.
                if self.store.config.windows.lid_backup.is_empty() {
                    self.lid_resolver_op_in_progress = false;
                    let message =
                        "Lid action: no values could be captured; schemes untouched".to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_lid_resolver_ops_if_needed(intent);
                } else {
                    self.spawn_lid_resolver_apply(intent);
                }
            }
            BackendEvent::LidResolverApplyFinished {
                intent,
                result,
                purged,
                elapsed,
            } => {
                self.lid_resolver_op_in_progress = false;
                // Foreign-scheme entries restored inline by the native-intent
                // apply leave the backup: native management writes only
                // MiniBook Toolkit schemes, so those entries are obsolete.
                if !purged.is_empty() {
                    for scheme in &purged {
                        self.store.config.windows.lid_backup.remove(scheme);
                    }
                    crate::logging::log_line(&format!(
                        "lid resolver: {} foreign backup entries purged after restore",
                        purged.len()
                    ));
                    self.save_config();
                }
                match &result {
                    Ok(()) => {
                        crate::logging::log_line(&format!(
                            "lid resolver apply {intent:?} finished in {:.1} ms",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("lid resolver apply failed: {err}"));
                        self.status_message = Some(format!("Lid action writes failed: {err}"));
                    }
                }
                self.continue_lid_resolver_ops_if_needed(intent);
            }
            BackendEvent::LidResolverRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.lid_resolver_op_in_progress = false;
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "lid resolver restore: scheme {scheme} no longer exists; dropping backup entry"
                    ));
                    self.store.config.windows.lid_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.lid_backup.clear();
                        crate::logging::log_line(&format!(
                            "lid resolver restore finished in {:.1} ms; backup cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                    }
                    Err(err) => {
                        // Keep the backup for the next startup convergence retry.
                        crate::logging::log_line(&format!(
                            "lid resolver restore incomplete: {err}"
                        ));
                        self.status_message =
                            Some(format!("Lid action restore incomplete: {err}"));
                    }
                }
                self.save_config();
                self.continue_lid_resolver_ops_if_needed(crate::lid::LidIntent::Native {
                    ac: crate::lid::NativeLidAction::SystemDefault,
                    dc: crate::lid::NativeLidAction::SystemDefault,
                });
            }
            BackendEvent::RtcwakeCaptureFinished {
                thresholds,
                captured,
            } => {
                for err in &captured.errors {
                    crate::logging::log_line(&format!("rtcwake capture: {err}"));
                }
                let backup_before_merge = self.store.config.windows.rtcwake_backup.clone();
                let inserted = crate::agent::merge_backup(
                    &mut self.store.config.windows.rtcwake_backup,
                    &captured.values,
                );
                crate::logging::log_line(&format!(
                    "rtcwake capture for AC={}min DC={}min: {} schemes read, {inserted} new backup entries",
                    thresholds.ac_minutes,
                    thresholds.dc_minutes,
                    captured.values.len()
                ));
                // This save is the crash-safety boundary: originals must be on
                // disk before any RTCWAKE write happens. A failed save is not
                // a soft warning here; it refuses the write phase because a
                // crash afterwards would otherwise leave no truthful restore.
                let backup_durable = self.save_config();
                if !backup_durable {
                    // Do not leave a phantom in-memory backup for a write that
                    // was refused. Otherwise a later disable could "restore"
                    // values minibook-toolkit never actually changed.
                    self.store.config.windows.rtcwake_backup = backup_before_merge;
                    self.rtcwake_op_in_progress = false;
                    let strings = crate::i18n::strings(self.lang);
                    let message = strings
                        .status_sleep_guardian_backup_save_failed
                        .to_owned();
                    crate::logging::log_line(&format!(
                        "rtcwake apply refused: {message}"
                    ));
                    self.status_message = Some(message);
                } else if self.store.config.windows.rtcwake_backup.is_empty() {
                    self.rtcwake_op_in_progress = false;
                    let message = crate::i18n::strings(self.lang)
                        .status_sleep_guardian_no_capture
                        .to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_rtcwake_ops_if_needed(thresholds);
                } else {
                    self.spawn_rtcwake_apply(thresholds, captured.values);
                }
            }
            BackendEvent::RtcwakeApplyFinished {
                thresholds,
                result,
                elapsed,
            } => {
                self.rtcwake_op_in_progress = false;
                match &result {
                    Ok(report) => {
                        crate::logging::log_line(&format!(
                            "rtcwake apply finished in {:.1} ms; written={} already_correct={}",
                            elapsed.as_secs_f64() * 1000.0,
                            report.written,
                            report.already_correct
                        ));
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("rtcwake apply failed: {err}"));
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(format!(
                            "{}: {err}",
                            strings.status_sleep_guardian_setup_failed
                        ));
                    }
                }
                self.continue_rtcwake_ops_if_needed(thresholds);
                // Wake-timer policy is part of the visible capability snapshot.
                // Convergence may finish after a panel/settings-triggered probe
                // started, so explicitly invalidate instead of leaving a stale
                // "blocked" state open in the UI. Do not eagerly probe on a
                // machine whose user never opened the sleep UI at all.
                if self.sleep_snapshot.is_some() || self.sleep_snapshot_loading {
                    self.invalidate_sleep_snapshot();
                }
            }
            BackendEvent::RtcwakeRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.rtcwake_op_in_progress = false;
                let backup_before_update = self.store.config.windows.rtcwake_backup.clone();
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "rtcwake restore: scheme {scheme} no longer exists; dropping backup entry"
                    ));
                    self.store.config.windows.rtcwake_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.rtcwake_backup.clear();
                        crate::logging::log_line(&format!(
                            "rtcwake restore finished in {:.1} ms; backup cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                    }
                    Err(err) => {
                        // Keep the backup for the next startup convergence retry.
                        crate::logging::log_line(&format!("rtcwake restore incomplete: {err}"));
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(format!(
                            "{}: {err}",
                            strings.status_sleep_guardian_restore_incomplete
                        ));
                    }
                }
                if !self.save_config() {
                    // Same memory/disk coherence rule as the elevated rollback
                    // backups: a failed clearing update means the pre-update
                    // backup is still the durable truth. Keeping it may cause a
                    // conservative idempotent retry; dropping it would be a lie.
                    self.store.config.windows.rtcwake_backup = backup_before_update;
                    crate::logging::log_line(
                        "rtcwake backup update was not durable; pre-update backup retained in memory",
                    );
                }
                self.continue_rtcwake_ops_if_needed(
                    crate::sleepguardian::GuardianThresholds {
                        ac_minutes: 0,
                        dc_minutes: 0,
                    },
                );
                if self.sleep_snapshot.is_some() || self.sleep_snapshot_loading {
                    self.invalidate_sleep_snapshot();
                }
            }
            BackendEvent::BatteryForensicsFinished { result, elapsed } => {
                self.battery_snapshot_loading = false;
                match result {
                    Ok(snapshot) => {
                        crate::logging::log_line(&format!(
                            "battery runtime snapshot loaded in {:.1} ms; sessions={} malformed_lines={}",
                            elapsed.as_secs_f64() * 1000.0,
                            snapshot.sessions_total,
                            snapshot.malformed_lines
                        ));
                        // Minute vectors make this snapshot too large to clone per
                        // egui frame. Arc keeps rendering immutable and cheap while
                        // the next worker can still replace it atomically from the
                        // UI point of view.
                        self.battery_snapshot = Some(Arc::new(snapshot));
                        self.battery_snapshot_error = None;
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("battery runtime snapshot load failed: {err}"));
                        self.battery_snapshot_error = Some(err);
                    }
                }
                if self.battery_snapshot_refresh_pending {
                    self.refresh_battery_snapshot();
                }
            }
            BackendEvent::SleepForensicsFinished { result, elapsed } => {
                self.sleep_snapshot_loading = false;
                match result {
                    Ok(snapshot) => {
                        crate::logging::log_line(&format!(
                            "sleep forensics snapshot loaded in {:.1} ms; sessions={} malformed_lines={}",
                            elapsed.as_secs_f64() * 1000.0,
                            snapshot.sessions_total,
                            snapshot.malformed_lines
                        ));
                        // Active-battery reconstruction subtracts durable sleep
                        // intervals. A newly imported historical sleep session can
                        // therefore change battery math even though the battery
                        // journal itself did not change.
                        let sleep_journal_enriched = snapshot
                            .event_import
                            .as_ref()
                            .is_some_and(|import| import.appended > 0);
                        if let Some(import) = snapshot.event_import {
                            crate::logging::log_line(&format!(
                                "power-troubleshooter import: parsed={} malformed={} appended={} duplicates={}",
                                import.parsed_events,
                                import.malformed_events,
                                import.appended,
                                import.duplicates
                            ));
                        }
                        if let Some(err) = snapshot.event_import_error.as_deref() {
                            crate::logging::log_line(&format!(
                                "power-troubleshooter import unavailable; existing journal retained: {err}"
                            ));
                        }
                        self.sleep_snapshot = Some(snapshot);
                        self.sleep_snapshot_error = None;
                        if sleep_journal_enriched
                            && (self.battery_snapshot.is_some() || self.battery_snapshot_loading)
                        {
                            self.invalidate_battery_snapshot();
                        }
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("sleep forensics load failed: {err}"));
                        self.sleep_snapshot_error = Some(err);
                    }
                }
                if self.sleep_snapshot_refresh_pending {
                    self.refresh_sleep_snapshot();
                }
            }
            BackendEvent::SleepRemediationProbeFinished {
                area,
                operation,
                prepared,
            } => {
                match prepared {
                    Ok(crate::sleepremediate::PrepareOutcome::AlreadySatisfied) => {
                        self.sleep_remediation_in_progress = None;
                        self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                            area,
                            kind: SleepRemediationStatusKind::AlreadySatisfied,
                            rollback: false,
                            detail: String::new(),
                        });
                        crate::logging::log_line(&format!(
                            "sleep remediation {} unnecessary: desired state already present",
                            area.stable_label()
                        ));
                        self.refresh_sleep_snapshot();
                    }
                    Ok(crate::sleepremediate::PrepareOutcome::WriteNeeded(original)) => {
                        let windows_before_backup = self.store.config.windows.clone();
                        if self.persist_remediation_backup(area, original) {
                            // Crash-safety boundary: the original is durable before
                            // the UAC prompt/helper can exist. Never overwrite an
                            // older backup inside this method, and never treat a
                            // failed config write as durable merely because the
                            // in-memory value was updated.
                            if self.save_config() {
                                crate::logging::log_line(&format!(
                                    "sleep remediation {} original {original:?} persisted; starting elevated write {}",
                                    area.stable_label(),
                                    operation.stable_label()
                                ));
                                self.spawn_sleep_remediation_execution(area, operation, false);
                            } else {
                                // Roll back the in-memory backup as well as
                                // refusing the write. A phantom backup would
                                // otherwise expose a rollback button for a
                                // change minibook-toolkit never made.
                                self.store.config.windows = windows_before_backup;
                                self.sleep_remediation_in_progress = None;
                                let detail = crate::i18n::strings(self.lang)
                                    .status_sleep_remediation_backup_save_failed
                                    .to_owned();
                                crate::logging::log_line(&format!(
                                    "sleep remediation {} write refused: backup was not durable",
                                    area.stable_label()
                                ));
                                self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                                    area,
                                    kind: SleepRemediationStatusKind::Failed,
                                    rollback: false,
                                    detail,
                                });
                            }
                        } else {
                            self.sleep_remediation_in_progress = None;
                            self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                                area,
                                kind: SleepRemediationStatusKind::Failed,
                                rollback: false,
                                detail: "rollback backup type mismatch; write refused".to_owned(),
                            });
                        }
                    }
                    Err(err) => {
                        self.sleep_remediation_in_progress = None;
                        self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                            area,
                            kind: SleepRemediationStatusKind::Failed,
                            rollback: false,
                            detail: format!("probe failed: {err}"),
                        });
                        crate::logging::log_line(&format!(
                            "sleep remediation {} probe failed: {err}",
                            area.stable_label()
                        ));
                    }
                }
            }
            BackendEvent::SleepRemediationFinished {
                area,
                operation,
                rollback,
                result,
                elapsed,
            } => {
                self.sleep_remediation_in_progress = None;
                // The guardian monitor caches hibernation usability because
                // powercfg probing must not normally sit inside the suspend
                // broadcast path. A terminal hibernation remediation is the
                // explicit state-change boundary: reprobe while awake, even if
                // the helper reports failure (a partial write must never leave
                // stale in-memory capability behind).
                if area == crate::sleepremediate::RemediationArea::Hibernate {
                    crate::sleepmonitor::request_hibernate_capability_reprobe();
                }
                match result {
                    Ok(report) => {
                        if report.operation != operation {
                            // The result file is evidence, not authority. A
                            // mismatched closed operation means job/result
                            // corruption or tampering; in particular it must
                            // never satisfy the verification boundary that
                            // clears rollback knowledge.
                            let detail = format!(
                                "helper operation mismatch: expected {}, got {}",
                                operation.stable_label(),
                                report.operation.stable_label()
                            );
                            crate::logging::log_line(&format!(
                                "sleep remediation {} refused mismatched helper result: {detail}",
                                area.stable_label()
                            ));
                            self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                                area,
                                kind: SleepRemediationStatusKind::Failed,
                                rollback,
                                detail: detail.clone(),
                            });
                            let strings = crate::i18n::strings(self.lang);
                            self.status_message = Some(format!(
                                "{}: {detail}",
                                strings.status_sleep_remediation_failed
                            ));
                        } else if !report.verified {
                            // `Ok` is not by itself permission to forget the
                            // backup. The helper protocol carries an explicit
                            // verification bit; a future/helper regression that
                            // returns success without setting it must leave the
                            // rollback evidence intact.
                            let detail = format!(
                                "helper reported success without verification: {}",
                                report.detail
                            );
                            crate::logging::log_line(&format!(
                                "sleep remediation {} refused unverified helper success: {detail}",
                                area.stable_label()
                            ));
                            self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                                area,
                                kind: SleepRemediationStatusKind::Failed,
                                rollback,
                                detail: detail.clone(),
                            });
                            let strings = crate::i18n::strings(self.lang);
                            self.status_message = Some(format!(
                                "{}: {detail}",
                                strings.status_sleep_remediation_failed
                            ));
                        } else {
                            crate::logging::log_line(&format!(
                                "sleep remediation {} ({}) finished in {:.1} ms; verified={} detail={}",
                                area.stable_label(),
                                operation.stable_label(),
                                elapsed.as_secs_f64() * 1000.0,
                                report.verified,
                                report.detail
                            ));
                            self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                                area,
                                kind: SleepRemediationStatusKind::Completed,
                                rollback,
                                detail: report.detail.clone(),
                            });
                            if rollback {
                                // Helper verification is the boundary for clearing:
                                // a failed rollback leaves the original backup in
                                // the config so the next start can retry honestly.
                                // Keep memory coherent with the durable file: if
                                // the clearing save itself fails, the old backup is
                                // still on disk and must not disappear from the
                                // running process merely because the helper write
                                // succeeded.
                                let backup_before_clear = self.remediation_backup_original(area);
                                self.clear_remediation_backup(area);
                                if !self.save_config() {
                                    if let Some(original) = backup_before_clear {
                                        self.restore_remediation_backup_in_memory(area, original);
                                    }
                                    crate::logging::log_line(&format!(
                                        "sleep remediation {} rollback succeeded but backup-clear save failed; backup retained in memory",
                                        area.stable_label()
                                    ));
                                }
                            }
                            let strings = crate::i18n::strings(self.lang);
                            self.status_message = Some(if rollback {
                                strings.status_sleep_remediation_rollback_completed.to_owned()
                            } else {
                                strings.status_sleep_remediation_completed.to_owned()
                            });
                        }
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!(
                            "sleep remediation {} ({}) failed after {:.1} ms: {err}",
                            area.stable_label(),
                            operation.stable_label(),
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                            area,
                            kind: SleepRemediationStatusKind::Failed,
                            rollback,
                            detail: err.clone(),
                        });
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(format!(
                            "{}: {err}",
                            strings.status_sleep_remediation_failed
                        ));
                    }
                }
                self.invalidate_sleep_snapshot();
            }
            BackendEvent::DetailedSleepReportFinished { result, elapsed } => {
                self.detailed_report_in_progress = false;
                match &result {
                    Ok(report) => {
                        crate::logging::log_line(&format!(
                            "detailed sleep report finished in {:.1} ms; sleepstudy={} energy={} opened={}",
                            elapsed.as_secs_f64() * 1000.0,
                            crate::sleepreport::outcome_summary(&report.sleepstudy),
                            crate::sleepreport::outcome_summary(&report.energy),
                            report.opened.len()
                        ));
                        self.status_message = Some(
                            crate::i18n::strings(self.lang)
                                .status_detailed_report_generated
                                .to_owned(),
                        );
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!(
                            "detailed sleep report failed after {:.1} ms: {err}",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        let strings = crate::i18n::strings(self.lang);
                        self.status_message = Some(format!(
                            "{}: {err}",
                            strings.status_detailed_report_failed
                        ));
                    }
                }
                self.detailed_report_result = Some(result);
            }
            BackendEvent::ThrottleStopConfigureFinished { result, elapsed } => {
                self.throttlestop_op_in_progress = false;
                match result {
                    Ok(report) => {
                        crate::logging::log_line(&format!(
                            "throttlestop companion finished in {:.1} ms; exe={} ini={} Options1..4 before={:?} after={:?} changed={} stopped={} restarted={}",
                            elapsed.as_secs_f64() * 1000.0,
                            report.exe_path.display(),
                            report.ini_path.display(),
                            report.before,
                            report.after,
                            report.changed,
                            report.stopped_count,
                            report.restarted
                        ));
                        self.throttlestop_status = Some(format!("{}", report.exe_path.display()));
                        self.status_message = Some(if report.changed {
                            "ThrottleStop configured for invisible start".to_owned()
                        } else {
                            "ThrottleStop already configured for invisible start".to_owned()
                        });
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!(
                            "throttlestop companion failed after {:.1} ms: {err}",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.throttlestop_status = Some(format!("not configured: {err}"));
                        self.status_message =
                            Some(format!("ThrottleStop configuration failed: {err}"));
                    }
                }
            }
            BackendEvent::HwSnapshotFinished {
                result,
                setup,
                legacy_service_present,
            } => {
                self.hw_snapshot_loading = false;
                self.hw_setup_state = Some(setup);
                self.hw_legacy_service_present = legacy_service_present;
                match result {
                    Ok(snapshot) => {
                        self.hw_snapshot = Some(snapshot);
                        self.hw_snapshot_error = None;
                    }
                    Err(error) => {
                        self.hw_snapshot = None;
                        self.hw_snapshot_error = Some(error);
                    }
                }
            }
            BackendEvent::DeviceScanFinished { result } => {
                match result {
                    Ok(scan) => {
                        self.gfx_report = Some(crate::gfxhealth::analyze_live(&scan));
                        self.device_scan = Some(scan);
                        self.device_scan_error = None;
                    }
                    Err(error) => {
                        self.device_scan_loading = false;
                        self.device_scan = None;
                        self.device_scan_error = Some(error);
                    }
                }
            }
            BackendEvent::DeviceEnrichFinished { scan } => {
                self.device_scan_loading = false;
                self.gfx_report = Some(crate::gfxhealth::analyze_live(&scan));
                self.device_scan = Some(scan);
            }
            BackendEvent::GfxDriverFetchProgress { done, total } => {
                self.gfx_fetch_progress = Some((done, total));
            }
            BackendEvent::GfxDriverFetchFinished { result } => {
                self.gfx_fetch_in_progress = false;
                match &result {
                    Ok(path) => crate::logging::log_line(&format!("gfx driver fetch verified: {path}")),
                    Err(e) => crate::logging::log_line(&format!("gfx driver fetch failed: {e}")),
                }
                self.gfx_fetch_result = Some(result);
            }
            BackendEvent::FactoryFetchProgress { done, total } => {
                self.factory_fetch_progress = Some((done, total));
            }
            BackendEvent::FactoryFetchFinished { result } => {
                self.factory_fetch_in_progress = false;
                match &result {
                    Ok(path) => crate::logging::log_line(&format!("factory package fetch done: {path}")),
                    Err(e) => crate::logging::log_line(&format!("factory package fetch failed: {e}")),
                }
                self.factory_fetch_result = Some(result);
            }
            BackendEvent::DeviceReportFinished { result } => {
                self.device_export_in_progress = false;
                match &result {
                    Ok(path) => crate::logging::log_line(&format!("device report written: {path}")),
                    Err(error) => crate::logging::log_line(&format!("device report failed: {error}")),
                }
                self.device_export_result = Some(result);
            }
            BackendEvent::HwSetupProgress { progress } => {
                self.hw_setup_progress = Some(progress);
            }
            BackendEvent::HwSetupOpFinished { result } => {
                self.hw_setup_op_in_progress = false;
                self.hw_setup_progress = None;
                match &result {
                    Ok(detail) => crate::logging::log_line(&format!("hw service setup op: {detail}")),
                    Err(error) => crate::logging::log_line(&format!(
                        "hw service setup op failed/incomplete: {error}"
                    )),
                }
                self.hw_setup_op_result = Some(result);
                // End-state truth refresh: the deployment changed exactly
                // what the snapshot and the degradation logic render.
                self.request_hw_snapshot();
            }
            BackendEvent::HwRaplResetFinished { result } => {
                self.hw_rapl_reset_in_progress = false;
                match &result {
                    Ok(detail) => crate::logging::log_line(&format!("rapl reset to stock: {detail}")),
                    Err(error) => crate::logging::log_line(&format!(
                        "rapl reset to stock failed/refused: {error}"
                    )),
                }
                self.hw_rapl_reset_result = Some(result);
                self.request_hw_snapshot();
            }
            BackendEvent::HwFanApplyFinished { mode, result } => {
                self.hw_fan_apply_in_progress = false;
                match &result {
                    Ok(detail) => crate::logging::log_line(&format!(
                        "fan mode {mode:?} apply: {detail}"
                    )),
                    Err(error) => crate::logging::log_line(&format!(
                        "fan mode {mode:?} apply failed/refused: {error}"
                    )),
                }
                self.hw_fan_apply_result = Some((mode, result));
                // The state the user sees must be post-action truth, not the
                // pre-action snapshot: re-query after every apply.
                self.request_hw_snapshot();
            }
            BackendEvent::HwRecoveryFinished { result } => {
                self.hw_recovery_in_progress = false;
                match &result {
                    Ok(detail) => crate::logging::log_line(&format!(
                        "fan supervised recovery: {detail}"
                    )),
                    Err(error) => crate::logging::log_line(&format!(
                        "fan supervised recovery failed: {error}"
                    )),
                }
                self.hw_recovery_result = Some(result);
                self.request_hw_snapshot();
            }
            BackendEvent::HotkeyFanCycleFinished { result } => {
                self.hotkey_fan_cycle_in_progress = false;
                let strings = crate::i18n::strings(self.lang);
                match &result {
                    Ok(detail) => {
                        crate::logging::log_line(&format!("hotkey fan override: {detail}"));
                        self.status_message = Some(format!(
                            "{}: {detail}",
                            strings.status_fan_override_cycled
                        ));
                        // Post-action truth refresh — same contract as every
                        // other hardware mutation in the product.
                        self.request_hw_snapshot();
                    }
                    Err(error) => {
                        crate::logging::log_line(&format!(
                            "hotkey fan override failed/refused: {error}"
                        ));
                        self.status_message = Some(format!(
                            "{}: {error}",
                            strings.status_fan_override_failed
                        ));
                    }
                }
            }
            BackendEvent::QuickPresenceProbed { presence } => {
                // Merge monotonically: later telemetry can only add to the
                // set, and the probe itself never clears anything.
                for (slot, probed) in self.quick_presence.iter_mut().zip(presence) {
                    if probed {
                        *slot = true;
                    }
                }
            }
            BackendEvent::QuickControlFinished { kind, result } => {
                self.quick_in_flight[kind.index()] = false;
                match &result {
                    Ok(detail) => {
                        crate::logging::log_line(&format!(
                            "quick control {kind:?} write: {detail}"
                        ));
                        // A success clears a stale error for the same
                        // control; other controls keep theirs.
                        if self
                            .quick_error
                            .as_ref()
                            .is_some_and(|(error_kind, _, _)| *error_kind == kind)
                        {
                            self.quick_error = None;
                        }
                    }
                    Err(error) => {
                        crate::logging::log_line(&format!(
                            "quick control {kind:?} write failed: {error}"
                        ));
                        // Inline row attribution with a timestamp — the
                        // subtitle renders it for six seconds, then the
                        // measured-state subtitle returns.
                        self.quick_error = Some((kind, error.clone(), Instant::now()));
                        // A failed radio write must not keep showing the
                        // optimistic target: the truth is the old state.
                        if let Some(panel) = self.panel.as_mut() {
                            match kind {
                                crate::syscontrol::QuickControlKind::WiFi => {
                                    panel.wifi_optimistic = None
                                }
                                crate::syscontrol::QuickControlKind::Bluetooth => {
                                    panel.bluetooth_optimistic = None
                                }
                                crate::syscontrol::QuickControlKind::Brightness => {
                                    panel.brightness_ctl.optimistic = None
                                }
                                crate::syscontrol::QuickControlKind::Volume => {
                                    panel.volume_ctl.optimistic = None
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Custom lid-close action execution (round 7, feature 3b). Only
    /// `Closed` triggers anything: the spec's custom actions are close
    /// behaviors. The system lid setting is forced to do-nothing while any
    /// custom action is configured, so nothing stacks with what runs here.
    /// Everything executes on the UI thread — every branch is either
    /// in-process or a fire-and-forget spawn, so the latency budget of the
    /// lid event (user perception: the machine reacts as the lid closes) is
    /// met trivially.
    fn process_lid_event(&mut self, event: crate::lid::LidEvent) {
        use crate::lid::LidCustomAction;

        if event != crate::lid::LidEvent::Closed {
            return;
        }
        let action = self.store.config.lid_custom_action;
        if matches!(action, LidCustomAction::SystemDefault | LidCustomAction::DoNothing) {
            return;
        }
        crate::logging::log_line(&format!("lid close event; running custom action {action:?}"));
        match action {
            LidCustomAction::SystemDefault | LidCustomAction::DoNothing => {}
            LidCustomAction::CycleModes => {
                // Foreign schemes have no cycle position; the deterministic
                // entry point is Normal, the balanced default (documented).
                let next = match self.effective_mode {
                    Some(Mode::Eco) => Mode::Normal,
                    Some(Mode::Normal) => Mode::Max,
                    Some(Mode::Max) => Mode::Eco,
                    None => Mode::Normal,
                };
                crate::logging::log_line(&format!("lid action: cycling to {}", next.label()));
                self.apply_mode(next);
            }
            LidCustomAction::SwitchMode => {
                let slug = self.store.config.lid_custom_mode.trim().to_ascii_lowercase();
                let target = Mode::ALL.iter().copied().find(|mode| mode.slug() == slug);
                match target {
                    Some(mode) => {
                        crate::logging::log_line(&format!(
                            "lid action: switching to {}",
                            mode.label()
                        ));
                        self.apply_mode(mode);
                    }
                    None => {
                        crate::logging::log_line(&format!(
                            "lid action: unknown mode slug {slug:?}; nothing switched"
                        ));
                        self.status_message =
                            Some(format!("Lid action: unknown mode '{slug}'"));
                    }
                }
            }
            LidCustomAction::RunCommand => {
                let command = self.store.config.lid_custom_command.trim().to_owned();
                if command.is_empty() {
                    crate::logging::log_line("lid action: run-command selected but empty");
                } else {
                    #[cfg(windows)]
                    let mut process = std::process::Command::new("cmd.exe");
                    #[cfg(windows)]
                    process.args(["/C", &command]);
                    #[cfg(not(windows))]
                    let mut process = std::process::Command::new("/bin/sh");
                    #[cfg(not(windows))]
                    process.args(["-c", &command]);
                    crate::process::hide_console_window(&mut process);
                    match process.spawn() {
                        Ok(_) => crate::logging::log_line(&format!(
                            "lid action: command spawned: {command:?}"
                        )),
                        Err(err) => {
                            crate::logging::log_line(&format!(
                                "lid action: command spawn failed: {err}"
                            ));
                            self.status_message =
                                Some(format!("Lid command failed to start: {err}"));
                        }
                    }
                }
            }
            LidCustomAction::DisplayOff => {
                crate::logging::log_line("lid action: turning display off");
                self.display_off_now();
            }
        }
    }

    /// Global hotkey dispatch (round 10). Every action reuses the exact code
    /// path of its tray/panel equivalent — the hotkey layer is a trigger,
    /// never a second implementation of the behavior.
    fn process_hotkey_event(&mut self, ctx: &egui::Context, event: crate::hotkeys::HotkeyEvent) {
        use crate::hotkeys::{HotkeyAction, HotkeyEvent};
        match event {
            HotkeyEvent::RegistrationReport(report) => {
                for (action, outcome) in &report {
                    if let Err(error) = outcome {
                        crate::logging::log_line(&format!(
                            "hotkey {} registration failed: {error}",
                            action.slug()
                        ));
                    }
                }
                self.hotkey_registration = report;
            }
            HotkeyEvent::Pressed(action) => {
                crate::logging::log_line(&format!("hotkey pressed: {}", action.slug()));
                match action {
                    HotkeyAction::CycleModes => {
                        // Same deterministic cycle as the lid action: foreign
                        // schemes have no cycle position and enter at Normal.
                        let next = match self.effective_mode {
                            Some(Mode::Eco) => Mode::Normal,
                            Some(Mode::Normal) => Mode::Max,
                            Some(Mode::Max) => Mode::Eco,
                            None => Mode::Normal,
                        };
                        self.apply_mode(next);
                    }
                    HotkeyAction::ModeEco => self.apply_mode(Mode::Eco),
                    HotkeyAction::ModeNormal => self.apply_mode(Mode::Normal),
                    HotkeyAction::ModeMax => self.apply_mode(Mode::Max),
                    HotkeyAction::DisplayOff => self.display_off_now(),
                    HotkeyAction::FanOverride => self.cycle_fan_override(),
                    HotkeyAction::OpenPanel => self.toggle_panel(ctx),
                }
            }
        }
    }

    /// Push the current config's effective binding set into the registration
    /// thread. Called on startup-independent triggers: settings edits and
    /// config-file reloads. Duplicates are logged here once; the per-binding
    /// outcomes arrive back as a registration report event.
    pub(crate) fn rebind_hotkeys(&mut self) {
        let Some(handle) = &self.hotkey_handle else {
            return;
        };
        let (bindings, dropped) = self.store.config.hotkeys.effective_bindings();
        if !dropped.is_empty() {
            crate::logging::log_line(&format!(
                "hotkeys: internal duplicate conflicts, dropped from registration: {dropped:?}"
            ));
        }
        handle.rebind(bindings);
    }

    /// Suspend or resume global registration while the settings capture is
    /// active. Suspend is a rebind to the empty set — no special protocol,
    /// same deterministic path as everything else.
    pub(crate) fn suspend_hotkeys_for_capture(&mut self, suspend: bool) {
        let Some(handle) = &self.hotkey_handle else {
            return;
        };
        if suspend {
            handle.rebind(Vec::new());
        } else {
            self.rebind_hotkeys();
        }
    }

    /// Fan preset override cycle (hotkey): query the service's current
    /// requested fan mode, advance one step in the preset cycle and apply.
    /// Session-level and temporary by design — the next mode switch
    /// re-asserts the configured per-mode fan intent. Query+apply is a
    /// blocking IPC pair, so it runs on a worker like every other hardware
    /// operation; presses coalesce behind the single-flight guard.
    fn cycle_fan_override(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: fan override cycle skipped");
            return;
        }
        if self.hotkey_fan_cycle_in_progress {
            return;
        }
        self.hotkey_fan_cycle_in_progress = true;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-fan-override".to_owned())
            .spawn(move || {
                let result = (|| {
                    use crate::hwproto::FanModeWire;
                    let state = crate::hwclient::fan_state().map_err(|error| error.to_string())?;
                    let next = match state.requested_mode {
                        FanModeWire::Auto => FanModeWire::Quiet,
                        FanModeWire::Quiet => FanModeWire::Balanced,
                        FanModeWire::Balanced => FanModeWire::Performance,
                        FanModeWire::Performance => FanModeWire::Auto,
                        // Advanced shapes are outside the hotkey rotation:
                        // cycling from a user-shaped curve or manual hold
                        // returns to firmware auto rather than silently
                        // discarding the shape into a named preset.
                        FanModeWire::Custom { .. } | FanModeWire::Manual { .. } => {
                            FanModeWire::Auto
                        }
                    };
                    crate::hwclient::set_fan_mode(next).map_err(|error| error.to_string())
                })();
                let _ = tx.send(BackendEvent::HotkeyFanCycleFinished { result });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.hotkey_fan_cycle_in_progress = false;
            crate::logging::log_line(&format!("fan override worker spawn failed: {err}"));
        }
    }

    fn update_tray_mode(&mut self) {
        if let Some(tray) = &mut self.tray {
            if let Err(err) = tray.update_mode(self.effective_mode) {
                crate::logging::log_line(&err);
            }
        }
    }

    pub(crate) fn set_widget_visible(&mut self, ctx: &egui::Context, visible: bool) {
        if self.widget.visible == visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
            return;
        }
        if !visible {
            self.flush_pending_widget_position();
            self.widget.about_open = false;
        }
        self.widget.visible = visible;
        self.store.config.show_widget = visible;
        self.save_config();
        if let Some(tray) = &mut self.tray {
            tray.update_widget_state(visible);
        }
        if visible {
            // Validation defect D3: rounds 1-5 re-asserted the position only
            // once at startup, so a re-shown widget inside the same process
            // reappeared at the builder-dropped default (-2,-2) instead of
            // the persisted drag position. Position is now asserted on every
            // show — and re-asserted across the first frames after the show,
            // because commands aimed at a still-hidden window are dropped
            // (round-6 measurement: single-shot assert did not stick).
            let pos = self.widget_target_position(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            self.widget.shown_at = Some(Instant::now());
            self.resize_window(ctx);
        } else {
            self.widget.shown_at = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    /// Persisted widget position if valid, otherwise the default desktop
    /// corner: bottom-right of the monitor, above the taskbar area — never
    /// the off-screen (-2,-2) artifact of the creation-time geometry bug.
    fn widget_target_position(&self, ctx: &egui::Context) -> egui::Pos2 {
        if let (Some(x), Some(y)) = (self.store.config.widget_x, self.store.config.widget_y) {
            if x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 && x < 100_000.0 && y < 100_000.0 {
                if let Some(monitor) = ctx.input(|input| input.viewport().monitor_size) {
                    if x < monitor.x && y < monitor.y {
                        return egui::pos2(x, y);
                    }
                } else {
                    return egui::pos2(x, y);
                }
            }
        }
        // Default: bottom-right corner with margins, fully on-screen.
        let monitor = ctx
            .input(|input| input.viewport().monitor_size)
            .unwrap_or(egui::vec2(1536.0, 960.0));
        egui::pos2(
            (monitor.x - WIDGET_SIZE[0] - 14.0).max(8.0),
            (monitor.y - WIDGET_SIZE[1] - 48.0 - 14.0).max(8.0),
        )
    }

    fn resize_window(&self, ctx: &egui::Context) {
        let size = if self.widget.about_open {
            ABOUT_SIZE
        } else {
            WIDGET_SIZE
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            size[0], size[1],
        )));
    }

    pub(crate) fn toggle_autostart(&mut self) {
        let wanted = !self.store.config.autostart;
        match crate::autostart::set_enabled(wanted) {
            Ok(()) => {
                self.store.config.autostart = wanted;
                self.save_config();
                self.status_message = Some(if wanted {
                    "Autostart enabled".to_owned()
                } else {
                    "Autostart disabled".to_owned()
                });
            }
            Err(err) => {
                crate::logging::log_line(&format!("autostart update failed: {err}"));
                self.status_message = Some(format!("Autostart update failed: {err}"));
            }
        }
        if let Some(tray) = &mut self.tray {
            tray.update_autostart_state(self.store.config.autostart);
        }
    }

    pub(crate) fn set_agent_mode(&mut self, enabled: bool) {
        self.store.config.agent_mode = enabled;
        self.save_config();
        // Dynamic half first: instant, in-process and automatically released
        // with the process. It must run on this long-lived UI thread rather
        // than on a power worker — execution-state is per-thread state.
        let apply_result = crate::execstate::apply(enabled, self.store.config.keep_screen_on);
        if let Some(tray) = &mut self.tray {
            tray.update_agent_mode_state(enabled);
        }
        let strings = crate::i18n::strings(self.lang);
        self.status_message = Some(match (enabled, &apply_result) {
            (true, Ok(())) => strings.status_agent_on.to_owned(),
            (false, Ok(())) => strings.status_agent_off.to_owned(),
            (_, Err(err)) => format!("Agent mode: execution-state failed: {err}"),
        });
        // Persistent halves: STANDBYIDLE zeros through the agent chain, the
        // LIDACTION half through the lid resolver — agent mode forces the
        // lid-close action to do-nothing there since round 7.
        self.start_lid_op();
        self.start_lid_resolver_op();
    }

    pub(crate) fn set_keep_screen_on(&mut self, enabled: bool) {
        self.store.config.keep_screen_on = enabled;
        self.save_config();
        // Pure execution-state feature: no persistent writes exist to revert.
        let apply_result = crate::execstate::apply(self.store.config.agent_mode, enabled);
        if let Some(tray) = &mut self.tray {
            tray.update_keep_screen_on_state(enabled);
        }
        let strings = crate::i18n::strings(self.lang);
        self.status_message = Some(match (enabled, &apply_result) {
            (true, Ok(())) => strings.status_screen_on.to_owned(),
            (false, Ok(())) => strings.status_screen_off.to_owned(),
            (_, Err(err)) => format!("Keep screen on: execution-state failed: {err}"),
        });
    }

    pub(crate) fn display_off_now(&mut self) {
        match crate::execstate::turn_off_display_now() {
            Ok(()) => self.status_message = Some("Display powering off".to_owned()),
            Err(err) => {
                self.status_message = Some(format!("Cannot power off display: {err}"));
                crate::logging::log_line(&format!("display-off failed: {err}"));
            }
        }
    }

    /// Tray power-button selection. The tray menu cannot express per-branch
    /// state, so it always writes both branches identically — the round 4-6
    /// behavior — while the settings window offers independent AC/DC control.
    fn set_power_button_action(&mut self, action: PowerButtonAction) {
        self.store.config.power_button_action_ac = action;
        self.store.config.power_button_action_dc = action;
        self.save_config();
        if let Some(tray) = &mut self.tray {
            tray.update_power_button_action(Some(action));
        }
        self.status_message = Some(if action == PowerButtonAction::SystemDefault {
            "Power button action: restoring system default…".to_owned()
        } else {
            format!("Power button action: applying {}…", action.menu_label())
        });
        crate::logging::log_line(&format!(
            "power-button action selection changed to '{}' (both branches, tray)",
            action.menu_label()
        ));
        self.start_power_button_op();
    }

    /// Settings-window per-branch power-button selection (round 7). Only the
    /// given branch changes; the tray check state follows the uniform-action
    /// convention and shows nothing once the branches diverge.
    pub(crate) fn set_power_button_branch(&mut self, ac_branch: bool, action: PowerButtonAction) {
        if ac_branch {
            self.store.config.power_button_action_ac = action;
        } else {
            self.store.config.power_button_action_dc = action;
        }
        self.save_config();
        let ac = self.store.config.power_button_action_ac;
        let dc = self.store.config.power_button_action_dc;
        if let Some(tray) = &mut self.tray {
            if ac == dc {
                tray.update_power_button_action(Some(ac));
            } else {
                // Divergent branches: no tray item can be honestly checked.
                tray.update_power_button_action(None);
            }
        }
        crate::logging::log_line(&format!(
            "power-button {} branch changed to '{}' (ac={} dc={})",
            if ac_branch { "AC" } else { "battery" },
            action.menu_label(),
            ac.menu_label(),
            dc.menu_label()
        ));
        self.start_power_button_op();
    }

    /// Start the one-shot ThrottleStop companion operation. The worker owns
    /// the whole synchronous sequence because ShellExecute `runas` can itself
    /// wait for UAC consent; the egui thread must remain responsive regardless.
    pub(crate) fn configure_throttlestop(&mut self) {
        if self.throttlestop_op_in_progress {
            self.status_message =
                Some("ThrottleStop configuration is already in progress".to_owned());
            return;
        }
        self.throttlestop_op_in_progress = true;
        self.status_message = Some(
            "ThrottleStop: approve the elevation prompt to configure invisible start…".to_owned(),
        );
        crate::logging::log_line("throttlestop companion requested");

        let override_path = self.store.config.windows.throttlestop_path.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-throttlestop".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result =
                    crate::throttlestop::configure_with_elevation(override_path.as_deref());
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::ThrottleStopConfigureFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.throttlestop_op_in_progress = false;
            crate::logging::log_line(&format!("throttlestop worker spawn failed: {err}"));
            self.status_message =
                Some(format!("ThrottleStop configuration could not start: {err}"));
        }
    }

    /// Current sleep-guardian escalation policy in the exact type shared by
    /// the monitor, decision engine and RTCWAKE convergence machinery.
    fn current_guardian_thresholds(&self) -> crate::sleepguardian::GuardianThresholds {
        crate::sleepguardian::GuardianThresholds {
            ac_minutes: self.store.config.hibernate_after_sleep_minutes_ac,
            dc_minutes: self.store.config.hibernate_after_sleep_minutes_dc,
        }
    }

    /// Start the RTCWAKE convergence chain matching the current guardian
    /// thresholds. Nonzero thresholds capture originals before enabling wake
    /// timers; the fully-disabled state restores any leftover backup. There is
    /// deliberately no write unless the original value is known and persisted.
    fn start_rtcwake_op(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: RTCWAKE convergence skipped");
            return;
        }
        if self.rtcwake_op_in_progress {
            return;
        }
        let thresholds = self.current_guardian_thresholds();
        let managed = crate::rtcwake::guardian_needs_timers(thresholds);
        if !managed && self.store.config.windows.rtcwake_backup.is_empty() {
            return;
        }
        self.rtcwake_op_in_progress = true;
        if !managed {
            self.spawn_rtcwake_restore();
        } else {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("minibook-toolkit-rtcwake-capture".to_owned())
                .spawn(move || {
                    let captured = crate::rtcwake::capture_phase(&configured);
                    let _ = tx.send(BackendEvent::RtcwakeCaptureFinished {
                        thresholds,
                        captured,
                    });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.rtcwake_op_in_progress = false;
                crate::logging::log_line(&format!("rtcwake capture worker spawn failed: {err}"));
                let strings = crate::i18n::strings(self.lang);
                self.status_message = Some(format!(
                    "{}: {err}",
                    strings.status_sleep_guardian_capture_start_failed
                ));
            }
        }
    }

    fn spawn_rtcwake_apply(
        &mut self,
        thresholds: crate::sleepguardian::GuardianThresholds,
        current: BTreeMap<String, [u32; 2]>,
    ) {
        let backup = self.store.config.windows.rtcwake_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-rtcwake-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::rtcwake::apply_values(&backup, thresholds, &current);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::RtcwakeApplyFinished {
                    thresholds,
                    result,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.rtcwake_op_in_progress = false;
            crate::logging::log_line(&format!("rtcwake apply worker spawn failed: {err}"));
            let strings = crate::i18n::strings(self.lang);
            self.status_message = Some(format!(
                "{}: {err}",
                strings.status_sleep_guardian_setup_start_failed
            ));
        }
    }

    fn spawn_rtcwake_restore(&mut self) {
        let backup = self.store.config.windows.rtcwake_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-rtcwake-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::rtcwake::restore_values(&backup);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::RtcwakeRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.rtcwake_op_in_progress = false;
            crate::logging::log_line(&format!("rtcwake restore worker spawn failed: {err}"));
            let strings = crate::i18n::strings(self.lang);
            self.status_message = Some(format!(
                "{}: {err}",
                strings.status_sleep_guardian_restore_start_failed
            ));
        }
    }

    fn continue_rtcwake_ops_if_needed(
        &mut self,
        finished: crate::sleepguardian::GuardianThresholds,
    ) {
        if self.current_guardian_thresholds() != finished {
            self.start_rtcwake_op();
        }
    }

    /// Settings entry point for guardian threshold changes: persist first so
    /// an interrupted capture/apply sequence still converges from disk state,
    /// then start the RTCWAKE state machine.
    pub(crate) fn reconfigure_sleep_guardian(&mut self) {
        self.save_config();
        self.start_rtcwake_op();
    }

    fn sleep_journal_path(&self) -> std::path::PathBuf {
        self.store.path().with_file_name("sleep-journal.jsonl")
    }

    fn battery_journal_path(&self) -> std::path::PathBuf {
        self.store
            .path()
            .with_file_name(crate::batteryjournal::BATTERY_JOURNAL_FILE_NAME)
    }

    fn sleep_config_dir(&self) -> std::path::PathBuf {
        self.store
            .path()
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    }

    /// Event-driven refresh of the immutable active-battery UI snapshot. The
    /// worker parses two JSONL journals but performs no system mutation and no
    /// powercfg/event-log import; it is intentionally much cheaper than the
    /// sleep-forensics load.
    pub(crate) fn refresh_battery_snapshot(&mut self) {
        if self.battery_snapshot_loading {
            return;
        }
        self.battery_snapshot_refresh_pending = false;
        self.battery_snapshot_loading = true;
        let battery_path = self.battery_journal_path();
        let sleep_path = self.sleep_journal_path();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-battery-forensics".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::batteryforensics::load_snapshot(battery_path, sleep_path);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::BatteryForensicsFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.battery_snapshot_loading = false;
            self.battery_snapshot_error = Some(format!("battery snapshot worker could not start: {err}"));
            crate::logging::log_line(&format!("battery snapshot worker spawn failed: {err}"));
        }
    }

    /// Mark the active-battery snapshot stale. Same in-flight invalidation
    /// rule as the sleep snapshot: a worker that started before the mutation
    /// cannot be allowed to complete into a falsely fresh UI.
    pub(crate) fn invalidate_battery_snapshot(&mut self) {
        if self.battery_snapshot_loading {
            self.battery_snapshot_refresh_pending = true;
        } else {
            self.refresh_battery_snapshot();
        }
    }

    /// Event-driven refresh of the immutable sleep UI snapshot. The worker may
    /// take hundreds of milliseconds because capability detection and wake
    /// diagnostics use read-only powercfg subprocesses; egui only renders the
    /// last completed snapshot and never blocks on those processes.
    pub(crate) fn refresh_sleep_snapshot(&mut self) {
        if self.sleep_snapshot_loading {
            return;
        }
        self.sleep_snapshot_refresh_pending = false;
        self.sleep_snapshot_loading = true;
        let journal_path = self.sleep_journal_path();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let validation_safe_mode = validation_safe_mode();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-sleep-forensics".to_owned())
            .spawn(move || {
                let started = Instant::now();
                // A screenshot/validation instance must not import the host
                // machine's real Power-Troubleshooter history into either its
                // scratch journal or the captured pixels. Read-only though
                // the import is, sleep timestamps are private machine data.
                let result = if validation_safe_mode {
                    crate::sleepforensics::load_snapshot(journal_path)
                } else {
                    crate::sleepforensics::load_snapshot_with_event_import(journal_path)
                };
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::SleepForensicsFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.sleep_snapshot_loading = false;
            self.sleep_snapshot_error = Some(format!("sleep forensics worker could not start: {err}"));
            crate::logging::log_line(&format!("sleep forensics worker spawn failed: {err}"));
        }
    }

    /// Mark the immutable snapshot stale because durable sleep state or a
    /// remediation result changed. If a load is already in flight it may have
    /// started before that mutation, so the invalidation must survive worker
    /// completion rather than being silently dropped.
    pub(crate) fn invalidate_sleep_snapshot(&mut self) {
        if self.sleep_snapshot_loading {
            self.sleep_snapshot_refresh_pending = true;
        } else {
            self.refresh_sleep_snapshot();
        }
    }

    /// Begin the product's canonical forward remediation for an area.
    pub(crate) fn start_sleep_remediation_forward(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
    ) {
        self.start_sleep_remediation_operation(area, area.forward_operation());
    }

    /// Begin one explicit low-level remediation write. A fresh unelevated
    /// probe runs first; the exact original it returns is persisted before
    /// the elevated helper is launched. This ordering is the crash-safety
    /// invariant. Fast Startup uses this general entry point in both
    /// directions because it is a user-facing toggle, not merely a fix.
    pub(crate) fn start_sleep_remediation_operation(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
        operation: crate::sleepremediate::RemediationOperation,
    ) {
        if self.sleep_remediation_in_progress.is_some() {
            self.status_message = Some(
                crate::i18n::strings(self.lang)
                    .status_sleep_remediation_in_progress
                    .to_owned(),
            );
            return;
        }
        self.sleep_remediation_in_progress = Some(area);
        self.sleep_remediation_status = None;
        crate::logging::log_line(&format!(
            "sleep remediation {} ({}) requested; probing before elevation",
            area.stable_label(),
            operation.stable_label()
        ));
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-sleepfix-probe".to_owned())
            .spawn(move || {
                let caps = crate::sleepcap::probe();
                let prepared = crate::sleepremediate::prepare_operation(&caps, operation);
                let _ = tx.send(BackendEvent::SleepRemediationProbeFinished {
                    area,
                    operation,
                    prepared,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.sleep_remediation_in_progress = None;
            crate::logging::log_line(&format!("sleep remediation probe worker spawn failed: {err}"));
            let strings = crate::i18n::strings(self.lang);
            self.status_message = Some(format!(
                "{}: {err}",
                strings.status_sleep_remediation_start_failed
            ));
        }
    }

    fn remediation_backup_original(
        &self,
        area: crate::sleepremediate::RemediationArea,
    ) -> Option<crate::sleepremediate::RemediationOriginal> {
        use crate::sleepremediate::{RemediationArea, RemediationOriginal};
        match area {
            RemediationArea::Hibernate => self
                .store
                .config
                .windows
                .remediation_hibernate_original_enabled
                .map(RemediationOriginal::Boolean),
            RemediationArea::FastStartup => self
                .store
                .config
                .windows
                .remediation_fast_startup_original_enabled
                .map(RemediationOriginal::Boolean),
            RemediationArea::AoAcOverride => self
                .store
                .config
                .windows
                .remediation_aoac_backup()
                .map(RemediationOriginal::RegistryValue),
        }
    }

    fn persist_remediation_backup(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
        original: crate::sleepremediate::RemediationOriginal,
    ) -> bool {
        use crate::sleepremediate::{RemediationArea, RemediationOriginal};
        // Never overwrite: an older backup may describe the state before the
        // first write and is more truthful than a capture taken after it.
        match (area, original) {
            (RemediationArea::Hibernate, RemediationOriginal::Boolean(value)) => {
                if self.store.config.windows.remediation_hibernate_original_enabled.is_none() {
                    self.store.config.windows.remediation_hibernate_original_enabled = Some(value);
                }
                true
            }
            (RemediationArea::FastStartup, RemediationOriginal::Boolean(value)) => {
                if self.store.config.windows.remediation_fast_startup_original_enabled.is_none() {
                    self.store.config.windows.remediation_fast_startup_original_enabled = Some(value);
                }
                true
            }
            (RemediationArea::AoAcOverride, RemediationOriginal::RegistryValue(value)) => {
                if self.store.config.windows.remediation_aoac_backup().is_none() {
                    self.store.config.windows.set_remediation_aoac_backup(value);
                }
                true
            }
            (area, original) => {
                crate::logging::log_line(&format!(
                    "sleep remediation backup type mismatch for {}: {original:?}; backup not written",
                    area.stable_label()
                ));
                false
            }
        }
    }

    fn clear_remediation_backup(&mut self, area: crate::sleepremediate::RemediationArea) {
        use crate::sleepremediate::RemediationArea;
        match area {
            RemediationArea::Hibernate => {
                self.store.config.windows.remediation_hibernate_original_enabled = None
            }
            RemediationArea::FastStartup => {
                self.store.config.windows.remediation_fast_startup_original_enabled = None
            }
            RemediationArea::AoAcOverride => self.store.config.windows.clear_remediation_aoac_backup(),
        }
    }

    fn restore_remediation_backup_in_memory(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
        original: crate::sleepremediate::RemediationOriginal,
    ) {
        use crate::sleepremediate::{RemediationArea, RemediationOriginal};
        match (area, original) {
            (RemediationArea::Hibernate, RemediationOriginal::Boolean(value)) => {
                self.store.config.windows.remediation_hibernate_original_enabled = Some(value);
            }
            (RemediationArea::FastStartup, RemediationOriginal::Boolean(value)) => {
                self.store.config.windows.remediation_fast_startup_original_enabled = Some(value);
            }
            (RemediationArea::AoAcOverride, RemediationOriginal::RegistryValue(value)) => {
                self.store.config.windows.set_remediation_aoac_backup(value);
            }
            (area, original) => {
                crate::logging::log_line(&format!(
                    "sleep remediation backup restore type mismatch for {}: {original:?}",
                    area.stable_label()
                ));
            }
        }
    }

    /// Begin rollback using only the persisted backup. Rollback deliberately
    /// does not re-capture current state as the original — that would erase
    /// the very knowledge it is supposed to restore.
    pub(crate) fn start_sleep_remediation_rollback(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
    ) {
        if self.sleep_remediation_in_progress.is_some() {
            self.status_message = Some(
                crate::i18n::strings(self.lang)
                    .status_sleep_remediation_in_progress
                    .to_owned(),
            );
            return;
        }
        let Some(original) = self.remediation_backup_original(area) else {
            self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                area,
                kind: SleepRemediationStatusKind::Failed,
                rollback: true,
                detail: "no rollback backup".to_owned(),
            });
            return;
        };
        let forward = area.forward_operation();
        let reverse = match crate::sleepremediate::rollback_operation(forward, original) {
            Ok(operation) => operation,
            Err(err) => {
                self.sleep_remediation_status = Some(SleepRemediationUiStatus {
                    area,
                    kind: SleepRemediationStatusKind::Failed,
                    rollback: true,
                    detail: err.clone(),
                });
                crate::logging::log_line(&format!(
                    "sleep remediation rollback construction failed for {}: {err}",
                    area.stable_label()
                ));
                return;
            }
        };
        self.sleep_remediation_in_progress = Some(area);
        crate::logging::log_line(&format!(
            "sleep remediation rollback for {} starts as {}",
            area.stable_label(),
            reverse.stable_label()
        ));
        self.spawn_sleep_remediation_execution(area, reverse, true);
    }

    fn spawn_sleep_remediation_execution(
        &mut self,
        area: crate::sleepremediate::RemediationArea,
        operation: crate::sleepremediate::RemediationOperation,
        rollback: bool,
    ) {
        self.sleep_remediation_in_progress = Some(area);
        self.sleep_remediation_status = None;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-sleepfix".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::sleepremediate::run_with_elevation(operation);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::SleepRemediationFinished {
                    area,
                    operation,
                    rollback,
                    result,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.sleep_remediation_in_progress = None;
            crate::logging::log_line(&format!("sleep remediation worker spawn failed: {err}"));
            let strings = crate::i18n::strings(self.lang);
            self.status_message = Some(format!(
                "{}: {err}",
                strings.status_sleep_remediation_start_failed
            ));
        }
    }

    /// Explicit detailed-report button. SleepStudy is skipped only when the
    /// capability snapshot positively proves that Modern Standby is absent;
    /// an unknown probe still allows the read-only attempt. Energy is
    /// generated on Windows regardless. Everything is read-only diagnostics.
    pub(crate) fn generate_detailed_sleep_report(&mut self) {
        if self.detailed_report_in_progress {
            self.status_message = Some(
                crate::i18n::strings(self.lang)
                    .status_detailed_report_in_progress
                    .to_owned(),
            );
            return;
        }
        self.detailed_report_in_progress = true;
        self.detailed_report_result = None;
        let sleepstudy_support = self
            .sleep_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.capabilities.sleepstudy_supported());
        let output_dir = self.sleep_config_dir();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-sleep-report".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::sleepreport::generate_detailed_reports(
                    &output_dir,
                    sleepstudy_support,
                );
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::DetailedSleepReportFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.detailed_report_in_progress = false;
            self.detailed_report_result = Some(Err(format!("report worker could not start: {err}")));
        }
    }

    /// Start the PBUTTONACTION worker chain matching the current config intent.
    /// Non-default actions capture originals before writing; System default is
    /// a restore operation. There is no separate click queue: completion
    /// handlers compare the finished operation's target with the latest config
    /// and immediately start the next operation when they differ.
    fn start_power_button_op(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: power-button convergence skipped");
            return;
        }
        if self.power_button_op_in_progress {
            return;
        }
        let branches = (
            self.store.config.power_button_action_ac,
            self.store.config.power_button_action_dc,
        );
        let managed = crate::power_button::branches_managed(branches.0, branches.1);
        if !managed && self.store.config.windows.power_button_backup.is_empty() {
            return;
        }
        self.power_button_op_in_progress = true;
        if !managed {
            self.spawn_power_button_restore();
        } else {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let targets = crate::power_button::target_schemes(&configured);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("minibook-toolkit-button-capture".to_owned())
                .spawn(move || {
                    let (captured, errors) = crate::power_button::capture_values(&targets);
                    let _ = tx.send(BackendEvent::PowerButtonCaptureFinished {
                        branches,
                        captured,
                        errors,
                    });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.power_button_op_in_progress = false;
                crate::logging::log_line(&format!(
                    "power-button capture worker spawn failed: {err}"
                ));
                self.status_message = Some(format!("Power button capture could not start: {err}"));
            }
        }
    }

    fn spawn_power_button_apply(
        &mut self,
        schemes: Vec<String>,
        branches: (PowerButtonAction, PowerButtonAction),
    ) {
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-button-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result =
                    crate::power_button::apply_action_branches(&schemes, branches.0, branches.1);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::PowerButtonApplyFinished {
                    branches,
                    result,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.power_button_op_in_progress = false;
            crate::logging::log_line(&format!("power-button apply worker spawn failed: {err}"));
            self.status_message = Some(format!("Power button apply could not start: {err}"));
        }
    }

    fn spawn_power_button_restore(&mut self) {
        let backup = self.store.config.windows.power_button_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-button-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::power_button::restore_values(&backup);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::PowerButtonRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.power_button_op_in_progress = false;
            crate::logging::log_line(&format!("power-button restore worker spawn failed: {err}"));
            self.status_message = Some(format!("Power button restore could not start: {err}"));
        }
    }

    fn continue_power_button_ops_if_needed(
        &mut self,
        finished_branches: (PowerButtonAction, PowerButtonAction),
    ) {
        let current = (
            self.store.config.power_button_action_ac,
            self.store.config.power_button_action_dc,
        );
        if current != finished_branches {
            self.start_power_button_op();
        }
    }

    /// Resolve the lid intent from the current config — the single decision
    /// point shared by the worker starter and the convergence comparison.
    fn current_lid_intent(&self) -> crate::lid::LidIntent {
        crate::lid::resolve(
            self.store.config.agent_mode,
            self.store.config.lid_custom_action,
            self.store.config.lid_action_ac,
            self.store.config.lid_action_dc,
        )
    }

    /// Start the lid resolver worker chain matching the resolved intent,
    /// unless one is already running. Managed intents capture originals
    /// before writing; the fully-unmanaged state restores leftovers. Rapid
    /// config changes converge through the completion handlers re-resolving.
    fn start_lid_resolver_op(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: lid-action convergence skipped");
            return;
        }
        if self.lid_resolver_op_in_progress {
            return;
        }
        let intent = self.current_lid_intent();
        let managed = crate::lid::intent_managed(intent);
        if !managed && self.store.config.windows.lid_backup.is_empty() {
            // Already converged: nothing managed and nothing left to restore.
            return;
        }
        self.lid_resolver_op_in_progress = true;
        if !managed {
            self.spawn_lid_resolver_restore();
        } else {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("minibook-toolkit-lid-capture".to_owned())
                .spawn(move || {
                    let (captured, errors) = crate::lid::capture_values(&configured);
                    let _ = tx.send(BackendEvent::LidResolverCaptureFinished {
                        intent,
                        captured,
                        errors,
                    });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.lid_resolver_op_in_progress = false;
                crate::logging::log_line(&format!("lid capture worker spawn failed: {err}"));
                self.status_message = Some(format!("Lid action capture could not start: {err}"));
            }
        }
    }

    fn spawn_lid_resolver_apply(&mut self, intent: crate::lid::LidIntent) {
        let backup = self.store.config.windows.lid_backup.clone();
        let configured = configured_scheme_guids(&self.store.config.windows);
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-lid-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, purged) = crate::lid::apply_intent(&backup, &configured, intent);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidResolverApplyFinished {
                    intent,
                    result,
                    purged,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_resolver_op_in_progress = false;
            crate::logging::log_line(&format!("lid apply worker spawn failed: {err}"));
            self.status_message = Some(format!("Lid action apply could not start: {err}"));
        }
    }

    fn spawn_lid_resolver_restore(&mut self) {
        let backup = self.store.config.windows.lid_backup.clone();
        let schemes: Vec<String> = backup.keys().cloned().collect();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-lid-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::lid::restore_subset(&backup, &schemes);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidResolverRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_resolver_op_in_progress = false;
            crate::logging::log_line(&format!("lid restore worker spawn failed: {err}"));
            self.status_message = Some(format!("Lid action restore could not start: {err}"));
        }
    }

    fn continue_lid_resolver_ops_if_needed(&mut self, finished_intent: crate::lid::LidIntent) {
        if self.current_lid_intent() != finished_intent {
            self.start_lid_resolver_op();
        }
    }

    /// Settings/round-7 lid configuration entry point: any change to native
    /// lid branches, the custom action or agent mode re-resolves and starts
    /// the convergence chain.
    pub(crate) fn reconfigure_lid(&mut self) {
        self.save_config();
        self.start_lid_resolver_op();
    }

    /// Start the persistent agent-settings worker chain matching the current
    /// `config.agent_mode` intent, unless one is already running. There is no
    /// separate toggle queue: the completion handler re-reads the config,
    /// so rapid toggles converge on the latest intent automatically.
    fn start_lid_op(&mut self) {
        if validation_safe_mode() {
            crate::logging::log_line("validation safe mode: agent-mode persistent convergence skipped");
            return;
        }
        if self.lid_op_in_progress {
            return;
        }
        let enabled = self.store.config.agent_mode;
        if !enabled && self.store.config.windows.agent_sleep_backup.is_empty() {
            // Already converged: agent mode off and nothing left to restore.
            // (Round 7: legacy agent_lid_backup entries migrate into the
            // unified lid backup at load, so only the sleep backup matters
            // for this chain's convergence check.)
            return;
        }
        self.lid_op_in_progress = true;
        if enabled {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("minibook-toolkit-agent-capture".to_owned())
                .spawn(move || {
                    let captured = crate::agent::capture_phase(&configured);
                    let _ = tx.send(BackendEvent::AgentCaptureFinished { captured });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.lid_op_in_progress = false;
                crate::logging::log_line(&format!("agent capture worker spawn failed: {err}"));
                self.status_message =
                    Some(format!("Agent mode capture could not start: {err}"));
            }
        } else {
            self.spawn_lid_restore();
        }
    }

    fn spawn_lid_apply(&mut self, schemes: Vec<String>) {
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-agent-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::agent::apply_agent_zeros(&schemes);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidApplyFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_op_in_progress = false;
            crate::logging::log_line(&format!("agent apply worker spawn failed: {err}"));
            self.status_message = Some(format!("Agent mode apply could not start: {err}"));
        }
    }

    fn spawn_lid_restore(&mut self) {
        let sleep_backup = self.store.config.windows.agent_sleep_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("minibook-toolkit-agent-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::agent::restore_agent_values(&sleep_backup);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_op_in_progress = false;
            crate::logging::log_line(&format!("agent restore worker spawn failed: {err}"));
            self.status_message = Some(format!("Agent restore could not start: {err}"));
        }
    }

    /// After an agent operation chain completes, the system materializes the
    /// operation's target — not necessarily the latest user intent. When they
    /// differ the opposite operation starts immediately; otherwise the state
    /// has converged.
    fn continue_lid_ops_if_needed(&mut self, finished_enable: bool) {
        if self.store.config.agent_mode != finished_enable {
            self.start_lid_op();
        }
    }

    fn open_config(&mut self) {
        self.save_config();
        let path = self.store.path().to_path_buf();
        #[cfg(windows)]
        let mut command = std::process::Command::new("notepad.exe");
        #[cfg(not(windows))]
        let mut command = std::process::Command::new("xdg-open");
        command.arg(&path);
        crate::process::hide_console_window(&mut command);
        let result = command.spawn();
        match result {
            Ok(_) => self.status_message = Some("Configuration opened".to_owned()),
            Err(err) => {
                self.status_message = Some(format!("Could not open config: {err}"));
                crate::logging::log_line(&format!(
                    "open config failed for {}: {err}",
                    path.display()
                ));
            }
        }
    }

    fn request_exit(&mut self, ctx: &egui::Context) {
        self.request_exit_reason(ctx, "exit requested from tray menu");
    }

    /// Graceful shutdown with an explicit log reason. The display-unlock
    /// phoenix flow depends on this being a clean exit: every display-mode
    /// write or driver restart happens only after this process — and its
    /// OpenGL context — is fully gone.
    pub(crate) fn request_exit_reason(&mut self, ctx: &egui::Context, reason: &str) {
        crate::logging::log_line(reason);
        self.flush_pending_widget_position();
        self.save_config();
        self.exit_requested = true;
        // The close must target the root viewport explicitly: display-flow
        // callers execute inside the settings viewport's render pass, and
        // an untargeted close lands there — the child window disappears,
        // the root lives on, and the process the guard is waiting on never
        // dies (measured in round-31: the trial aborted after ten seconds
        // of exactly that). Closing the root viewport ends the application.
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        // Hard-exit backstop. Everything durable is already saved above,
        // and the phoenix contract cannot trust this process to die
        // gracefully any more than it trusts it to survive: if the event
        // loop is still running after the grace window — a wedged repaint,
        // a driver stall in teardown — the process exits outright rather
        // than standing the guard up again.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            std::process::exit(0);
        });
    }

    /// Persist the config and report whether the durable write succeeded.
    /// Most preference callers only log failure, but backup/state-machine
    /// boundaries must use the boolean and refuse the following system write
    /// when the original state is not durable.
    pub(crate) fn save_config(&mut self) -> bool {
        if let Err(err) = self.store.save() {
            crate::logging::log_line(&format!("config save failed: {err}"));
            false
        } else {
            self.config_file_stamp = config_stamp(self.store.path());
            true
        }
    }

    // ---------------------------------------------------------------------
    // Settings actions (deferred out of the settings viewport pass)
    // ---------------------------------------------------------------------

    fn apply_settings_action(&mut self, ctx: &egui::Context, action: SettingsAction) {
        match action {
            SettingsAction::SetLanguage(language) => {
                self.store.config.language = language;
                let new_lang = crate::i18n::resolve(language);
                self.save_config();
                if new_lang != self.lang {
                    self.lang = new_lang;
                    if let Some(tray) = &mut self.tray {
                        tray.rebuild_language(new_lang, self.effective_mode);
                    }
                }
            }
            SettingsAction::SetEsPreference(mode, preference) => {
                self.store.config.modes.slot_mut(mode).es_preference = Some(preference);
                self.save_config();
                crate::logging::log_line(&format!(
                    "es_preference for {} set to {:?} via settings",
                    mode.label(),
                    preference
                ));
            }
            SettingsAction::SetBrightness(mode, brightness) => {
                self.store.config.modes.slot_mut(mode).brightness = brightness;
                self.save_config();
                crate::logging::log_line(&format!(
                    "brightness override for {} set to {:?} via settings",
                    mode.label(),
                    brightness
                ));
                #[cfg(windows)]
                self.apply_brightness_override(mode, brightness);
            }
            SettingsAction::SetPowerButton(action) => self.set_power_button_action(action),
            SettingsAction::SetPowerButtonBranch(ac_branch, action) => {
                self.set_power_button_branch(ac_branch, action);
            }
            SettingsAction::SetLidBranch(ac_branch, action) => {
                if ac_branch {
                    self.store.config.lid_action_ac = action;
                } else {
                    self.store.config.lid_action_dc = action;
                }
                crate::logging::log_line(&format!(
                    "native lid {} branch changed to {action:?}",
                    if ac_branch { "AC" } else { "battery" }
                ));
                self.reconfigure_lid();
            }
            SettingsAction::SetLidCustomAction(action) => {
                self.store.config.lid_custom_action = action;
                crate::logging::log_line(&format!("custom lid action changed to {action:?}"));
                self.reconfigure_lid();
            }
            SettingsAction::SetLidCustomMode(slug) => {
                // Payload-only change: affects what runs when the lid closes,
                // never the system writes, so no resolver convergence needed.
                self.store.config.lid_custom_mode = slug;
                self.save_config();
            }
            SettingsAction::SetLidCustomCommand(command) => {
                self.store.config.lid_custom_command = command;
                self.save_config();
            }
            SettingsAction::ToggleWidgetOnTop => {
                let wanted = !self.store.config.widget_always_on_top;
                self.store.config.widget_always_on_top = wanted;
                self.save_config();
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if wanted {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                }));
            }
            SettingsAction::SetOpacity(opacity) => {
                self.store.config.widget_opacity = opacity.clamp(0.3, 1.0);
                self.save_config();
            }
            SettingsAction::SetHook(mode, command) => {
                let hooks = &mut self.store.config.hooks;
                match mode {
                    Mode::Eco => hooks.on_eco = command,
                    Mode::Normal => hooks.on_normal = command,
                    Mode::Max => hooks.on_max = command,
                }
                self.save_config();
            }
            SettingsAction::SetFanMode(mode, fan_mode) => {
                self.apply_fan_mode(mode, fan_mode);
            }
            SettingsAction::SetRaplControlEnabled(enabled) => {
                self.store.config.hardware.rapl_control_enabled = enabled;
                self.save_config();
                crate::logging::log_line(&format!(
                    "rapl per-mode control {} via settings",
                    if enabled { "enabled" } else { "disabled" }
                ));
                // Enabling takes effect at the next mode switch or startup;
                // when a real product mode is currently effective, apply the
                // profile now so the checkbox is not a dead promise.
                if enabled && !validation_safe_mode() {
                    if let Some(mode) = self.effective_mode {
                        if !self.switch_in_progress {
                            let hardware = self.store.config.hardware;
                            let tx = self.backend_tx.clone();
                            let egui_ctx = self.egui_ctx.clone();
                            let spawn_result = thread::Builder::new()
                                .name("minibook-toolkit-rapl-reenable".to_owned())
                                .spawn(move || {
                                    if let Some(result) = rapl_apply_task(mode, &hardware) {
                                        let _ = tx.send(BackendEvent::RaplApplyFinished { mode, result });
                                        egui_ctx.request_repaint();
                                    }
                                });
                            if let Err(err) = spawn_result {
                                crate::logging::log_line(&format!(
                                    "rapl re-enable worker spawn failed: {err}"
                                ));
                            }
                        }
                    }
                }
            }
            SettingsAction::SetRaplProfile(mode, profile) => {
                *self.store.config.hardware.profile_mut(mode) = profile;
                self.save_config();
                crate::logging::log_line(&format!(
                    "rapl profile for {} edited: pl1 {} mW/{} ms, pl2 {} mW/{} ms",
                    mode.label(),
                    profile.pl1_mw,
                    profile.pl1_tau_ms,
                    profile.pl2_mw,
                    profile.pl2_tau_ms
                ));
            }
            SettingsAction::RequestHwSnapshot => {
                self.request_hw_snapshot();
            }
            SettingsAction::ClickSupervisedRecovery => {
                self.click_supervised_recovery();
            }
            SettingsAction::DeployHwService => {
                self.hw_setup_op(true);
            }
            SettingsAction::RemoveHwService => {
                self.hw_setup_op(false);
            }
            SettingsAction::ResetRaplToStock => {
                self.reset_rapl_to_stock();
            }
            SettingsAction::ResetRaplProfileDefaults(mode) => {
                let defaults = crate::config::HardwareConfig::default();
                *self.store.config.hardware.profile_mut(mode) = defaults.profile_for(mode);
                self.save_config();
                crate::logging::log_line(&format!(
                    "rapl profile for {mode} reset to product defaults via settings"
                ));
            }
            SettingsAction::RequestDeviceScan => {
                self.request_device_scan();
            }
            SettingsAction::ExportDeviceReport => {
                self.export_device_report();
            }
            SettingsAction::FetchStableGfxDriver => {
                self.fetch_stable_gfx_driver();
            }
            SettingsAction::FetchFactoryPackage => {
                self.fetch_factory_package();
            }
            SettingsAction::RunOnboardingWizard => {
                self.open_onboarding();
            }
            SettingsAction::SetHotkeysEnabled(enabled) => {
                self.store.config.hotkeys.enabled = enabled;
                self.save_config();
                crate::logging::log_line(&format!(
                    "global hotkeys {} via settings",
                    if enabled { "enabled" } else { "disabled" }
                ));
                self.rebind_hotkeys();
            }
            SettingsAction::SetHotkeyBinding(action, spec_string) => {
                *self.store.config.hotkeys.binding_mut(action) = spec_string.clone();
                self.save_config();
                crate::logging::log_line(&format!(
                    "hotkey {} bound to {:?}",
                    action.slug(),
                    if spec_string.is_empty() {
                        "<unbound>".to_owned()
                    } else {
                        spec_string
                    }
                ));
                self.rebind_hotkeys();
            }
            SettingsAction::SetHotkeyCapture(capturing) => {
                self.suspend_hotkeys_for_capture(capturing);
            }
            SettingsAction::SetAutomationEnabled(enabled) => {
                self.store.config.automation.enabled = enabled;
                self.save_config();
                crate::logging::log_line(&format!(
                    "per-app automation {} via settings",
                    if enabled { "enabled" } else { "disabled" }
                ));
                self.reconfigure_automation_monitor();
            }
            SettingsAction::AddAutomationRule => {
                self.store
                    .config
                    .automation
                    .rules
                    .push(crate::config::AutomationRuleConfig {
                        process: String::new(),
                        mode: Mode::Normal.slug().to_owned(),
                    });
                self.save_config();
            }
            SettingsAction::RemoveAutomationRule(index) => {
                if index < self.store.config.automation.rules.len() {
                    self.store.config.automation.rules.remove(index);
                    self.save_config();
                }
            }
            SettingsAction::SetAutomationRuleProcess(index, process) => {
                if let Some(rule) = self.store.config.automation.rules.get_mut(index) {
                    rule.process = process.clone();
                    self.save_config();
                }
            }
            SettingsAction::SetAutomationRuleMode(index, mode) => {
                if let Some(rule) = self.store.config.automation.rules.get_mut(index) {
                    rule.mode = mode.slug().to_owned();
                    self.save_config();
                }
            }
        }
    }

    /// Write an explicit per-mode brightness override into the mode's scheme
    /// (validation defect D7: brightness policy must be user-visible and
    /// user-controlled, never hidden). Unmanaged modes are never written.
    #[cfg(windows)]
    fn apply_brightness_override(&self, mode: Mode, brightness: Option<u32>) {
        let Some(percent) = brightness else {
            return;
        };
        let scheme = match mode {
            Mode::Eco => self.store.config.windows.eco_scheme.clone(),
            Mode::Normal => self.store.config.windows.normal_scheme.clone(),
            Mode::Max => self.store.config.windows.max_scheme.clone(),
        };
        let Some(scheme) = scheme else { return };
        thread::Builder::new()
            .name("minibook-toolkit-brightness".to_owned())
            .spawn(move || {
                let result = crate::backend::windows::write_brightness(&scheme, percent);
                match result {
                    Ok(()) => {
                        let _ = crate::backend::windows::reactivate_active_scheme();
                        crate::logging::log_line(&format!(
                            "brightness override {percent}% written to scheme {scheme}"
                        ));
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!(
                            "brightness override write failed for {scheme}: {err}"
                        ));
                    }
                }
            })
            .map(|_| ())
            .unwrap_or_else(|err| {
                crate::logging::log_line(&format!("brightness worker spawn failed: {err}"));
            });
    }

    // ---------------------------------------------------------------------
    // Config-file external change handling (manual TOML coexistence)
    // ---------------------------------------------------------------------

    /// Poll the config file stamp at most once per logic pass. Called only
    /// when at least one window is visible — hidden state stays zero-load —
    /// plus whenever the panel opens. External edits are reloaded after a
    /// short settle delay so an editor's write-then-save sequence lands as
    /// one consistent parse.
    fn maybe_reload_config(&mut self, ctx: &egui::Context) {
        let stamp = config_stamp(self.store.path());
        if stamp != self.config_file_stamp {
            self.config_file_stamp = stamp;
            // Ignore our own writes: the stamp was refreshed inside save_config.
            // A foreign write changes the stamp without going through save_config.
            if self.pending_config_reload.is_none() {
                self.pending_config_reload = Some(Instant::now() + Duration::from_millis(600));
            }
        }
        if let Some(deadline) = self.pending_config_reload {
            if Instant::now() >= deadline {
                self.pending_config_reload = None;
                // Never clobber in-flight backup operations: convergence state
                // lives in the file mid-operation and a reload could strand it.
                if self.lid_op_in_progress
                    || self.power_button_op_in_progress
                    || self.rtcwake_op_in_progress
                    || self.sleep_remediation_in_progress.is_some()
                {
                    self.pending_config_reload = Some(Instant::now() + Duration::from_secs(2));
                    return;
                }
                self.reload_config_from_disk(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
    }

    fn reload_config_from_disk(&mut self, ctx: &egui::Context) {
        let path = self.store.path().to_path_buf();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let Ok(parsed) = toml::from_str::<crate::config::Config>(&text) else {
            crate::logging::log_line("external config edit ignored: invalid TOML");
            return;
        };
        crate::logging::log_line("external config edit picked up; applying");
        let old = self.store.config.clone();

        // Structural truth that must never jump backwards mid-operation:
        // backup maps are operation state, and a reload during worker flight
        // is already excluded above.
        self.store.config = parsed.clone();

        // Apply user-facing deltas through the same machinery as UI edits.
        if parsed.autostart != old.autostart {
            if let Err(err) = crate::autostart::set_enabled(parsed.autostart) {
                crate::logging::log_line(&format!("autostart external apply failed: {err}"));
            }
            if let Some(tray) = &mut self.tray {
                tray.update_autostart_state(parsed.autostart);
            }
        }
        if parsed.language != old.language {
            let new_lang = crate::i18n::resolve(parsed.language);
            if new_lang != self.lang {
                self.lang = new_lang;
                if let Some(tray) = &mut self.tray {
                    tray.rebuild_language(new_lang, self.effective_mode);
                }
            }
        }
        if parsed.agent_mode != old.agent_mode || parsed.keep_screen_on != old.keep_screen_on {
            let _ = crate::execstate::apply(parsed.agent_mode, parsed.keep_screen_on);
            if let Some(tray) = &mut self.tray {
                tray.update_agent_mode_state(parsed.agent_mode);
                tray.update_keep_screen_on_state(parsed.keep_screen_on);
            }
            self.start_lid_op();
        }
        // Round 7: anything that can alter the lid resolution — agent mode,
        // native branches, custom action — re-converges the resolver chain.
        if parsed.agent_mode != old.agent_mode
            || parsed.lid_action_ac != old.lid_action_ac
            || parsed.lid_action_dc != old.lid_action_dc
            || parsed.lid_custom_action != old.lid_custom_action
        {
            self.start_lid_resolver_op();
        }
        if parsed.power_button_action_ac != old.power_button_action_ac
            || parsed.power_button_action_dc != old.power_button_action_dc
        {
            if let Some(tray) = &mut self.tray {
                let uniform = if parsed.power_button_action_ac == parsed.power_button_action_dc {
                    Some(parsed.power_button_action_ac)
                } else {
                    None
                };
                tray.update_power_button_action(uniform);
            }
            self.start_power_button_op();
        }
        if parsed.hibernate_after_sleep_minutes_ac != old.hibernate_after_sleep_minutes_ac
            || parsed.hibernate_after_sleep_minutes_dc != old.hibernate_after_sleep_minutes_dc
        {
            crate::logging::log_line(&format!(
                "sleep guardian thresholds externally changed to AC={}min DC={}min; converging RTCWAKE",
                parsed.hibernate_after_sleep_minutes_ac, parsed.hibernate_after_sleep_minutes_dc
            ));
            self.start_rtcwake_op();
        }
        if parsed.show_widget != old.show_widget {
            let visible = parsed.show_widget;
            self.widget.visible = visible;
            if let Some(tray) = &mut self.tray {
                tray.update_widget_state(visible);
            }
            if visible {
                // Same machinery as the tray toggle: a re-shown widget must
                // re-assert its persisted position, not the creation-time
                // default the window was born with (validation defect D3).
                let pos = self.widget_target_position(ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                self.widget.shown_at = Some(Instant::now());
            } else {
                self.widget.shown_at = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        if parsed.widget_always_on_top != old.widget_always_on_top {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                if parsed.widget_always_on_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                },
            ));
        }
        // Hotkey section edits re-register globally. The comparison is the
        // whole section: any difference rebuilds the full set because
        // registration is all-or-nothing per rebind by design.
        if parsed.hotkeys != old.hotkeys {
            crate::logging::log_line("hotkey configuration externally edited; rebinding");
            self.rebind_hotkeys();
        }
        // Automation edits converge the monitor thread (enable switch only —
        // rules are read live per evaluation, so they apply by themselves).
        if parsed.automation.enabled != old.automation.enabled {
            crate::logging::log_line("automation enable state externally edited; reconverging");
            self.reconfigure_automation_monitor();
        }
        // widget_opacity needs no command: it is a render-time alpha read from
        // the config on every frame, and this pass already repaints.
        if let Some(state) = self.settings.as_mut() {
            // Refresh edit mirrors so the settings window reflects the file.
            state.hook_eco = parsed.hooks.on_eco.clone();
            state.hook_normal = parsed.hooks.on_normal.clone();
            state.hook_max = parsed.hooks.on_max.clone();
            state.initialize_brightness(&parsed.modes);
            state.lid_command_edit = parsed.lid_custom_command.clone();
            state.automation_process_edits = parsed
                .automation
                .rules
                .iter()
                .map(|rule| rule.process.clone())
                .collect();
        }
    }

    fn track_widget_position(&mut self, ctx: &egui::Context) {
        // Never persist positions reported for a hidden window: they can be
        // creation-time artifacts rather than user-placed geometry (the
        // round-5 (-2,-2) defect class). A hidden widget has no meaningful
        // position to save at all — the persisted value is only re-applied
        // at the moment the window becomes visible again.
        if !self.widget.visible {
            return;
        }
        let pos = ctx.input(|input| input.viewport().outer_rect.map(|rect| rect.min));
        if let Some(pos) = pos {
            if self.widget.last_outer_pos != Some(pos) {
                self.widget.last_outer_pos = Some(pos);
                self.widget.pending_position_save = Some((pos, Instant::now()));
                ctx.request_repaint_after(Duration::from_millis(700));
            }
        }
        if let Some((pos, since)) = self.widget.pending_position_save {
            if since.elapsed() >= Duration::from_millis(700) {
                self.store.config.widget_x = Some(pos.x.round());
                self.store.config.widget_y = Some(pos.y.round());
                self.widget.pending_position_save = None;
                self.save_config();
            }
        }
    }

    fn flush_pending_widget_position(&mut self) {
        if let Some((pos, _)) = self.widget.pending_position_save.take() {
            self.store.config.widget_x = Some(pos.x.round());
            self.store.config.widget_y = Some(pos.y.round());
        }
    }
}

impl eframe::App for ToolkitApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.exit_requested {
            // Closing the frameless widget means "back to tray", not process exit.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_widget_visible(ctx, false);
        }

        // Keep the battery monitor's context mirror aligned with the single
        // mode truth. This is one mutex word per UI pass, not a powerctl query.
        {
            let mut shared_mode = self
                .battery_mode_state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *shared_mode != self.effective_mode {
                *shared_mode = self.effective_mode;
            }
        }
        while let Ok(event) = self.backend_rx.try_recv() {
            self.process_backend_event(event);
        }
        while let Ok(event) = self.watcher_rx.try_recv() {
            self.process_watcher_event(event);
        }
        while let Ok(event) = self.lid_rx.try_recv() {
            self.process_lid_event(event);
        }
        while let Ok(event) = self.hotkey_rx.try_recv() {
            self.process_hotkey_event(ctx, event);
        }
        while let Ok(settled) = self.automation_rx.try_recv() {
            self.process_automation_event(settled);
        }
        // Sleep records are durable before these notifications arrive. Drain
        // the channel regardless, and use any durable transition/decision as
        // an event-driven invalidation of the immutable forensics snapshot.
        // No transition means no powercfg probing and no hidden idle cost.
        let mut sleep_state_changed = false;
        while let Ok(event) = self.sleepmonitor_rx.try_recv() {
            match event {
                crate::sleepmonitor::SleepMonitorEvent::SuspendRecorded { .. }
                | crate::sleepmonitor::SleepMonitorEvent::ResumeRecorded { .. }
                | crate::sleepmonitor::SleepMonitorEvent::GuardianDecision { .. } => {
                    sleep_state_changed = true;
                }
                // Warnings are already written to the diagnostic log. They do
                // not mutate the journal and must not trigger powercfg work.
                crate::sleepmonitor::SleepMonitorEvent::Warning(_) => {}
            }
        }
        if sleep_state_changed {
            self.invalidate_sleep_snapshot();
            if self.battery_snapshot.is_some() || self.battery_snapshot_loading {
                self.invalidate_battery_snapshot();
            }
        }
        while let Ok(command) = self.rx.try_recv() {
            self.process_command(ctx, command);
        }
        self.track_widget_position(ctx);
        // Transient status expiry. Passes happen at 1 Hz whenever anything is
        // visible, so expiry resolution is ±1 s there; when fully hidden the
        // text is invisible anyway and lazily expires on the next visible pass.
        if self.status_message != self.status_snapshot {
            self.status_snapshot = self.status_message.clone();
            self.status_fresh_at = self.status_message.as_ref().map(|_| Instant::now());
            // Once replaced, a message is never the sticky startup error again.
            self.status_sticky = false;
        }
        if !self.status_sticky {
            if let Some(fresh_at) = self.status_fresh_at {
                if fresh_at.elapsed() > Duration::from_secs(10) {
                    self.status_message = None;
                    self.status_snapshot = None;
                    self.status_fresh_at = None;
                }
            }
        }
        // Config-file watching is event-driven through the watcher thread
        // (round-6 measurement: a fully hidden app performs no frames at all,
        // so stamp polling gated on visibility never noticed edits made while
        // the widget was hidden). The check itself is a cheap in-process
        // metadata comparison and passes only happen on events, so running it
        // unconditionally does not violate the zero-idle invariant.
        self.maybe_reload_config(ctx);
        if self.widget.visible {
            // The widget window is fixed-size by design (the about panel swaps
            // between the two known sizes). Re-asserting the target size on
            // every logic pass is a cheap self-healing guard: the initial
            // creation size is unreliable on Windows/winit and display or DPI
            // changes can resize the window behind egui's back. This can never
            // fight the user because the window is not user-resizable.
            let size = if self.widget.about_open {
                ABOUT_SIZE
            } else {
                WIDGET_SIZE
            };
            // Send the size command only when the window actually deviates:
            // an unconditional SetWindowPos — even with an unchanged size —
            // makes Windows emit WM_SIZE/WM_WINDOWPOSCHANGED, winit turns
            // those into events, each event produces a frame, and the frame
            // re-sends the command: a measured perpetual-motion machine
            // (round-6 idle measurement: ~19% of one core with the widget
            // merely visible). The guard keeps the self-healing property —
            // DPI or display changes still deviate and get corrected — while
            // a conforming window costs zero frames.
            let current = ctx.input(|input| input.viewport().inner_rect.map(|rect| rect.size()));
            let deviates = match current {
                Some(current) => {
                    (current.x - size[0]).abs() > 1.0 || (current.y - size[1]).abs() > 1.0
                }
                None => true,
            };
            if deviates {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    size[0], size[1],
                )));
            }
            // Re-assert the target position across the first frames after a
            // show — see the comment in `set_widget_visible`.
            if self
                .widget
                .shown_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(500))
            {
                let pos = self.widget_target_position(ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            // 1 Hz live cadence while visible (spec invariant: live data at
            // 1-2 Hz only while visible): battery/CPU refresh plus the
            // shell-modal drag-completion position persistence.
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        // Child viewports render from LOGIC, not from `ui` — this is the
        // load-bearing architectural detail of the whole flyout design.
        // eframe runs a full pass (logic+ui) only when the root viewport or
        // one of its descendants is visible; a hidden root with no visible
        // children gets `update_logic_only`. The panel is created while the
        // widget is hidden — at that moment no descendant exists yet, so if
        // the viewport were shown from `ui()` the creation frame would never
        // run: a measured chicken-and-egg deadlock in round-6 validation
        // (click processed, anchor resolved, window never materialized).
        // Logic passes run in both worlds, so the immediate viewport is
        // re-shown every pass from here regardless of root visibility.
        self.show_panel_viewport(ctx);
        self.show_settings_viewport(ctx);
        self.show_onboarding_viewport(ctx);
        if self.panel.is_some() || self.settings.is_some() || self.onboarding.is_some() {
            // Root-level cadence guarantee: the child viewports issue their
            // own repaint requests, but those are forwarded through the
            // parent pass anyway — requesting here keeps the tick alive even
            // if the child window has not materialized yet.
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        // Consume deferred cross-viewport actions. These flags are set from
        // inside child viewport passes (where mutating sibling-window state
        // would be re-entrant) and must be consumed in logic for the same
        // hidden-root reason as above.
        if self.panel_close_requested {
            self.panel_close_requested = false;
            self.close_panel(ctx);
        }
        if self.settings_close_requested {
            self.settings_close_requested = false;
            self.close_settings(ctx);
        }
        if self.open_settings_clicked {
            self.open_settings_clicked = false;
            self.open_control_center(ctx);
        }
        if self.toggle_widget_clicked {
            self.toggle_widget_clicked = false;
            let next = !self.widget.visible;
            self.set_widget_visible(ctx, next);
        }
        let actions = std::mem::take(&mut self.settings_actions);
        for action in actions {
            self.apply_settings_action(ctx, action);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let strings = crate::i18n::strings(self.lang);
        let config_path = self.store.path().display().to_string();
        // Live data sampling happens here, inside the visible pass, at most
        // once per second: a hidden widget never reaches this code because
        // hidden windows produce no frames at all.
        if self.widget.visible && self.widget_last_sample.elapsed() >= Duration::from_millis(950) {
            self.widget_last_sample = Instant::now();
            self.widget_live.cpu_percent = self.widget_cpu.sample();
            self.widget_live.cpu_mhz = crate::sysmon::read_cpu_mhz();
            self.widget_live.battery = crate::sysmon::read_battery();
        }
        let widget_live = self.widget_live;
        let actions = show_widget(
            ui,
            self.effective_mode,
            self.store.config.agent_mode,
            self.store.config.keep_screen_on,
            self.status_message.as_deref(),
            self.widget.about_open,
            &config_path,
            strings,
            self.store.config.widget_opacity,
            &widget_live,
            self.store.config.display,
        );
        let ctx = ui.ctx().clone();
        for action in actions {
            match action {
                WidgetAction::SetMode(mode) => self.apply_mode(mode),
                WidgetAction::Hide => self.set_widget_visible(&ctx, false),
                WidgetAction::StartDrag => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    // Windows performs the actual move in a modal shell/winit drag
                    // operation. By the time it returns this timer is already due,
                    // producing the frame that observes and persists the final position.
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
                WidgetAction::CloseAbout => {
                    self.widget.about_open = false;
                    self.resize_window(&ctx);
                }
                WidgetAction::ToggleAgentMode => {
                    let next = !self.store.config.agent_mode;
                    self.set_agent_mode(next);
                }
                WidgetAction::ToggleKeepScreenOn => {
                    let next = !self.store.config.keep_screen_on;
                    self.set_keep_screen_on(next);
                }
                WidgetAction::DisplayOffNow => self.display_off_now(),
                WidgetAction::OpenControlCenter => self.open_control_center(&ctx),
            }
        }

        // Child viewports and their deferred actions are handled in `logic`
        // — see the architectural note there. `ui` only runs when the root
        // or a descendant is visible, which is exactly the wrong place to
        // create a window whose purpose is to exist while the root is hidden.
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl Drop for ToolkitApp {
    fn drop(&mut self) {
        self.flush_pending_widget_position();
        let _ = self.store.save();
    }
}

/// Scheme GUIDs currently recorded for the three MiniBook Toolkit schemes. Missing
/// entries (backend initialization never completed) are simply absent; the
/// agent orchestration still covers a foreign active scheme in that case.
fn configured_scheme_guids(windows: &crate::config::WindowsConfig) -> Vec<String> {
    [
        &windows.eco_scheme,
        &windows.normal_scheme,
        &windows.max_scheme,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect()
}

/// Cheap file identity for external-edit detection: modification time plus
/// length. Collisions inside one write batch are irrelevant because the
/// reload settles for 600 ms before parsing.
fn config_stamp(path: &std::path::Path) -> Option<(u64, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some((modified, metadata.len()))
}

/// The round-6 dark visual baseline: Windows 11 style dark surfaces with
/// softened contrast. Child viewports inherit the context-wide style.
fn dark_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    let accent = crate::theme::ui_accent();
    visuals.panel_fill = egui::Color32::from_rgb(26, 29, 37);
    visuals.window_fill = egui::Color32::from_rgb(28, 31, 40);
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(8);
    visuals.window_stroke = egui::Stroke::new(
        1.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 24),
    );

    // Unified product interaction language. egui already distinguishes
    // inactive/hovered/active; the polish pass makes those states visually
    // consequential and consistent instead of three near-identical grays.
    // Semantic mode colors stay reserved for Eco/Normal/Max themselves.
    for widgets in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widgets.corner_radius = egui::CornerRadius::same(7);
    }
    visuals.widgets.noninteractive.bg_stroke.color = egui::Color32::from_gray(90);
    visuals.widgets.inactive.weak_bg_fill =
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18);
    visuals.widgets.inactive.bg_fill =
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22);
    visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 30));
    visuals.widgets.hovered.weak_bg_fill = accent.gamma_multiply(0.30);
    visuals.widgets.hovered.bg_fill = accent.gamma_multiply(0.38);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, accent.gamma_multiply(1.15));
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    visuals.widgets.active.weak_bg_fill = accent.gamma_multiply(0.48);
    visuals.widgets.active.bg_fill = accent.gamma_multiply(0.55);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, accent.gamma_multiply(1.35));
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.2, egui::Color32::WHITE);
    visuals.selection.bg_fill = accent.gamma_multiply(0.45);
    visuals.selection.stroke = egui::Stroke::new(1.0, accent.gamma_multiply(1.3));
    visuals.hyperlink_color = accent.gamma_multiply(1.2);
    visuals
}
