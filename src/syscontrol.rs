//! System quick controls (round 10, phase 3): Wi-Fi/Bluetooth radios,
//! display brightness, master volume — the quick-panel toggles and sliders.
//!
//! Everything here uses documented, unprivileged operating-system surfaces:
//!
//! * **Radios** — the WinRT `Windows.Devices.Radios.Radio` API, which is
//!   exactly what Microsoft documents for radio control (there is no
//!   supported Win32 radio-toggle surface at all). Async operations are
//!   driven to completion on the calling worker thread with a tiny local
//!   `block_on` — no async runtime dependency. Radio writes are validated
//!   through `RadioAccessStatus`, never assumed: an unpackaged-app denial
//!   is reported honestly instead of faking success.
//! * **Brightness** — WMI `root\wmi` `WmiMonitorBrightness` (read) and
//!   `WmiMonitorBrightnessMethods.WmiSetBrightness` (write), the same
//!   surface Windows itself uses for internal panels. Live measurement on
//!   the MiniBook (round-10 probe): writes land visibly, but back-to-back
//!   writes within ~250 ms can be silently dropped, so the panel paces
//!   slider writes through a debounce rather than streaming them.
//! * **Volume** — Core Audio `IAudioEndpointVolume` on the default render
//!   endpoint, the documented master-volume interface.
//!
//! Non-Windows platforms get honest unsupported errors: Linux brightness,
//! volume and radio control are desktop-environment-specific (logind,
//! PipeWire/PulseAudio, NetworkManager/rfkill — all session-dependent) and
//! duplicating that matrix is outside the product's documented scope.

/// State of one radio kind as the panel renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioState {
    On,
    Off,
    /// Present but disabled by system policy (airplane mode, hardware
    /// switch, device disabled). Not toggleable through the radio API —
    /// rendered honestly instead of as a broken switch.
    Disabled,
}

impl RadioState {
    pub fn is_on(self) -> bool {
        matches!(self, RadioState::On)
    }
}

/// The two radio kinds the panel exposes. MobileBroadband/FM exist in the
/// API but not on this machine class; adding them later is additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RadioKind {
    WiFi,
    Bluetooth,
}

/// One physical/logical radio as enumerated.
#[derive(Debug, Clone)]
pub struct RadioInfo {
    pub kind: RadioKind,
    pub state: RadioState,
    pub name: String,
}

/// Aggregate quick-control snapshot: everything the quick panel needs for
/// its toggle/slider rows, read in one worker pass. `None` fields mean the
/// source is absent or unreadable — the row renders degraded, never fake.
#[derive(Debug, Clone, Default)]
pub struct QuickControlSnapshot {
    /// Wi-Fi state: `Some` when at least one Wi-Fi radio was enumerated.
    /// With multiple radios the worst-case interpretation wins: any `On`
    /// radio means the kind is on (toggling off must cover all of them).
    pub wifi: Option<RadioState>,
    pub bluetooth: Option<RadioState>,
    /// Display brightness percent 0-100 of the primary internal panel.
    pub brightness: Option<u32>,
    /// Master volume percent 0-100 and mute state.
    pub volume: Option<(u32, bool)>,
}

// ---------------------------------------------------------------------------
// Pure helpers (cross-platform, unit-tested)
// ---------------------------------------------------------------------------

/// Collapse a set of same-kind radios into one rendered state: any On wins
/// over Off; Disabled only when every radio is disabled; empty is absent.
pub fn collapse_radio_states(states: &[RadioState]) -> Option<RadioState> {
    if states.is_empty() {
        return None;
    }
    if states.iter().any(|state| *state == RadioState::On) {
        return Some(RadioState::On);
    }
    if states.iter().all(|state| *state == RadioState::Disabled) {
        return Some(RadioState::Disabled);
    }
    Some(RadioState::Off)
}

