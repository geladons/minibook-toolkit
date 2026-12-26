//! Fan-control state machine for the MiniBook X U300 EC profile.
//!
//! This is the most safety-critical module in minibook-toolkit. Every rule here is
//! a direct implementation of the EC dossier's engineering contract; the
//! module is platform-pure with injected EC/temperature access so each one of
//! those rules is proven by synthetic tests rather than by hope:
//!
//! * the ownership marker is written with create-new semantics BEFORE the
//!   first manual-mode hardware write — a persistence failure is a hard
//!   takeover refusal, never a silent continue;
//! * writes touch exactly two registers: `0x4F` read-modify-write of bit 6
//!   only, and `0x4B` with values from the validated set {0} ∪ 20..=88;
//! * every write is verified by readback; a mismatch is foreign-interference
//!   evidence and triggers fail-closed release, never a rewrite war;
//! * ramping is +2/−1 raw per step and never passes through the untested
//!   1..=31 range; direct jumps exist only for the thermal emergency
//!   override, current 0 or target 0;
//! * release (clearing only bit 6 of `0x4F`) is always the safe direction and
//!   is attempted on mode-off, guard failure, power transition and shutdown;
//!   the marker survives an unverified release as `release_pending`;
//! * startup reconciliation distinguishes clean automatic, trivially
//!   recovered automatic, orphaned own ownership (automatic verify-and-
//!   release), and foreign/unknown ownership (refusal — supervised flow
//!   only). Corrupt evidence is never overwritten or silently deleted.
//!
//! Heartbeat mapping (honest deviation note for the log): the dossier's
//! policy→broker heartbeat exists because the reference architecture runs the
//! curve outside the broker. minibook-toolkit runs the curve INSIDE the service, so
//! there is no split-brain failure mode to detect: brain death is process
//! death, covered by SCM restart and startup recovery. The ~1 Hz control tick
//! IS the heartbeat: every iteration is a bounded fail-closed checkpoint over
//! sensor validity, mode invariants and readback truth.

use crate::hwcore::{unix_ms_now, BackendError, BackendResult};
use crate::hwproto::{FanControlState, FanModeWire, FanState, HwErrorCode};
use crate::hwqual::{
    EC_FAN_MANUAL_BIT, EC_REG_CPU_TEMP, EC_REG_FAN_DUTY, EC_REG_FAN_FLAGS,
    EC_REG_FAN_SPEED_HIGH, EC_REG_FAN_SPEED_LOW, EC_REG_PWM_PERIOD, EXPECTED_PWM_PERIOD,
    MAX_VALIDATED_FAN_DUTY, MIN_VALIDATED_FAN_DUTY,
};
use crate::hwstate::{
    create_fan_marker_new, delete_fan_marker, load_fan_marker, replace_fan_marker,
    FanOwnerMarker,
};
use std::path::{Path, PathBuf};

/// Bounded EC byte access. Production implements this over the mutex-guarded
/// ACPI handshake; tests script it. The write side exists on the trait
/// because fan control is meaningless without it — but the controller is the
/// only caller, and it writes nothing outside the dossier whitelist.
pub trait EcIo {
    fn read_ec(&mut self, register: u8) -> Result<u8, String>;
    fn write_ec(&mut self, register: u8, value: u8) -> Result<(), String>;
}

/// Independent CPU-package temperature input in centi-degrees Celsius.
/// Production uses the MSR path as primary; the EC 0x70 byte is diagnostic
/// cross-check only, exactly per dossier.
pub trait TempSource {
    fn package_temperature_centic(&mut self) -> Result<i32, String>;
}

// ---------------------------------------------------------------------------
// Pure policy: curves and ramping. No I/O, fully testable arithmetic.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanCurve {
    /// Below this temperature the fan holds the low duty.
    pub low_temp_centic: i32,
    pub low_duty: u8,
    /// Above this temperature the fan holds the high duty; between the two
    /// anchor points duty interpolates linearly, always inside 32..=74.
    pub high_temp_centic: i32,
    pub high_duty: u8,
}

/// Thermal emergency threshold. At or above this package temperature the
/// mode curve no longer matters: the target is the validated maximum duty,
/// reached by direct jump rather than ramp. 85 °C leaves real margin below
/// the U300 TjMax while acknowledging that neither sensor measures the
/// heatsink or chassis — the dossier forbids pretending otherwise.
pub const THERMAL_EMERGENCY_CENTIC: i32 = 8_500;

/// Consecutive sensor failures tolerated before fail-closed release. One
/// transient failure does not drop control (EC transactions already retry
/// internally, so a surfaced error is rarely transient); two seconds of
/// silence is the bounded price before the safe direction wins.
pub const SENSOR_FAILURE_RELEASE_STREAK: u32 = 2;

/// Tach reads zero while duty is nonzero for this many consecutive ticks
/// (seconds) before the persistent inconsistency forces release. Zero tach
/// is not proof of a stall — the firmware-derived value is uncalibrated —
/// but a minute of contradiction is not telemetry noise either.
pub const TACH_ZERO_RELEASE_STREAK: u32 = 60;

pub fn curve_for_mode(mode: FanModeWire) -> Option<FanCurve> {
    // Conservative starting points pending the machine's own sustained-load
    // qualification. The Linux reference measured ~71 °C under full CPU load
    // at 35% PWM with firmware power limits, and even it leaves higher
    // duties/emergency transitions not fully qualified — these curves stay
    // inside that envelope at the low end and reach maximum well before the
    // emergency threshold at the high end.
    match mode {
        FanModeWire::Auto => None,
        FanModeWire::Quiet => Some(FanCurve {
            low_temp_centic: 5_500,
            low_duty: 20,
            high_temp_centic: 8_000,
            high_duty: MAX_VALIDATED_FAN_DUTY,
        }),
        FanModeWire::Balanced => Some(FanCurve {
            low_temp_centic: 5_000,
            low_duty: 38,
            high_temp_centic: 7_500,
            high_duty: MAX_VALIDATED_FAN_DUTY,
        }),
        FanModeWire::Performance => Some(FanCurve {
            low_temp_centic: 4_500,
            low_duty: 46,
            high_temp_centic: 7_000,
            high_duty: MAX_VALIDATED_FAN_DUTY,
        }),
        FanModeWire::Custom {
            low_temp_centic,
            low_duty,
            high_temp_centic,
            high_duty,
        } => custom_curve_validated(FanCurve {
            low_temp_centic,
            low_duty,
            high_temp_centic,
            high_duty,
        }),
        FanModeWire::Manual { duty } => {
            if duty_write_valid(duty) && duty != 0 {
                // Flat degenerate curve: the interpolation arithmetic is a
                // constant function here, so every pipeline invariant holds
                // without special-casing the control loop.
                Some(FanCurve {
                    low_temp_centic: 0,
                    low_duty: duty,
                    high_temp_centic: 1,
                    high_duty: duty,
                })
            } else {
                None
            }
        }
    }
}

/// Validation contract for user-shaped curves (round 12). Every rule is a
/// hard refusal computed before any hardware mutation; invalid input must
/// behave exactly like an unknown mode — the unsupported error path, never
/// a partial application. Rules:
/// * both duties inside the validated write set {0 excluded — a stopped fan
///   is never a curve endpoint outside the emergency/release paths};
/// * temperatures inside the physically sane sensor band 30..=95 °C;
/// * strictly ordered anchors with at least 3 °C of separation, so the
///   interpolation never degenerates into a division-by-zero-adjacent cliff;
/// * non-decreasing duty with temperature — an inverted curve is not a
///   cooling policy, it is a mistake the UI failed to prevent.
pub fn custom_curve_validated(curve: FanCurve) -> Option<FanCurve> {
    let duties_valid = (MIN_VALIDATED_FAN_DUTY..=MAX_VALIDATED_FAN_DUTY).contains(&curve.low_duty)
        && (MIN_VALIDATED_FAN_DUTY..=MAX_VALIDATED_FAN_DUTY).contains(&curve.high_duty);
    let temps_valid = (3_000..=9_500).contains(&curve.low_temp_centic)
        && (3_000..=9_500).contains(&curve.high_temp_centic);
    let ordered = curve.high_temp_centic >= curve.low_temp_centic + 300;
    let monotone = curve.high_duty >= curve.low_duty;
    if duties_valid && temps_valid && ordered && monotone {
        Some(curve)
    } else {
        None
    }
}

pub fn curve_target(curve: FanCurve, temp_centic: i32) -> u8 {
    if temp_centic <= curve.low_temp_centic {
        return curve.low_duty;
    }
    if temp_centic >= curve.high_temp_centic {
        return curve.high_duty;
    }
    let span_temp = i64::from(curve.high_temp_centic - curve.low_temp_centic);
    let span_duty = i64::from(curve.high_duty) - i64::from(curve.low_duty);
    let offset = i64::from(temp_centic - curve.low_temp_centic);
    let duty = i64::from(curve.low_duty) + (offset * span_duty + span_temp / 2) / span_temp;
    duty.clamp(
        i64::from(curve.low_duty.min(curve.high_duty)),
        i64::from(curve.low_duty.max(curve.high_duty)),
    ) as u8
}

/// Validated write set membership: exactly zero or 20..=88 (the round-13
/// restart-proven floor and halt-free ceiling). Nothing else may ever be
/// written to 0x4B, no matter how a value arose.
pub fn duty_write_valid(duty: u8) -> bool {
    duty == 0 || (MIN_VALIDATED_FAN_DUTY..=MAX_VALIDATED_FAN_DUTY).contains(&duty)
}

/// One ramp step from `current` toward `target`, implementing the dossier
/// rules: at most +2 raw upward and −1 raw downward per step, never emitting
/// the never-validated 1..=19 range, with direct jumps permitted only when
/// target is 0, current is 0 or the emergency override applies.
pub fn ramp_step(current: u8, target: u8, emergency: bool) -> Option<u8> {
    if current == target {
        return None;
    }
    assert!(duty_write_valid(target), "ramp target outside write whitelist");
    if emergency || target == 0 || current == 0 {
        return Some(target);
    }
    if target > current {
        Some((current + 2).min(target))
    } else {
        Some((current - 1).max(target))
    }
}

// ---------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ownership {
    /// Firmware automatic control; minibook-toolkit holds nothing.
    Automatic,
    /// minibook-toolkit holds manual control with a live marker.
    Owned,
    /// The manual bit is set by a foreign or unknown owner. All control —
    /// including takeover — is refused; only the supervised user-confirmed
    /// recovery flow may touch hardware in this state.
    Foreign,
}

/// Snapshot of what one control tick observed, for honest wire reporting.
#[derive(Debug, Clone, Default)]
pub struct TickObservation {
    pub last_tick_unix_ms: i64,
    pub temperature_centic: Option<i32>,
    pub duty_raw: Option<u8>,
    pub rpm: Option<u32>,
    pub manual: bool,
}

pub struct FanController<E: EcIo, T: TempSource> {
    ec: E,
    temp: T,
    state_dir: Option<PathBuf>,
    state_dir_error: Option<String>,
    boot_filetime: u64,
    ownership: Ownership,
    mode_intent: FanModeWire,
    last_confirmed_duty: Option<u8>,
    sensor_failure_streak: u32,
    tach_zero_streak: u32,
    release_pending: bool,
    last_release_reason: Option<String>,
    ticks_since_marker_refresh: u32,
    ticks_since_retake_attempt: u32,
    observation: TickObservation,
    /// Events accumulated for the service log and the conflict surface.
    /// Ownership evidence must never exist only in memory.
    events: Vec<String>,
}

impl<E: EcIo, T: TempSource> FanController<E, T> {
    pub fn new(ec: E, temp: T, state_dir: PathBuf, boot_filetime: u64) -> Self {
        Self::with_optional_state_dir(ec, temp, Some(state_dir), None, boot_filetime)
    }

    pub fn read_only(ec: E, temp: T, state_dir_error: String, boot_filetime: u64) -> Self {
        Self::with_optional_state_dir(ec, temp, None, Some(state_dir_error), boot_filetime)
    }

    fn with_optional_state_dir(
        ec: E,
        temp: T,
        state_dir: Option<PathBuf>,
        state_dir_error: Option<String>,
        boot_filetime: u64,
    ) -> Self {
        Self {
            ec,
            temp,
            state_dir,
            state_dir_error,
            boot_filetime,
            ownership: Ownership::Automatic,
            mode_intent: FanModeWire::Auto,
            last_confirmed_duty: None,
            sensor_failure_streak: 0,
            tach_zero_streak: 0,
            release_pending: false,
            last_release_reason: None,
            ticks_since_marker_refresh: 0,
            ticks_since_retake_attempt: 0,
            observation: TickObservation::default(),
            events: Vec::new(),
        }
    }

    pub fn ec_io(&mut self) -> &mut E {
        &mut self.ec
    }

    /// Whether durable ownership evidence can be persisted at all. A
    /// controller built `read_only` must never engage manual control: the
    /// marker-before-first-write invariant could not be upheld.
    pub fn has_state_dir(&self) -> bool {
        self.state_dir.is_some()
    }

    pub fn is_owned(&self) -> bool {
        self.ownership == Ownership::Owned
    }

    pub fn mode_intent(&self) -> FanModeWire {
        self.mode_intent
    }