/// Volume scalar/percent conversion. The endpoint API is a float scalar
/// 0.0-1.0; the UI is integer percent. Rounding is nearest so a user-set
/// 50% reads back as 50%, not 49% (measured float granularity is 1/65536
/// on this driver — sub-percent noise the user never set).
pub fn volume_scalar_to_percent(scalar: f32) -> u32 {
    if !scalar.is_finite() {
        return 0;
    }
    (scalar.clamp(0.0, 1.0) * 100.0).round() as u32
}

pub fn volume_percent_to_scalar(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.0
}

/// Whether the platform implements quick controls at all.
pub fn platform_supported() -> bool {
    cfg!(windows)
}

/// The four panel controls, used for write-in-flight tracking and error
/// attribution. Ordering is stable: the index is the array slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickControlKind {
    WiFi,
    Bluetooth,
    Brightness,
    Volume,
}

impl QuickControlKind {
    pub const ALL: [QuickControlKind; 4] = [
        QuickControlKind::WiFi,
        QuickControlKind::Bluetooth,
        QuickControlKind::Brightness,
        QuickControlKind::Volume,
    ];

    pub fn index(self) -> usize {
        match self {
            QuickControlKind::WiFi => 0,
            QuickControlKind::Bluetooth => 1,
            QuickControlKind::Brightness => 2,
            QuickControlKind::Volume => 3,
        }
    }
}

/// Build the aggregated snapshot from one enumeration pass plus the
/// brightness/volume reads. Pure assembly logic, separated so the worker
/// is a sequence of reads and the decision of "which radios count" is
/// unit-testable.
pub fn snapshot_from_radios(
    radios: &[RadioInfo],
    brightness: Option<u32>,
    volume: Option<(u32, bool)>,
) -> QuickControlSnapshot {
    let collect = |kind: RadioKind| {
        let states: Vec<RadioState> = radios
            .iter()
            .filter(|radio| radio.kind == kind)
            .map(|radio| radio.state)
            .collect();
        collapse_radio_states(&states)
    };
    QuickControlSnapshot {
        wifi: collect(RadioKind::WiFi),
        bluetooth: collect(RadioKind::Bluetooth),
        brightness,
        volume,
    }
}

/// Read one full snapshot. Radio enumeration failure degrades honestly to
/// absent radio rows while brightness/volume still report — the sources
/// are independent and one broken pipe must not blind the others.
pub fn read_snapshot() -> QuickControlSnapshot {
    let radios = enumerate_radios().unwrap_or_default();
    snapshot_from_radios(&radios, read_brightness(), read_volume())
}

/// Slider-write pacing decision. `pending` is the debounced target value,
/// `in_flight` whether a write worker for this control is still running,
/// `last_write` the completion-start time of the previous write. A write is
/// due only when all three gates pass: there is something to write, no
/// write is running (in-flight writes already carry the newest pacing
/// window), and the pacing interval since the last write has elapsed —
/// the brightness driver drops writes arriving closer together (measured
/// live: silent drops inside ~400 ms).
pub fn slider_write_due(
    pending: Option<u32>,
    in_flight: bool,
    last_write: Option<std::time::Instant>,
    now: std::time::Instant,
    pacing: std::time::Duration,
) -> bool {
    if pending.is_none() || in_flight {
        return false;
    }
    match last_write {
        None => true,
        Some(instant) => now.duration_since(instant) >= pacing,
    }
}