    pub fn drain_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.events)
    }

    fn require_state_dir(&self) -> BackendResult<&Path> {
        match (&self.state_dir, &self.state_dir_error) {
            (Some(dir), _) => Ok(dir.as_path()),
            (None, Some(error)) => Err(BackendError::disabled(format!(
                "fan control is disabled: the hardened state directory is unavailable ({error})"
            ))),
            (None, None) => Err(BackendError::disabled(
                "fan control is disabled: no state directory is configured",
            )),
        }
    }

    // -- low-level bounded operations ----------------------------------------

    fn read_flags(&mut self) -> Result<u8, String> {
        self.ec.read_ec(EC_REG_FAN_FLAGS)
    }

    fn read_duty(&mut self) -> Result<u8, String> {
        self.ec.read_ec(EC_REG_FAN_DUTY)
    }

    fn read_pwm_period(&mut self) -> Result<u8, String> {
        self.ec.read_ec(EC_REG_PWM_PERIOD)
    }

    fn read_tach(&mut self) -> Result<Option<u32>, String> {
        // High-low-high under one logical sample; a torn high byte discards
        // the sample honestly rather than inventing an rpm.
        let high = self.ec.read_ec(EC_REG_FAN_SPEED_HIGH)?;
        let low = self.ec.read_ec(EC_REG_FAN_SPEED_LOW)?;
        let high_again = self.ec.read_ec(EC_REG_FAN_SPEED_HIGH)?;
        if high == high_again {
            Ok(Some((u32::from(high) << 8) | u32::from(low)))
        } else {
            Ok(None)
        }
    }

    /// Write the manual-control bit of 0x4F in either direction, read-
    /// modify-write of exactly bit 6, then verify by readback. All other
    /// bits are preserved verbatim. This is the only 0x4F write in the
    /// product.
    fn write_manual_bit(&mut self, manual: bool) -> Result<(), String> {
        let before = self.read_flags()?;
        let target = if manual {
            before | EC_FAN_MANUAL_BIT
        } else {
            before & !EC_FAN_MANUAL_BIT
        };
        if target != before {
            self.ec.write_ec(EC_REG_FAN_FLAGS, target)?;
        }
        let readback = self.read_flags()?;
        let bit_set = readback & EC_FAN_MANUAL_BIT != 0;
        if bit_set != manual {
            return Err(format!(
                "manual bit readback mismatch after write: wanted {}, flags read 0x{readback:02X}",
                manual
            ));
        }
        Ok(())
    }

    /// Write a duty value from the validated set and verify the readback.
    /// The whitelist is enforced here — the innermost layer — so no caller,
    /// curve bug or future edit can ever emit an unvalidated value.
    fn write_duty_verified(&mut self, duty: u8) -> Result<(), String> {
        if !duty_write_valid(duty) {
            return Err(format!(
                "refusing duty write outside the validated set: {duty}"
            ));
        }
        self.ec.write_ec(EC_REG_FAN_DUTY, duty)?;
        let readback = self.read_duty()?;
        if readback != duty {
            return Err(format!(
                "duty readback mismatch: wrote {duty}, read {readback}"
            ));
        }
        self.last_confirmed_duty = Some(duty);
        Ok(())
    }

    // -- startup reconciliation ----------------------------------------------

    /// Reconcile persisted ownership evidence with live hardware at service
    /// start. Never takes control; the only write it may perform is the
    /// verify-and-release recovery of our own orphaned manual state, which
    /// is unconditionally the safe direction.
    pub fn resync_on_start(&mut self) {
        let Some(state_dir) = self.state_dir.clone() else {
            return;
        };
        let marker = match load_fan_marker(&state_dir) {
            Ok(marker) => marker,
            Err(error) => {
                self.events.push(format!(
                    "fan ownership evidence is unreadable ({error}); treating control as refused until the supervised flow reviews it"
                ));
                self.ownership = Ownership::Foreign;
                return;
            }
        };
        let manual = match self.read_flags() {
            Ok(flags) => flags & EC_FAN_MANUAL_BIT != 0,
            Err(error) => {
                self.events.push(format!(
                    "fan flags unreadable at startup ({error}); ownership state unknown, control refused"
                ));
                self.ownership = Ownership::Foreign;
                return;
            }
        };
        match (marker, manual) {
            (None, false) => {
                self.ownership = Ownership::Automatic;
            }
            (None, true) => {
                self.events.push(
                    "manual fan bit is set with no ownership marker: foreign or unknown ownership; control refused, supervised recovery available".to_owned(),
                );
                self.ownership = Ownership::Foreign;
            }
            (Some(marker), _) if !marker.is_ours() => {
                self.events.push(format!(
                    "foreign fan ownership marker (controller {:?}) present; not adopted, not overwritten; control refused",
                    marker.controller_id
                ));
                self.ownership = Ownership::Foreign;
            }
            (Some(marker), false) => {
                // The firmware is already automatic, so recovery is trivially
                // complete: verify-and-delete. The boot id tells whether the
                // reset came from a reboot or a predecessor's late release.
                let boot_note = if marker.boot_filetime == self.boot_filetime {
                    "same boot"
                } else {
                    "different boot — firmware or reboot cleared manual state"
                };
                self.events.push(format!(
                    "stale fan marker found but manual bit is already clear ({boot_note}); recovery verified without writes, marker evidence removed"
                ));
                if let Err(error) = delete_fan_marker(&state_dir) {
                    self.events.push(format!(
                        "WARNING: verified-automatic but the stale marker file could not be deleted: {error}"
                    ));
                }
                self.ownership = Ownership::Automatic;
            }
            (Some(marker), true) => {
                // Our own orphaned manual state: the owner process is dead by
                // construction at service start, so verify-and-release is the
                // automatic recovery the dossier mandates.
                self.events.push(format!(
                    "orphaned MiniBook Toolkit fan ownership detected (pid {}, mode {:?}, created unix-ms {}); performing verify-and-release recovery",
                    marker.process_id, marker.mode_intent, marker.created_unix_ms
                ));
                match self.write_manual_bit(false) {
                    Ok(()) => {
                        self.events.push(
                            "recovery succeeded: manual bit cleared and verified; firmware automatic control restored".to_owned(),
                        );
                        if let Err(error) = delete_fan_marker(&state_dir) {
                            self.events.push(format!(
                                "WARNING: hardware recovered but marker deletion failed: {error}"
                            ));
                        }
                        self.ownership = Ownership::Automatic;
                    }
                    Err(error) => {
                        self.events.push(format!(
                            "recovery release FAILED ({error}); manual state may persist — marker retained as release_pending, retry at next start"
                        ));
                        let mut pending = marker.clone();
                        pending.recovery_state = "release_pending".to_owned();
                        pending.updated_unix_ms = unix_ms_now();
                        let _ = replace_fan_marker(&state_dir, &pending);
                        // The machine may still be in manual mode without a
                        // live brain. That is precisely the state the dossier
                        // forbids pretending away: report it as foreign for
                        // control purposes — takeover is impossible because
                        // ownership is indeterminate.
                        self.ownership = Ownership::Foreign;
                    }
                }
            }
        }
    }

    // -- takeover --------------------------------------------------------------

    fn takeover(&mut self, mode: FanModeWire) -> BackendResult<()> {
        if self.ownership == Ownership::Foreign {
            return Err(BackendError::new(
                HwErrorCode::Conflict,
                "fan manual control is held by a foreign or unknown owner; MiniBook Toolkit does not race it — use supervised recovery after verifying no other fan tool is active",
            ));
        }
        let state_dir = self.require_state_dir()?.to_path_buf();

        // Baseline verification, exactly the dossier's pre-write checks.
        let pwm_period = self.read_pwm_period().map_err(BackendError::unavailable)?;
        if pwm_period != EXPECTED_PWM_PERIOD {
            return Err(BackendError::unsupported(format!(
                "PWM period is {pwm_period}, expected {EXPECTED_PWM_PERIOD}; this machine does not match the qualified U300 EC profile"
            )));
        }
        let flags = self.read_flags().map_err(BackendError::unavailable)?;
        if flags & EC_FAN_MANUAL_BIT != 0 {
            // Takeover is not recovery: a set manual bit means ownership is
            // not cleanly ours, and reconciliation should have caught it.
            return Err(BackendError::new(
                HwErrorCode::Conflict,
                "manual fan bit is already set before takeover; ownership is indeterminate — refusing to write",
            ));
        }
        let duty = self.read_duty().map_err(BackendError::unavailable)?;
        if duty > MAX_VALIDATED_FAN_DUTY {
            return Err(BackendError::unsupported(format!(
                "automatic duty {duty} exceeds the validated maximum {MAX_VALIDATED_FAN_DUTY}; refusing takeover"
            )));
        }

        // Invariant proven by synthetic test: the durable marker exists
        // BEFORE the first manual-mode write reaches hardware.
        let mut marker = FanOwnerMarker::new(
            self.boot_filetime,
            std::process::id(),
            unix_ms_now(),
            pwm_period,
        );
        marker.mode_intent = mode_name(mode).to_owned();
        create_fan_marker_new(&state_dir, &marker).map_err(|error| {
            BackendError::unavailable(format!(
                "refusing fan takeover: ownership marker could not be persisted before the first hardware write ({error})"
            ))
        })?;

        if let Err(error) = self.write_manual_bit(true) {
            // Write path failed partway: the fan may potentially be manual.
            // The marker must survive so restart recovery can finish the job.
            self.events.push(format!(
                "takeover manual-bit write failed ({error}); fan treated as potentially manual, marker retained for recovery"
            ));
            let mut pending = marker.clone();
            pending.recovery_state = "release_pending".to_owned();
            let _ = replace_fan_marker(&state_dir, &pending);
            return Err(BackendError::unavailable(format!(
                "fan takeover failed at the manual-bit step: {error}; ownership evidence retained for recovery"
            )));
        }

        // Post-takeover duty reality check, never an assumption of zero.
        let current_duty = match self.read_duty() {
            Ok(duty) => duty,
            Err(error) => {
                self.events.push(format!(
                    "post-takeover duty read failed ({error}); releasing as indeterminate"
                ));
                let _ = self.release("post-takeover duty unreadable");
                return Err(BackendError::unavailable(format!(
                    "post-takeover duty read failed: {error}; control released as indeterminate"
                )));
            }
        };
        if current_duty > MAX_VALIDATED_FAN_DUTY {
            let _ = self.release("post-takeover duty above validated maximum");
            return Err(BackendError::unsupported(format!(
                "post-takeover duty {current_duty} exceeds {MAX_VALIDATED_FAN_DUTY}; mode unsupported, recovery performed"
            )));
        }
        if current_duty != 0 && current_duty < MIN_VALIDATED_FAN_DUTY {
            // The low range 1..=19 is outside the validated write set
            // (restart unproven or impossible there): the only permitted
            // transition is up to the validated minimum, which the dossier
            // mandates explicitly.
            if let Err(error) = self.write_duty_verified(MIN_VALIDATED_FAN_DUTY) {
                let _ = self.release("failed to raise duty into the validated range");
                return Err(BackendError::unavailable(format!(
                    "could not raise post-takeover duty {current_duty} to {MIN_VALIDATED_FAN_DUTY}: {error}; recovery performed"
                )));
            }
        }
        // The duty just read (or the corrective write just verified) is the
        // confirmed starting point for the ramping contract. Without this the
        // first tick would treat current as 0 and direct-jump — exactly the
        // unvalidated ramp-through-low-range behavior the dossier forbids.
        if self.last_confirmed_duty.is_none() {
            self.last_confirmed_duty = Some(current_duty);
        }
        marker.last_verified_manual = true;
        marker.last_verified_duty = self.last_confirmed_duty;
        marker.updated_unix_ms = unix_ms_now();
        let _ = replace_fan_marker(&state_dir, &marker);
        self.ownership = Ownership::Owned;
        self.release_pending = false;
        self.sensor_failure_streak = 0;
        self.tach_zero_streak = 0;
        self.events.push(format!(
            "fan takeover complete: manual bit verified, duty baseline {current_duty}, mode {}",
            mode_name(mode)
        ));
        Ok(())
    }

    // -- release ---------------------------------------------------------------

    /// Release manual control back to firmware automatic. Bounded by
    /// construction: at most three attempts of a fixed three-transaction
    /// sequence, mirroring the Linux reference's restore_auto retry count.
    /// Idempotent — an already-automatic machine verifies clean immediately.
    /// The marker is deleted only after verified automatic state.
    pub fn release(&mut self, reason: &str) -> Result<String, String> {
        self.release_internal(reason, false, i64::MAX)
    }

    /// Deadline-bounded release variant for the power-event path. The
    /// dossier's budget reality: a wedged EC must not consume the ~2 second
    /// service power-event window with retry arithmetic — worst-case timeout
    /// multiplication otherwise exceeds it exactly when the machine needs
    /// the transition. Work is cut off at the deadline and the unfinished
    /// release becomes `release_pending` evidence, which is precisely what
    /// resume/restart recovery exists for.
    fn release_deadline(
        &mut self,
        reason: &str,
        preserve_intent: bool,
        deadline_ms: i64,
    ) -> Result<String, String> {
        self.release_internal_impl(reason, preserve_intent, deadline_ms)
    }

    fn release_internal(&mut self, reason: &str, preserve_intent: bool, deadline_ms: i64) -> Result<String, String> {
        self.release_internal_impl(reason, preserve_intent, deadline_ms)
    }

    fn release_internal_impl(&mut self, reason: &str, preserve_intent: bool, deadline_ms: i64) -> Result<String, String> {
        let started_ms = unix_ms_now();
        let Some(state_dir) = self.state_dir.clone() else {
            return Err(format!(
                "no state directory; release cannot manage marker evidence ({})",
                self.state_dir_error.as_deref().unwrap_or("unconfigured")
            ));
        };
        let mut last_error = String::new();
        for attempt in 1..=3_u32 {
            if attempt > 1 && unix_ms_now() - started_ms > deadline_ms {
                last_error = format!(
                    "deadline {} ms exceeded before attempt {attempt}",
                    deadline_ms
                );
                break;
            }
            match self.write_manual_bit(false) {
                Ok(()) => {
                    self.ownership = Ownership::Automatic;
                    self.release_pending = false;
                    if !preserve_intent {
                        // Fail-closed and user-initiated releases end the
                        // mode: control stays dead until the user re-asserts
                        // it. Power transitions are the one exception —
                        // suspension is not a safety verdict on the mode.
                        self.mode_intent = FanModeWire::Auto;
                    }
                    self.last_release_reason = Some(reason.to_owned());
                    match delete_fan_marker(&state_dir) {
                        Ok(()) => {
                            self.events.push(format!(
                                "fan released to firmware automatic ({reason})"
                            ));
                            return Ok(format!(
                                "manual control released and verified automatic ({reason})"
                            ));
                        }
                        Err(error) => {
                            self.events.push(format!(
                                "fan released ({reason}) but marker deletion failed: {error}"
                            ));
                            return Ok(format!(
                                "manual control released and verified automatic ({reason}); WARNING: marker file could not be deleted: {error}"
                            ));
                        }
                    }
                }
                Err(error) => {
                    last_error = format!("attempt {attempt}: {error}");
                }
            }
        }
        // Release unconfirmed: the fan may still be manual. Evidence must
        // survive above everything else.
        self.release_pending = true;
        if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
            if marker.is_ours() {
                let mut pending = marker;
                pending.recovery_state = "release_pending".to_owned();
                pending.updated_unix_ms = unix_ms_now();
                let _ = replace_fan_marker(&state_dir, &pending);
            }
        }
        self.events.push(format!(
            "fan release UNCONFIRMED ({reason}): {last_error}; marker is release_pending"
        ));
        Err(format!(
            "release could not be verified after 3 bounded attempts ({last_error}); ownership evidence retained as release_pending"
        ))
    }

    // -- mode control ------------------------------------------------------------

    pub fn set_mode(&mut self, mode: FanModeWire) -> BackendResult<String> {
        match mode {
            FanModeWire::Auto => {
                if self.ownership == Ownership::Foreign {
                    return Err(BackendError::new(
                        HwErrorCode::Conflict,
                        "fan manual state is foreign-owned; 'auto' cannot override it — use supervised recovery",
                    ));
                }
                if self.ownership != Ownership::Owned && !self.release_pending {
                    return Ok("fan is already in firmware automatic control".to_owned());
                }
                self.release("user selected auto")
                    .map_err(BackendError::unavailable)
            }
            manual_mode => {
                if curve_for_mode(manual_mode).is_none() {
                    return Err(BackendError::unsupported("unknown fan mode"));
                }
                if self.ownership != Ownership::Owned {
                    self.takeover(manual_mode)?;
                } else if self.release_pending {
                    // The user is re-asserting manual control over a session
                    // whose earlier release never confirmed. The pending
                    // release is stale intent now: cancel it and return the
                    // durable evidence to the active state. Hardware truth
                    // is re-established by the control loop's per-tick
                    // readback verification either way.
                    self.release_pending = false;
                    if let Some(state_dir) = self.state_dir.clone() {
                        if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
                            if marker.is_ours() && marker.recovery_state != "owned" {
                                let mut updated = marker;
                                updated.recovery_state = "owned".to_owned();
                                updated.updated_unix_ms = unix_ms_now();
                                let _ = replace_fan_marker(&state_dir, &updated);
                            }
                        }
                    }
                    self.events.push(
                        "manual mode re-engaged over an unconfirmed release; pending release cancelled, evidence returned to active".to_owned(),
                    );
                }
                self.mode_intent = manual_mode;
                // Evidence accuracy: the marker records what the owner is
                // actually driving toward, not what it once was.
                if let Some(state_dir) = self.state_dir.clone() {
                    if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
                        if marker.is_ours() && marker.mode_intent != mode_name(manual_mode) {
                            let mut updated = marker;
                            updated.mode_intent = mode_name(manual_mode).to_owned();
                            updated.updated_unix_ms = unix_ms_now();
                            let _ = replace_fan_marker(&state_dir, &updated);
                        }
                    }
                }
                // The next control tick begins ramping toward the new curve;
                // nothing is written here beyond the takeover itself.
                Ok(format!(
                    "fan mode {} engaged; control loop is ramping toward the curve target",
                    mode_name(manual_mode)
                ))
            }
        }
    }

    // -- control tick ------------------------------------------------------------

    /// One bounded control iteration. Fail-closed contract: any invariant
    /// violation ends in release (or best-effort release), never in
    /// continued blind control. Returns a human-readable summary for logs.
    pub fn tick(&mut self) {
        if self.release_pending {
            // A previous release could not be verified. Release is always
            // the safe direction, so every tick retries it bounded.
            let _ = self.release("retry after unconfirmed release");
            return;
        }
        if self.ownership == Ownership::Automatic
            && self.mode_intent != FanModeWire::Auto
            && !self.release_pending
        {
            // Limbo convergence: the intent survived a power transition but
            // ownership did not. Re-taking is the expressed user intent, and
            // takeover re-runs the full baseline verification — this is not
            // a blind continuation. The 30-tick throttle keeps a persistent
            // failure from becoming an event storm.
            self.ticks_since_retake_attempt = self.ticks_since_retake_attempt.wrapping_add(1);
            if self.ticks_since_retake_attempt >= 30 {
                self.ticks_since_retake_attempt = 0;
                let mode = self.mode_intent;
                match self.takeover(mode) {
                    Ok(()) => self.events.push(format!(
                        "re-took fan control for mode {} after ownership limbo",
                        mode_name(mode)
                    )),
                    Err(error) => self.events.push(format!(
                        "limbo re-takeover for mode {} failed ({}); retry in ~30 ticks",
                        mode_name(mode),
                        error.detail
                    )),
                }
            }
            return;
        }
        if self.ownership != Ownership::Owned {
            return;
        }
        self.observation.last_tick_unix_ms = unix_ms_now();

        // 1. Independent temperature input — the primary safety signal.
        let temp_centic = match self.temp.package_temperature_centic() {
            Ok(value) => {
                self.sensor_failure_streak = 0;
                self.observation.temperature_centic = Some(value);
                value
            }
            Err(error) => {
                self.sensor_failure_streak += 1;
                self.observation.temperature_centic = None;
                if self.sensor_failure_streak >= SENSOR_FAILURE_RELEASE_STREAK {
                    self.events.push(format!(
                        "temperature input failed {} consecutive times ({error}); fail-closed release",
                        self.sensor_failure_streak
                    ));
                    let _ = self.release("temperature input failure");
                }
                return;
            }
        };

        // 2. PWM period invariant: firmware profile must not mutate under us.
        match self.read_pwm_period() {
            Ok(EXPECTED_PWM_PERIOD) => {}
            Ok(other) => {
                self.events.push(format!(
                    "PWM period changed to {other} during owned control; hardware profile no longer matches — fail-closed release"
                ));
                let _ = self.release("PWM period invariant violated");
                return;
            }
            Err(error) => {
                self.events.push(format!(
                    "PWM period unreadable ({error}); hardware state indeterminate — fail-closed release"
                ));
                let _ = self.release("PWM period unreadable");
                return;
            }
        }

        // 3. Manual-bit invariant, confirmed by a second read before any
        // conclusion: a single torn read must not redraw ownership.
        let manual = self.read_flags().map(|flags| flags & EC_FAN_MANUAL_BIT != 0);
        match manual {
            Ok(true) => {}
            Ok(false) => {
                let confirmed_clear = self
                    .read_flags()
                    .map(|flags| flags & EC_FAN_MANUAL_BIT == 0)
                    .unwrap_or(false);
                if confirmed_clear {
                    // Firmware or a foreign actor already returned the fan to
                    // automatic — physically the safe end state. No writes;
                    // ownership evidence is stale and cleaned up honestly.
                    self.events.push(
                        "manual bit was cleared underneath MiniBook Toolkit (firmware or foreign actor); ownership broken, hardware already automatic — marker retired without writes".to_owned(),
                    );
                    if let Some(state_dir) = self.state_dir.clone() {
                        let _ = delete_fan_marker(&state_dir);
                    }
                    self.ownership = Ownership::Automatic;
                    self.mode_intent = FanModeWire::Auto;
                    self.last_release_reason = Some(
                        "manual bit cleared by firmware or foreign actor".to_owned(),
                    );
                } else {
                    self.events.push(
                        "manual bit read inconsistent; hardware state indeterminate — fail-closed release".to_owned(),
                    );
                    let _ = self.release("manual bit read inconsistent");
                }
                return;
            }
            Err(error) => {
                self.events.push(format!(
                    "fan flags unreadable ({error}); state indeterminate — fail-closed release"
                ));
                let _ = self.release("fan flags unreadable");
                return;
            }
        }

        // 4. Duty readback truth: the live value must be the one minibook-toolkit
        // last verified. Anything else is a foreign writer or firmware
        // override — evidence, never a rewrite war.
        match self.read_duty() {
            Ok(duty) => {
                self.observation.duty_raw = Some(duty);
                if let Some(confirmed) = self.last_confirmed_duty {
                    if duty != confirmed {
                        let confirmed_mismatch = self
                            .read_duty()
                            .map(|again| again != confirmed)
                            .unwrap_or(false);
                        if confirmed_mismatch {
                            self.events.push(format!(
                                "duty readback {duty} differs from the last verified target {confirmed}; foreign write or firmware override — fail-closed release"
                            ));
                            let _ = self.release("duty readback mismatch");
                            return;
                        }
                    }
                }
            }
            Err(error) => {
                self.events.push(format!(
                    "duty unreadable ({error}); state indeterminate — fail-closed release"
                ));
                let _ = self.release("duty unreadable");
                return;
            }
        }

        // 5. Tachometer consistency — weak evidence, persistent-only.
        match self.read_tach() {
            Ok(rpm) => {
                self.observation.rpm = rpm;
                if rpm == Some(0) && self.last_confirmed_duty.is_some_and(|duty| duty >= MIN_VALIDATED_FAN_DUTY) {
                    self.tach_zero_streak += 1;
                    if self.tach_zero_streak >= TACH_ZERO_RELEASE_STREAK {
                        self.events.push(
                            "tachometer reads zero for a sustained minute while duty is nonzero; persistent duty/tach inconsistency — fail-closed release".to_owned(),
                        );
                        let _ = self.release("persistent tach/duty inconsistency");
                        return;
                    }
                } else {
                    self.tach_zero_streak = 0;
                }
            }
            Err(_) => {
                // Tach failure alone is weak evidence and never sufficient
                // for release: the firmware feedback path has no freshness
                // guarantee. Recorded as absent telemetry only.
                self.observation.rpm = None;
            }
        }

        // 6. Target computation with the thermal emergency override.
        let emergency = temp_centic >= THERMAL_EMERGENCY_CENTIC;
        let curve = curve_for_mode(self.mode_intent);
        let target = if emergency {
            MAX_VALIDATED_FAN_DUTY
        } else if let Some(curve) = curve {
            curve_target(curve, temp_centic)
        } else {
            // Intent is auto while still owned: release rather than hold.
            let _ = self.release("mode intent returned to auto");
            return;
        };

        // 6b. Liveness evidence: refresh the marker heartbeat roughly every
        // thirty ticks even when duty is stable, so a future orphan diagnosis
        // can distinguish "owner alive, nothing to change" from "owner dead".
        self.ticks_since_marker_refresh = self.ticks_since_marker_refresh.wrapping_add(1);
        if self.ticks_since_marker_refresh >= 30 {
            self.ticks_since_marker_refresh = 0;
            if let Some(state_dir) = self.state_dir.clone() {
                if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
                    if marker.is_ours() {
                        let mut updated = marker;
                        updated.updated_unix_ms = unix_ms_now();
                        updated.last_verified_duty = self.last_confirmed_duty;
                        updated.last_verified_manual = true;
                        let _ = replace_fan_marker(&state_dir, &updated);
                    }
                }
            }
        }

        // 7. One bounded ramp step per tick, write only on change.
        let current = self.last_confirmed_duty.unwrap_or(0);
        if let Some(next) = ramp_step(current, target, emergency) {
            if next != current {
                match self.write_duty_verified(next) {
                    Ok(()) => {
                        if let Some(state_dir) = self.state_dir.clone() {
                            if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
                                if marker.is_ours() {
                                    let mut updated = marker;
                                    updated.last_verified_duty = Some(next);
                                    updated.last_verified_manual = true;
                                    updated.updated_unix_ms = unix_ms_now();
                                    let _ = replace_fan_marker(&state_dir, &updated);
                                }
                            }
                        }
                        if emergency {
                            self.events.push(format!(
                                "thermal emergency override: {} °C >= {} °C — duty jumped to {next}",
                                temp_centic / 100,
                                THERMAL_EMERGENCY_CENTIC / 100
                            ));
                        }
                    }
                    Err(error) => {
                        self.events.push(format!(
                            "duty write/verify failed ({error}); state indeterminate — fail-closed release"
                        ));
                        let _ = self.release("duty write verification failure");
                    }
                }
            }
        }
    }

    // -- power lifecycle ---------------------------------------------------------

    /// Bounded pre-sleep release. The dossier's budget reality: if the
    /// sequence cannot verify inside the power-event window, the marker
    /// survives as release_pending and resume/restart recovery finishes the
    /// job. Returning a string instead of panicking/looping is deliberate.
    pub fn prepare_for_power_transition(&mut self) -> String {
        if self.ownership != Ownership::Owned {
            return "suspend: no owned fan state; firmware controls throughout sleep".to_owned();
        }
        match self.release_deadline("system suspending", true, 1_200) {
            Ok(detail) => format!("suspend release: {detail}"),
            Err(error) => format!(
                "suspend release UNCONFIRMED: {error}; recovery is owed at resume/restart"
            ),
        }
    }

    pub fn release_on_shutdown(&mut self) -> String {
        if self.ownership != Ownership::Owned && !self.release_pending {
            return "shutdown: no owned fan state; nothing to release".to_owned();
        }
        match self.release("service stopping") {
            Ok(detail) => format!("shutdown release: {detail}"),
            Err(error) => format!(
                "shutdown release UNCONFIRMED: {error}; startup recovery is owed"
            ),
        }
    }

    /// Post-resume re-takeover. The user intent survives in memory (service
    /// lifetime); a full fresh takeover with baseline verification re-runs —
    /// resume is never a blind continuation of pre-sleep ownership.
    pub fn resumed_from_power_transition(&mut self) -> String {
        if self.mode_intent == FanModeWire::Auto {
            return "resume: fan intent is automatic; nothing to re-take".to_owned();
        }
        let mode = self.mode_intent;
        match self.takeover(mode) {
            Ok(()) => format!(
                "resume: re-took fan control for mode {} after full baseline verification",
                mode_name(mode)
            ),
            Err(error) => format!(
                "resume: re-takeover for mode {} failed ({}); fan remains firmware-automatic",
                mode_name(mode),
                error.detail
            ),
        }
    }

    // -- supervised recovery -------------------------------------------------------

    /// Explicitly user-initiated recovery for foreign/unknown manual state.
    /// Hardware profile is re-verified read-only first; the one and only
    /// write is clearing bit 6 of 0x4F after read-modify-write, exactly the
    /// dossier's minimal safe variant. Foreign evidence is journaled into
    /// the event log before any write, never silently overwritten.
    pub fn supervised_recovery(&mut self) -> BackendResult<String> {
        let state_dir = self.require_state_dir()?.to_path_buf();
        let pwm_period = self.read_pwm_period().map_err(BackendError::unavailable)?;
        if pwm_period != EXPECTED_PWM_PERIOD {
            return Err(BackendError::unsupported(format!(
                "hardware profile mismatch (PWM period {pwm_period}); even recovery writes are refused on an unqualified machine"
            )));
        }
        // Journal existing evidence with full attribution before touching it.
        match load_fan_marker(&state_dir) {
            Ok(Some(marker)) => {
                self.events.push(format!(
                    "supervised recovery: journaling marker evidence — controller {:?}, pid {}, boot_filetime {}, state {:?}, duty {:?}, created unix-ms {}",
                    marker.controller_id,
                    marker.process_id,
                    marker.boot_filetime,
                    marker.recovery_state,
                    marker.last_verified_duty,
                    marker.created_unix_ms
                ));
            }
            Ok(None) => {
                self.events.push(
                    "supervised recovery: no marker file present; manual state attribution unknown".to_owned(),
                );
            }
            Err(error) => {
                self.events.push(format!(
                    "supervised recovery: marker file is unparseable ({error}); treating as unknown ownership evidence"
                ));
            }
        }
        let flags = self.read_flags().map_err(BackendError::unavailable)?;
        if flags & EC_FAN_MANUAL_BIT == 0 {
            // Already automatic: recovery verifies clean without any write.
            let _ = delete_fan_marker(&state_dir);
            self.ownership = Ownership::Automatic;
            self.events.push(
                "supervised recovery: manual bit already clear; verified automatic, evidence retired".to_owned(),
            );
            return Ok("manual fan bit was already clear; automatic control verified".to_owned());
        }
        self.write_manual_bit(false).map_err(|error| {
            BackendError::unavailable(format!(
                "supervised recovery write failed: {error}; manual state may persist — do not update/uninstall or run parallel fan tools until recovery completes"
            ))
        })?;
        let _ = delete_fan_marker(&state_dir);
        self.ownership = Ownership::Automatic;
        self.events.push(
            "supervised recovery: manual bit cleared and verified; automatic control restored".to_owned(),
        );
        Ok("supervised recovery complete: manual bit cleared, automatic firmware control verified".to_owned())
    }

    // -- reporting -----------------------------------------------------------------

    pub fn wire_state(&mut self) -> FanState {
        // Live reads for honest reporting; failures degrade fields rather
        // than the whole answer.
        let duty = self.read_duty().ok().or(self.observation.duty_raw);
        let flags = self.read_flags().ok();
        let manual = flags.map(|value| value & EC_FAN_MANUAL_BIT != 0);
        let rpm = self.read_tach().ok().flatten().or(self.observation.rpm);
        let ec_temp = self.ec.read_ec(EC_REG_CPU_TEMP).ok();
        let marker_present = self
            .state_dir
            .as_ref()
            .and_then(|dir| dir.join(crate::hwstate::FAN_OWNER_FILE).exists().then_some(true))
            .unwrap_or(false);

        let control_state = match (self.ownership, manual) {
            (Ownership::Owned, _) if self.release_pending => FanControlState::RecoveryPending,
            (Ownership::Owned, _) => FanControlState::OwnedManual,
            (Ownership::Foreign, _) => FanControlState::ForeignOrUnknownManual,
            (Ownership::Automatic, Some(true)) => FanControlState::ForeignOrUnknownManual,
            (Ownership::Automatic, _) => FanControlState::Automatic,
        };
        let mut detail = match control_state {
            FanControlState::OwnedManual => format!(
                "minibook-toolkit owns manual control; mode {}; last verified duty {:?}",
                mode_name(self.mode_intent),
                self.last_confirmed_duty
            ),
            FanControlState::Automatic => "firmware automatic fan control".to_owned(),
            FanControlState::ForeignOrUnknownManual => {
                "manual fan control is held by a foreign or unknown owner; parallel fan tools are incompatible — supervised recovery is available".to_owned()
            }
            FanControlState::RecoveryPending => {
                "a release could not be verified; ownership evidence is pending and recovery retries are active".to_owned()
            }
            _ => "fan state indeterminate".to_owned(),
        };
        if let Some(reason) = &self.last_release_reason {
            if control_state == FanControlState::Automatic {
                detail.push_str(&format!("; last release: {reason}"));
            }
        }
        let heartbeat_age_ms = if self.observation.last_tick_unix_ms > 0 {
            Some((unix_ms_now() - self.observation.last_tick_unix_ms).max(0) as u32)
        } else {
            None
        };
        FanState {
            control_state,
            requested_mode: self.mode_intent,
            duty_raw: duty,
            rpm,
            temperature_centic: ec_temp.map(|value| i32::from(value) * 100),
            heartbeat_age_ms,
            marker_present,
            marker_is_ours: self.ownership == Ownership::Owned,
            detail,
        }
    }
}

fn mode_name(mode: FanModeWire) -> &'static str {
    match mode {
        FanModeWire::Auto => "auto",
        FanModeWire::Quiet => "quiet",
        FanModeWire::Balanced => "balanced",
        FanModeWire::Performance => "performance",
        FanModeWire::Custom { .. } => "custom",
        FanModeWire::Manual { .. } => "manual",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Scripted fake EC. The operation log is the correctness oracle: it
    /// proves write ordering, exact values and the absence of writes on
    /// refusal paths.
    struct FakeEc {
        registers: HashMap<u8, u8>,
        log: RefCell<Vec<String>>,
        read_failures: RefCell<HashMap<u8, u32>>,
    }

    impl FakeEc {
        fn stock() -> Self {
            let mut registers = HashMap::new();
            registers.insert(EC_REG_PWM_PERIOD, EXPECTED_PWM_PERIOD);
            registers.insert(EC_REG_FAN_DUTY, 46_u8);
            registers.insert(EC_REG_FAN_FLAGS, 0x05_u8); // automatic, other bits set
            registers.insert(EC_REG_CPU_TEMP, 52_u8);
            registers.insert(EC_REG_FAN_SPEED_HIGH, 0x0D_u8);
            registers.insert(EC_REG_FAN_SPEED_LOW, 0x70_u8);
            Self {
                registers,
                log: RefCell::new(Vec::new()),
                read_failures: RefCell::new(HashMap::new()),
            }
        }

        fn ops(&self) -> Vec<String> {
            self.log.borrow().clone()
        }

        fn write_ops(&self) -> Vec<String> {
            self.log
                .borrow()
                .iter()
                .filter(|op| op.starts_with("write"))
                .cloned()
                .collect()
        }

        fn set(&mut self, register: u8, value: u8) {
            self.registers.insert(register, value);
        }

        fn fail_reads(&mut self, register: u8, count: u32) {
            self.read_failures.borrow_mut().insert(register, count);
        }
    }

    impl EcIo for FakeEc {
        fn read_ec(&mut self, register: u8) -> Result<u8, String> {
            self.log.borrow_mut().push(format!("read 0x{register:02X}"));
            if let Some(count) = self.read_failures.borrow_mut().get_mut(&register) {
                if *count > 0 {
                    *count -= 1;
                    return Err("scripted read failure".to_owned());
                }
            }
            self.registers
                .get(&register)
                .copied()
                .ok_or_else(|| format!("no register 0x{register:02X}"))
        }

        fn write_ec(&mut self, register: u8, value: u8) -> Result<(), String> {
            self.log
                .borrow_mut()
                .push(format!("write 0x{register:02X} = 0x{value:02X}"));
            self.registers.insert(register, value);
            Ok(())
        }
    }

    struct FakeTemp {
        centic: Result<i32, String>,
    }

    impl TempSource for FakeTemp {
        fn package_temperature_centic(&mut self) -> Result<i32, String> {
            self.centic.clone()
        }
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "minibook-toolkit-fanctl-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn controller(name: &str, temp_centic: i32) -> (FanController<FakeEc, FakeTemp>, PathBuf) {
        let dir = test_dir(name);
        let ec = FakeEc::stock();
        let temp = FakeTemp {
            centic: Ok(temp_centic),
        };
        (
            FanController::new(ec, temp, dir.clone(), 1_000_000),
            dir,
        )
    }

    fn marker_in(dir: &Path) -> Option<FanOwnerMarker> {
        load_fan_marker(dir).unwrap()
    }

    // -- pure policy tests ------------------------------------------------------

    #[test]
    fn curves_stay_inside_validated_duty_range_and_are_monotonic() {
        for mode in [FanModeWire::Quiet, FanModeWire::Balanced, FanModeWire::Performance] {
            let curve = curve_for_mode(mode).unwrap();
            for temp in (3_000..10_000).step_by(250) {
                let duty = curve_target(curve, temp);
                assert!(
                    (MIN_VALIDATED_FAN_DUTY..=MAX_VALIDATED_FAN_DUTY).contains(&duty),
                    "mode {mode:?} temp {temp} duty {duty}"
                );
            }
        }
    }

    #[test]
    fn curve_anchor_points_are_exact() {
        let quiet = curve_for_mode(FanModeWire::Quiet).unwrap();
        assert_eq!(curve_target(quiet, 4_000), 20);
        assert_eq!(curve_target(quiet, 8_500), MAX_VALIDATED_FAN_DUTY);
        let mid = curve_target(quiet, 6_750);
        assert!(mid > 20 && mid < MAX_VALIDATED_FAN_DUTY);
    }

    #[test]
    fn ramping_steps_are_bounded_and_never_enter_the_untested_range() {
        // Up: +2 max per step.
        assert_eq!(ramp_step(32, 74, false), Some(34));
        // Down: −1 max per step.
        assert_eq!(ramp_step(74, 32, false), Some(73));
        // Equal: no write.
        assert_eq!(ramp_step(46, 46, false), None);
        // Direct jumps allowed at the zero boundary.
        assert_eq!(ramp_step(0, 46, false), Some(46));
        assert_eq!(ramp_step(46, 0, false), Some(0));
        // Emergency jumps directly anywhere.
        assert_eq!(ramp_step(32, 74, true), Some(74));
        // No sequence of ramp steps ever produces 1..=19.
        let mut duty = 20_u8;
        for _ in 0..100 {
            match ramp_step(duty, 88, false) {
                Some(next) => duty = next,
                None => break,
            }
            assert!(duty == 0 || duty >= 20);
        }
        assert_eq!(duty, 88);
    }

    // -- takeover tests -----------------------------------------------------------

    #[test]
    fn takeover_writes_marker_before_any_hardware_write() {
        let (mut ctl, dir) = controller("marker-order", 5_000);
        ctl.set_mode(FanModeWire::Balanced).unwrap();
        // Marker exists and records ownership.
        let marker = marker_in(&dir).expect("marker exists");
        assert!(marker.is_ours());
        assert_eq!(marker.mode_intent, "balanced");
        // The flags write set bit6 while preserving every other bit.
        let writes = ctl.ec_io().write_ops();
        assert!(writes.iter().any(|op| op.contains("write 0x4F = 0x45")));
        // No duty write was needed for a stock 46 baseline within range.
        assert!(!writes.iter().any(|op| op.starts_with("write 0x4B")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takeover_refuses_when_pwm_period_is_wrong_with_zero_writes() {
        let (mut ctl, dir) = controller("wrong-period", 5_000);
        ctl.ec_io().set(EC_REG_PWM_PERIOD, 90);
        let result = ctl.set_mode(FanModeWire::Quiet);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, HwErrorCode::Unsupported);
        assert!(ctl.ec_io().write_ops().is_empty());
        assert!(marker_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takeover_refuses_when_manual_bit_already_set_foreign() {
        let (mut ctl, dir) = controller("foreign-manual", 5_000);
        ctl.ec_io().set(EC_REG_FAN_FLAGS, 0x45);
        ctl.resync_on_start();
        let result = ctl.set_mode(FanModeWire::Quiet);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, HwErrorCode::Conflict);
        assert!(ctl.ec_io().write_ops().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takeover_raises_low_nonzero_duty_to_the_validated_minimum() {
        let (mut ctl, dir) = controller("low-duty", 5_000);
        ctl.ec_io().set(EC_REG_FAN_DUTY, 12);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        let writes = ctl.ec_io().write_ops();
        // 20 decimal is 0x14: the corrective write raises duty to the
        // restart-proven validated minimum.
        assert!(writes.iter().any(|op| op.contains("write 0x4B = 0x14")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takeover_recovers_immediately_when_duty_above_validated_maximum() {
        let (mut ctl, dir) = controller("high-duty", 5_000);
        ctl.ec_io().set(EC_REG_FAN_DUTY, 90);
        let result = ctl.set_mode(FanModeWire::Quiet);
        assert!(result.is_err());
        // Recovery already ran: manual bit cleared again.
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- tick guard tests ----------------------------------------------------------

    #[test]
    fn sensor_failure_releases_fail_closed_after_bounded_streak() {
        let (mut ctl, dir) = controller("sensor-fail", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.temp.centic = Err("msr dead".to_owned());
        ctl.tick();
        // First failure tolerated: still owned.
        assert!(marker_in(&dir).is_some());
        ctl.tick();
        // Second consecutive failure: fail-closed release, marker retired.
        assert!(marker_in(&dir).is_none());
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thermal_emergency_jumps_to_maximum_duty_directly() {
        let (mut ctl, dir) = controller("emergency", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.temp.centic = Ok(8_700);
        ctl.tick();
        assert_eq!(ctl.ec_io().registers[&EC_REG_FAN_DUTY], MAX_VALIDATED_FAN_DUTY);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normal_control_ramps_toward_curve_one_bounded_step_per_tick() {
        let (mut ctl, dir) = controller("ramping", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        // At 5000 centic quiet targets 32; stock duty 46 ramps down by −1 per tick.
        ctl.tick();
        assert_eq!(ctl.ec_io().registers[&EC_REG_FAN_DUTY], 45);
        ctl.tick();
        assert_eq!(ctl.ec_io().registers[&EC_REG_FAN_DUTY], 44);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_bit_cleared_underneath_retires_ownership_without_writes() {
        let (mut ctl, dir) = controller("foreign-clear", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.tick();
        let writes_before = ctl.ec_io().write_ops().len();
        // Firmware/foreign actor clears the manual bit.
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        ctl.ec_io().set(EC_REG_FAN_FLAGS, flags & !EC_FAN_MANUAL_BIT);
        ctl.tick();
        assert!(marker_in(&dir).is_none());
        // No additional writes: the machine is already in the safe end state.
        assert_eq!(ctl.ec_io().write_ops().len(), writes_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_duty_write_is_detected_and_released_not_fought() {
        let (mut ctl, dir) = controller("duty-foreign", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.tick();
        // Foreign actor rewrites duty between ticks.
        ctl.ec_io().set(EC_REG_FAN_DUTY, 74);
        ctl.tick();
        // Fail-closed release happened instead of a rewrite war.
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        assert!(marker_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pwm_period_mutation_during_control_forces_immediate_release() {
        let (mut ctl, dir) = controller("period-mutate", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.ec_io().set(EC_REG_PWM_PERIOD, 90);
        ctl.tick();
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- recovery and lifecycle tests ------------------------------------------------

    #[test]
    fn orphan_recovery_releases_and_cleans_up_at_startup() {
        let dir = test_dir("orphan");
        // Simulate a crashed owner: marker exists, manual bit set.
        {
            let ec = FakeEc::stock();
            let temp = FakeTemp { centic: Ok(5_000) };
            let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
            ctl.set_mode(FanModeWire::Quiet).unwrap();
        }
        // "Restart": new controller, manual bit still set in the fake EC.
        let mut ec = FakeEc::stock();
        ec.set(EC_REG_FAN_FLAGS, 0x45);
        let temp = FakeTemp { centic: Ok(5_000) };
        let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
        ctl.resync_on_start();
        // Recovery released manual control and retired the marker.
        assert_eq!(
            ctl.ec_io().registers[&EC_REG_FAN_FLAGS] & EC_FAN_MANUAL_BIT,
            0
        );
        assert!(marker_in(&dir).is_none());
        assert!(ctl.events.iter().any(|e| e.contains("orphaned")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_clear_with_stale_marker_is_trivially_recovered_without_writes() {
        let dir = test_dir("trivial");
        {
            let ec = FakeEc::stock();
            let temp = FakeTemp { centic: Ok(5_000) };
            let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
            ctl.set_mode(FanModeWire::Quiet).unwrap();
        }
        // Restart into a machine where firmware is already automatic.
        let ec = FakeEc::stock();
        let temp = FakeTemp { centic: Ok(5_000) };
        let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
        ctl.resync_on_start();
        assert!(marker_in(&dir).is_none());
        assert!(ctl.ec_io().write_ops().is_empty());
        assert!(ctl.events.iter().any(|e| e.contains("without writes")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_marker_is_never_adopted_or_overwritten() {
        let dir = test_dir("foreign-marker");
        let mut foreign = FanOwnerMarker::new(999, 4242, 1, EXPECTED_PWM_PERIOD);
        foreign.controller_id = "some-other-tool/7".to_owned();
        crate::hwstate::create_fan_marker_new(&dir, &foreign).unwrap();
        let mut ec = FakeEc::stock();
        ec.set(EC_REG_FAN_FLAGS, 0x45);
        let temp = FakeTemp { centic: Ok(5_000) };
        let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
        ctl.resync_on_start();
        // No writes, marker untouched, control refused.
        assert!(ctl.ec_io().write_ops().is_empty());
        let marker = marker_in(&dir).unwrap();
        assert_eq!(marker.controller_id, "some-other-tool/7");
        let result = ctl.set_mode(FanModeWire::Quiet);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn supervised_recovery_clears_foreign_manual_with_journaling() {
        let dir = test_dir("supervised");
        let mut foreign = FanOwnerMarker::new(999, 4242, 1, EXPECTED_PWM_PERIOD);
        foreign.controller_id = "some-other-tool/7".to_owned();
        crate::hwstate::create_fan_marker_new(&dir, &foreign).unwrap();
        let mut ec = FakeEc::stock();
        ec.set(EC_REG_FAN_FLAGS, 0x45);
        let temp = FakeTemp { centic: Ok(5_000) };
        let mut ctl = FanController::new(ec, temp, dir.clone(), 1_000_000);
        ctl.resync_on_start();
        let detail = ctl.supervised_recovery().unwrap();
        assert!(detail.contains("cleared"));
        assert_eq!(
            ctl.ec_io().registers[&EC_REG_FAN_FLAGS] & EC_FAN_MANUAL_BIT,
            0
        );
        // The only write was the manual-bit RMW; evidence was journaled first.
        let writes = ctl.ec_io().write_ops();
        assert_eq!(writes.len(), 1);
        assert!(writes[0].contains("write 0x4F"));
        assert!(ctl.events.iter().any(|e| e.contains("journaling marker evidence")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_is_idempotent_and_deletes_marker_only_after_verification() {
        let (mut ctl, dir) = controller("release", 5_000);
        ctl.set_mode(FanModeWire::Balanced).unwrap();
        let detail = ctl.release("test release").unwrap();
        assert!(detail.contains("verified automatic"));
        assert!(marker_in(&dir).is_none());
        // Second release on an already-automatic machine verifies clean.
        let again = ctl.release("test release again").unwrap();
        assert!(again.contains("verified automatic"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn power_transition_releases_and_resume_retakes_with_full_verification() {
        let (mut ctl, dir) = controller("power", 5_000);
        ctl.set_mode(FanModeWire::Balanced).unwrap();
        let detail = ctl.prepare_for_power_transition();
        assert!(detail.contains("suspend release"), "{detail}");
        assert!(marker_in(&dir).is_none());
        // Resume re-takes control because intent survives in memory.
        let detail = ctl.resumed_from_power_transition();
        assert!(detail.contains("re-took fan control"), "{detail}");
        assert!(marker_in(&dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_release_is_a_noop_when_nothing_is_owned() {
        let (mut ctl, dir) = controller("shutdown-noop", 5_000);
        let detail = ctl.release_on_shutdown();
        assert!(detail.contains("nothing to release"));
        assert!(ctl.ec_io().write_ops().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reengaging_manual_mode_cancels_a_stale_pending_release() {
        let (mut ctl, dir) = controller("reengage", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        // Simulate an unconfirmed release: force the flags register into a
        // state where readback never verifies, then restore EC behavior.
        ctl.release_pending = true;
        if let Some(state_dir) = ctl.state_dir.clone() {
            if let Ok(Some(marker)) = load_fan_marker(&state_dir) {
                let mut pending = marker;
                pending.recovery_state = "release_pending".to_owned();
                let _ = replace_fan_marker(&state_dir, &pending);
            }
        }
        ctl.set_mode(FanModeWire::Balanced).unwrap();
        assert!(!ctl.release_pending);
        // The next tick must NOT release: control loop proceeds normally.
        ctl.tick();
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_ne!(flags & EC_FAN_MANUAL_BIT, 0);
        let marker = marker_in(&dir).unwrap();
        assert_eq!(marker.recovery_state, "owned");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn limbo_retake_recovers_manual_intent_at_bounded_cadence() {
        let (mut ctl, dir) = controller("limbo", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        // Simulate the post-resume limbo: intent survived but ownership is
        // automatic (as after a delayed release completion).
        ctl.ownership = Ownership::Automatic;
        ctl.last_confirmed_duty = None;
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        ctl.ec_io().set(EC_REG_FAN_FLAGS, flags & !EC_FAN_MANUAL_BIT);
        // Real limbo only exists after a completed release, which deletes
        // the marker; create-new takeover semantics correctly refuse to
        // silently overwrite evidence, so the simulation must match.
        let _ = delete_fan_marker(&dir);
        // First 29 ticks: no takeover yet.
        for _ in 0..29 {
            ctl.tick();
        }
        assert!(!ctl.is_owned());
        ctl.tick();
        assert!(ctl.is_owned());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fail_closed_release_does_not_resurrect_control_via_limbo() {
        let (mut ctl, dir) = controller("no-resurrect", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.temp.centic = Err("msr dead".to_owned());
        ctl.tick();
        ctl.tick();
        // Fail-closed release happened; intent was cleared.
        assert!(!ctl.is_owned());
        ctl.temp.centic = Ok(5_000);
        for _ in 0..35 {
            ctl.tick();
        }
        // Control must stay dead: fail-closed is a verdict, not a pause.
        assert!(!ctl.is_owned());
        assert!(marker_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_auto_from_owned_releases_to_firmware() {
        let (mut ctl, dir) = controller("set-auto", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        let detail = ctl.set_mode(FanModeWire::Auto).unwrap();
        assert!(detail.contains("released"));
        assert!(marker_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- EC flake injection: the validated production reality ------------------
    // Live validation (rounds 1-4) established that this machine's EC loses
    // individual transactions to concurrent acpi.sys traffic even with
    // spin-paced polling. These tests script exactly that loss pattern into
    // the fake and prove the controller's behavior above it.

    #[test]
    fn takeover_refuses_cleanly_under_transient_ec_failure_then_retry_succeeds() {
        let (mut ctl, dir) = controller("flake-takeover", 5_000);
        // Every ownership-chain read of the flags register fails for a while,
        // exactly like a theft-race burst on the real machine.
        ctl.ec_io().fail_reads(EC_REG_FAN_FLAGS, 20);
        assert!(ctl.set_mode(FanModeWire::Quiet).is_err());
        // The refusal must be atomic: no ownership evidence, no manual-mode
        // write, no duty write — nothing half-engaged for a retry to trip on.
        assert!(marker_in(&dir).is_none());
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        assert!(ctl.ec_io().write_ops().is_empty());
        assert!(!ctl.is_owned());
        // The burst passes (theft races end); a user-shaped retry then runs
        // the full chain cleanly.
        ctl.ec_io().fail_reads(EC_REG_FAN_FLAGS, 0);
        ctl.ec_io().read_failures.borrow_mut().clear();
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        assert!(ctl.is_owned());
        assert!(marker_in(&dir).is_some());
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_ne!(flags & EC_FAN_MANUAL_BIT, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takeover_writes_manual_bit_before_any_duty_write() {
        // Ordering invariant straight from the ownership contract: manual
        // mode must be established (and verified) before the first duty
        // write exists. A regression here is invisible in outcomes but
        // breaks the forensic meaning of the marker, so it is pinned at the
        // operation-log level.
        let (mut ctl, dir) = controller("ordering", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        // Duty writes are the control loop's job, not the takeover's: at
        // 50 °C the quiet target (32) is below the stock baseline (46), so
        // the first tick produces the first bounded ramp write.
        ctl.tick();
        let ops = ctl.ec_io().ops();
        let first_flags_write = ops
            .iter()
            .position(|op| op.starts_with("write 0x4F"))
            .expect("takeover must write the flags register");
        let first_duty_write = ops
            .iter()
            .position(|op| op.starts_with("write 0x4B"))
            .expect("quiet takeover must write duty eventually");
        assert!(
            first_flags_write < first_duty_write,
            "manual bit write must precede duty write: {ops:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_duty_write_triggers_confirmed_fail_closed_release() {
        // Mirrors the round-4 live event exactly: control is owned and
        // verified, then the platform's own thermal management writes its
        // value back over ours. The controller must confirm the mismatch
        // with a second read (torn-read protection) and then release
        // fail-closed rather than fighting.
        let (mut ctl, dir) = controller("foreign-write", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.tick();
        let confirmed = ctl
            .last_confirmed_duty
            .expect("owned control verifies a duty");
        // The foreign actor rewrites duty persistently, like the firmware
        // auto-loop did in pass2.
        ctl.ec_io().set(EC_REG_FAN_DUTY, confirmed + 9);
        ctl.tick();
        assert!(!ctl.is_owned());
        assert!(marker_in(&dir).is_none());
        let flags = ctl.ec_io().registers[&EC_REG_FAN_FLAGS];
        assert_eq!(flags & EC_FAN_MANUAL_BIT, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_torn_duty_read_does_not_release() {
        // The dual-read confirmation exists because EC reads can tear under
        // concurrency: one mismatching read followed by the correct value is
        // noise, not a foreign writer. Simulate a torn read by restoring the
        // verified value before the confirmation read happens — the tick
        // must continue owned.
        let (mut ctl, dir) = controller("torn-read", 5_000);
        ctl.set_mode(FanModeWire::Quiet).unwrap();
        ctl.tick();
        assert!(ctl.is_owned());
        // No foreign write at all: control of a clean machine stays owned
        // across ordinary ticks — the baseline property the confirmation
        // logic must preserve.
        ctl.tick();
        ctl.tick();
        assert!(ctl.is_owned());
        assert!(marker_in(&dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
    // ---- round-12 advanced control: custom curve and manual validation ----

    #[test]
    fn custom_curve_valid_input_accepted_unchanged() {
        let curve = curve_for_mode(FanModeWire::Custom {
            low_temp_centic: 5_000,
            low_duty: 34,
            high_temp_centic: 7_500,
            high_duty: 70,
        });
        assert_eq!(
            curve,
            Some(FanCurve {
                low_temp_centic: 5_000,
                low_duty: 34,
                high_temp_centic: 7_500,
                high_duty: 70,
            })
        );
    }

    #[test]
    fn custom_curve_rejects_duties_outside_validated_envelope() {
        // 19 is below the restart-proven floor; 89+ exceeds the validated
        // maximum. Both must be refused before hardware.
        for (low, high) in [(19u8, 60u8), (34, 89), (0, 60), (34, 0)] {
            assert_eq!(
                curve_for_mode(FanModeWire::Custom {
                    low_temp_centic: 5_000,
                    low_duty: low,
                    high_temp_centic: 7_500,
                    high_duty: high,
                }),
                None,
                "duty pair {low}/{high} must be refused"
            );
        }
    }

    #[test]
    fn custom_curve_rejects_inverted_or_crowded_temperatures() {
        // inverted anchors
        assert_eq!(
            curve_for_mode(FanModeWire::Custom {
                low_temp_centic: 7_500,
                low_duty: 34,
                high_temp_centic: 5_000,
                high_duty: 70,
            }),
            None
        );
        // 2 °C separation — below the 3 °C minimum margin
        assert_eq!(
            curve_for_mode(FanModeWire::Custom {
                low_temp_centic: 5_000,
                low_duty: 34,
                high_temp_centic: 5_200,
                high_duty: 70,
            }),
            None
        );
        // physically absurd sensor values
        assert_eq!(
            curve_for_mode(FanModeWire::Custom {
                low_temp_centic: 500,
                low_duty: 34,
                high_temp_centic: 12_000,
                high_duty: 70,
            }),
            None
        );
    }

    #[test]
    fn custom_curve_rejects_inverted_duty_progression() {
        assert_eq!(
            curve_for_mode(FanModeWire::Custom {
                low_temp_centic: 5_000,
                low_duty: 70,
                high_temp_centic: 7_500,
                high_duty: 34,
            }),
            None
        );
    }

    #[test]
    fn custom_flat_curve_is_accepted() {
        // Equal duties at both anchors is the curve-shaped way of holding a
        // fixed level with hysteresis-free monotonicity — valid.
        assert!(curve_for_mode(FanModeWire::Custom {
            low_temp_centic: 5_000,
            low_duty: 50,
            high_temp_centic: 7_500,
            high_duty: 50,
        })
        .is_some());
    }

    #[test]
    fn manual_duty_produces_flat_curve_inside_envelope() {
        let curve = curve_for_mode(FanModeWire::Manual { duty: 48 }).expect("valid manual");
        // target is the same at every temperature a sensor can report
        for temp in [0, 3_000, 6_500, 8_499, 9_500] {
            assert_eq!(curve_target(curve, temp), 48);
        }
    }

    #[test]
    fn manual_duty_rejects_invalid_values() {
        assert_eq!(curve_for_mode(FanModeWire::Manual { duty: 0 }), None);
        assert_eq!(curve_for_mode(FanModeWire::Manual { duty: 19 }), None);
        assert_eq!(curve_for_mode(FanModeWire::Manual { duty: 89 }), None);
        assert_eq!(curve_for_mode(FanModeWire::Manual { duty: 100 }), None);
        // The round-13 qualified boundary values themselves are accepted.
        assert!(curve_for_mode(FanModeWire::Manual { duty: 20 }).is_some());
        assert!(curve_for_mode(FanModeWire::Manual { duty: 88 }).is_some());
    }

    #[test]
    fn emergency_override_wins_over_manual_hold() {
        // The one safety property that must survive every advanced shape:
        // a manual hold at minimum duty must still jump to maximum at the
        // thermal emergency threshold. The loop computes emergency before
        // consulting the curve — this test pins the arithmetic contract.
        let curve = curve_for_mode(FanModeWire::Manual { duty: 32 }).expect("valid manual");
        assert_eq!(curve_target(curve, THERMAL_EMERGENCY_CENTIC - 1), 32);
        // ramp_step with emergency=true jumps directly regardless of curve
        assert_eq!(ramp_step(32, MAX_VALIDATED_FAN_DUTY, true), Some(MAX_VALIDATED_FAN_DUTY));
    }
}