// ---------------------------------------------------------------------------
// Windows implementation
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod imp {
    use super::{RadioInfo, RadioKind, RadioState};
    use std::future::{Future, IntoFuture};
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    /// Minimal correct block_on for WinRT async operations: parks the
    /// calling worker thread until the completion handler wakes it. WinRT
    /// operations are hot-start and complete on COM threads, so polling
    /// never spins. Used only on dedicated worker threads, never the UI.
    fn block_on<F: Future>(future: F) -> F::Output {
        struct ThreadWaker(std::thread::Thread);
        impl Wake for ThreadWaker {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
            fn wake_by_ref(self: &Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match Pin::as_mut(&mut future).poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    /// Per-thread COM/WinRT initialization, executed at most once. MTA is
    /// the correct model for both WinRT activation and WMI on this machine;
    /// repeated initializations are harmless no-ops inside COM itself.
    /// `RPC_E_CHANGED_MODE` (0x80010106) means someone before us initialized
    /// the thread as STA — reported honestly rather than silently working
    /// in the wrong apartment.
    fn ensure_com() -> Result<(), String> {
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
        thread_local! {
            static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        DONE.with(|done| {
            if done.get() {
                return Ok(());
            }
            let result = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            match result {
                Ok(()) => {
                    done.set(true);
                    Ok(())
                }
                Err(error) => {
                    // S_FALSE (0x00000001) means already initialized in a
                    // compatible model — success for our purposes. Anything
                    // else is a real failure.
                    if error.code().0 == 1 {
                        done.set(true);
                        Ok(())
                    } else {
                        Err(format!("COM/WinRT initialization failed: {error}"))
                    }
                }
            }
        })
    }

    // -- radios --------------------------------------------------------------

    fn map_kind(kind: windows::Devices::Radios::RadioKind) -> Option<RadioKind> {
        match kind {
            windows::Devices::Radios::RadioKind::WiFi => Some(RadioKind::WiFi),
            windows::Devices::Radios::RadioKind::Bluetooth => Some(RadioKind::Bluetooth),
            _ => None,
        }
    }

    fn map_state(state: windows::Devices::Radios::RadioState) -> RadioState {
        match state {
            windows::Devices::Radios::RadioState::On => RadioState::On,
            windows::Devices::Radios::RadioState::Off => RadioState::Off,
            _ => RadioState::Disabled,
        }
    }

    /// Enumerate Wi-Fi/Bluetooth radios. Failure of the whole enumeration
    /// is an error; individual unreadable radios are skipped (a radio
    /// disappearing mid-enumeration is normal USB/CNH reality, not a bug).
    pub fn enumerate_radios() -> Result<Vec<RadioInfo>, String> {
        use windows::Devices::Radios::Radio;
        ensure_com()?;
        let operation = Radio::GetRadiosAsync()
            .map_err(|error| format!("GetRadiosAsync failed to start: {error}"))?;
        let radios = block_on(operation.into_future())
            .map_err(|error| format!("radio enumeration failed: {error}"))?;
        let mut out = Vec::new();
        for radio in &radios {
            let (Ok(kind), Ok(state)) = (radio.Kind(), radio.State()) else {
                continue;
            };
            let Some(kind) = map_kind(kind) else {
                continue;
            };
            let name = radio
                .Name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_else(|_| String::new());
            out.push(RadioInfo {
                kind,
                state: map_state(state),
                name,
            });
        }
        Ok(out)
    }

    /// Set every radio of one kind to the requested power state. Returns a
    /// detail string with per-radio outcomes. Honest failure modes: no
    /// radios of the kind (absent), access denied by system/user policy
    /// (the unpackaged-app surface Microsoft documents as restricted),
    /// per-radio operation failures. Success requires at least one radio
    /// to have accepted; partial acceptance is reported as such.
    pub fn set_radio_state(kind: RadioKind, on: bool) -> Result<String, String> {
        use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioState as WinRadioState};
        ensure_com()?;
        let operation = Radio::GetRadiosAsync()
            .map_err(|error| format!("GetRadiosAsync failed to start: {error}"))?;
        let radios = block_on(operation.into_future())
            .map_err(|error| format!("radio enumeration failed: {error}"))?;
        let wanted = if on {
            WinRadioState::On
        } else {
            WinRadioState::Off
        };
        let mut attempts = 0;
        let mut accepted = 0;
        let mut details = Vec::new();
        for radio in &radios {
            let Ok(radio_kind) = radio.Kind() else {
                continue;
            };
            if map_kind(radio_kind) != Some(kind) {
                continue;
            }
            let name = radio
                .Name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_else(|_| "unnamed".to_owned());
            attempts += 1;
            match radio.SetStateAsync(wanted) {
                Ok(operation) => match block_on(operation.into_future()) {
                    Ok(RadioAccessStatus::Allowed) => {
                        accepted += 1;
                        details.push(format!("{name}: ok"));
                    }
                    Ok(status) => {
                        details.push(format!("{name}: access status {status:?}"));
                    }
                    Err(error) => {
                        details.push(format!("{name}: set failed: {error}"));
                    }
                },
                Err(error) => {
                    details.push(format!("{name}: operation failed to start: {error}"));
                }
            }
        }
        if attempts == 0 {
            return Err("no radio of this kind exists on the machine".to_owned());
        }
        let summary = details.join("; ");
        if accepted > 0 {
            Ok(summary)
        } else {
            Err(format!("no radio accepted the change ({summary})"))
        }
    }

    // -- brightness ------------------------------------------------------------

    #[cfg(windows)]
    mod brightness {
        use serde::{Deserialize, Serialize};

        #[derive(Deserialize, Debug)]
        #[allow(non_snake_case)]
        pub struct BrightnessRow {
            pub CurrentBrightness: Option<u8>,
            pub Active: Option<bool>,
        }

        #[derive(Deserialize, Debug)]
        #[allow(non_snake_case, non_camel_case_types)]
        pub struct MethodsRow {
            pub __Path: String,
            pub Active: Option<bool>,
        }

        #[derive(Serialize)]
        #[allow(non_snake_case)]
        pub struct SetBrightnessInput {
            pub Brightness: u8,
            pub Timeout: u32,
        }

        /// Class marker for deserialization generics; never instantiated.
        #[derive(Deserialize)]
        #[allow(non_camel_case_types)]
        pub struct WmiMonitorBrightnessMethods {}
    }

    /// Execute a closure with the thread-cached ROOT\WMI connection. The
    /// thread_local pattern matches sysmon's battery sampler: COM object
    /// creation cost is paid once per thread, never per call.
    fn with_root_wmi<R>(
        f: impl FnOnce(&wmi::WMIConnection) -> Result<R, String>,
    ) -> Result<R, String> {
        thread_local! {
            static CONN: std::cell::RefCell<Option<wmi::WMIConnection>> =
                const { std::cell::RefCell::new(None) };
        }
        CONN.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                match wmi::WMIConnection::with_namespace_path("ROOT\\WMI") {
                    Ok(connection) => *slot = Some(connection),
                    Err(error) => return Err(format!("WMI root\\wmi connection failed: {error}")),
                }
            }
            f(slot.as_ref().unwrap())
        })
    }

    /// Read the internal panel brightness percent, or None when the machine
    /// exposes no brightness-controllable display (desktop reality).
    pub fn read_brightness() -> Option<u32> {
        with_root_wmi(|connection| {
            let rows: Vec<brightness::BrightnessRow> = connection
                .raw_query("SELECT CurrentBrightness, Active FROM WmiMonitorBrightness")
                .map_err(|error| format!("brightness query failed: {error}"))?;
            Ok(rows
                .iter()
                .find(|row| row.Active.unwrap_or(true))
                .and_then(|row| row.CurrentBrightness)
                .map(|value| value as u32))
        })
        .ok()
        .flatten()
    }

    /// Write brightness percent to every active monitor instance. Detail
    /// string on success, honest error otherwise. NOTE: measured on the
    /// MiniBook — back-to-back writes within ~250 ms can drop silently, so
    /// the panel debounces; this function deliberately does NOT retry, the
    /// evidence of whether the write landed is the next read-back.
    pub fn write_brightness(percent: u32) -> Result<String, String> {
        let percent = percent.min(100);
        with_root_wmi(|connection| {
            let rows: Vec<brightness::MethodsRow> = connection
                .raw_query("SELECT __Path, Active FROM WmiMonitorBrightnessMethods")
                .map_err(|error| format!("brightness methods query failed: {error}"))?;
            let active: Vec<&brightness::MethodsRow> = rows
                .iter()
                .filter(|row| row.Active.unwrap_or(false))
                .collect();
            if active.is_empty() {
                return Err("no active brightness-controllable monitor found".to_owned());
            }
            let mut wrote = 0;
            let mut errors = Vec::new();
            for row in active {
                let input = brightness::SetBrightnessInput {
                    Brightness: percent as u8,
                    Timeout: 0,
                };
                // WmiSetBrightness has a void return type and no out
                // parameters — per the wmi crate contract the only valid
                // output type here is the unit type. (Measured live: asking
                // for a struct output fails deserialization even though the
                // write itself lands, which is how this was pinned down.)
                let result: Result<(), _> = connection
                    .exec_instance_method::<brightness::WmiMonitorBrightnessMethods, _>(
                        &row.__Path,
                        "WmiSetBrightness",
                        input,
                    );
                match result {
                    Ok(()) => wrote += 1,
                    Err(error) => errors.push(format!("WmiSetBrightness failed: {error}")),
                }
            }
            if wrote > 0 {
                Ok(format!("brightness {percent}% written to {wrote} monitor(s)"))
            } else {
                Err(errors.join("; "))
            }
        })
    }

    // -- volume ---------------------------------------------------------------

    /// Volume state of the default render endpoint: (percent, muted).
    pub fn read_volume() -> Option<(u32, bool)> {
        ensure_com().ok()?;
        let endpoint = endpoint_volume().ok()?;
        unsafe {
            let scalar = endpoint.GetMasterVolumeLevelScalar().ok()?;
            let muted = endpoint.GetMute().ok()?.as_bool();
            Some((super::volume_scalar_to_percent(scalar), muted))
        }
    }

    #[cfg(windows)]
    fn endpoint_volume() -> Result<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume, String> {
        use windows::Win32::Media::Audio::{
            eConsole, eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
        use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|error| format!("MMDeviceEnumerator creation failed: {error}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .map_err(|error| format!("no default audio render endpoint: {error}"))?;
            let _ = eConsole;
            device
                .Activate::<IAudioEndpointVolume>(windows::Win32::System::Com::CLSCTX_ALL, None)
                .map_err(|error| format!("endpoint volume activation failed: {error}"))
        }
    }

    /// Write master volume percent. The endpoint volume is a process-wide
    /// shared system control — no backup/restore semantics apply (it is
    /// literally the user's volume slider).
    pub fn write_volume(percent: u32) -> Result<String, String> {
        ensure_com()?;
        let endpoint = endpoint_volume()?;
        let scalar = super::volume_percent_to_scalar(percent);
        unsafe {
            endpoint
                .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
                .map_err(|error| format!("volume write failed: {error}"))?;
        }
        Ok(format!("volume {percent}% set"))
    }

    /// Write the master mute state. Same shared-control semantics as the
    /// volume level: no backup/restore, this IS the user's mute switch.
    pub fn write_mute(muted: bool) -> Result<String, String> {
        ensure_com()?;
        let endpoint = endpoint_volume()?;
        unsafe {
            endpoint
                .SetMute(muted, std::ptr::null())
                .map_err(|error| format!("mute write failed: {error}"))?;
        }
        Ok(format!("mute {} set", if muted { "on" } else { "off" }))
    }
}

#[cfg(windows)]
pub use imp::{enumerate_radios, read_brightness, read_volume, set_radio_state, write_brightness, write_mute, write_volume};

// ---------------------------------------------------------------------------
// Non-Windows: honest unsupported surface
// ---------------------------------------------------------------------------

#[cfg(not(windows))]
fn unsupported() -> String {
    "quick controls are not implemented on this platform: radios, brightness and volume are desktop-environment-specific on Linux".to_owned()
}

#[cfg(not(windows))]
pub fn enumerate_radios() -> Result<Vec<RadioInfo>, String> {
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn set_radio_state(kind: RadioKind, on: bool) -> Result<String, String> {
    let _ = (kind, on);
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn read_brightness() -> Option<u32> {
    None
}

#[cfg(not(windows))]
pub fn write_brightness(percent: u32) -> Result<String, String> {
    let _ = percent;
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn read_volume() -> Option<(u32, bool)> {
    None
}

#[cfg(not(windows))]
pub fn write_volume(percent: u32) -> Result<String, String> {
    let _ = percent;
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn write_mute(muted: bool) -> Result<String, String> {
    let _ = muted;
    Err(unsupported())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapse_any_on_wins_over_off() {
        assert_eq!(
            collapse_radio_states(&[RadioState::Off, RadioState::On]),
            Some(RadioState::On)
        );
        assert_eq!(
            collapse_radio_states(&[RadioState::Off]),
            Some(RadioState::Off)
        );
    }

    #[test]
    fn collapse_all_disabled_is_disabled() {
        assert_eq!(
            collapse_radio_states(&[RadioState::Disabled, RadioState::Disabled]),
            Some(RadioState::Disabled)
        );
        // Mixed disabled/off collapses to off: a disabled radio cannot be
        // toggled, but an off one can, and the switch controls what it can.
        assert_eq!(
            collapse_radio_states(&[RadioState::Disabled, RadioState::Off]),
            Some(RadioState::Off)
        );
        assert_eq!(collapse_radio_states(&[]), None);
    }

    #[test]
    fn volume_percent_roundtrip_is_nearest_not_truncated() {
        assert_eq!(volume_scalar_to_percent(0.5), 50);
        assert_eq!(volume_scalar_to_percent(0.0), 0);
        assert_eq!(volume_scalar_to_percent(1.0), 100);
        // Sub-percent driver noise never shows 99 for a user-set 100.
        assert_eq!(volume_scalar_to_percent(0.9999), 100);
        assert_eq!(volume_percent_to_scalar(50), 0.5);
        assert_eq!(volume_percent_to_scalar(137), 1.0);
        assert_eq!(volume_scalar_to_percent(f32::NAN), 0);
        assert_eq!(volume_scalar_to_percent(-0.5), 0);
    }

    #[test]
    fn snapshot_assembly_collapses_per_kind() {
        let radios = vec![
            RadioInfo {
                kind: RadioKind::WiFi,
                state: RadioState::On,
                name: "Wi-Fi".to_owned(),
            },
            RadioInfo {
                kind: RadioKind::Bluetooth,
                state: RadioState::Off,
                name: "BT".to_owned(),
            },
        ];
        let snapshot = snapshot_from_radios(&radios, Some(60), Some((16, false)));
        assert_eq!(snapshot.wifi, Some(RadioState::On));
        assert_eq!(snapshot.bluetooth, Some(RadioState::Off));
        assert_eq!(snapshot.brightness, Some(60));
        assert_eq!(snapshot.volume, Some((16, false)));
        // Absent kinds stay absent — the row hides rather than lying.
        let empty = snapshot_from_radios(&[], None, None);
        assert_eq!(empty.wifi, None);
        assert_eq!(empty.bluetooth, None);
    }

    #[test]
    fn slider_pacing_gates_all_three_conditions() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let pacing = Duration::from_millis(500);
        // Nothing pending → never due.
        assert!(!slider_write_due(None, false, None, now, pacing));
        // In-flight write blocks even an overdue pending value.
        assert!(!slider_write_due(Some(50), true, None, now, pacing));
        // First write with no history is due immediately.
        assert!(slider_write_due(Some(50), false, None, now, pacing));
        // Inside the pacing window: held back.
        let recent = now - Duration::from_millis(200);
        assert!(!slider_write_due(Some(50), false, Some(recent), now, pacing));
        // Past the window: due.
        let old = now - Duration::from_millis(600);
        assert!(slider_write_due(Some(50), false, Some(old), now, pacing));
    }

    #[test]
    fn quick_control_kind_indexes_are_stable_and_unique() {
        let mut seen = [false; 4];
        for kind in QuickControlKind::ALL {
            assert!(!seen[kind.index()]);
            seen[kind.index()] = true;
        }
        assert!(seen.iter().all(|slot| *slot));
    }
}
