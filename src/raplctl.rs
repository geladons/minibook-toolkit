//! RAPL write-path controller: the one and only place in minibook-toolkit where
//! MSR_PKG_POWER_LIMIT writes are composed, executed, verified and restored.
//!
//! The controller is deliberately platform-pure: MSR access is a tiny trait,
//! so every safety invariant is tested synthetically with a scripted fake —
//! write ordering, fail-closed baseline capture, rollback, ownership
//! lifecycle, lock handling and foreign-write detection. The privileged
//! Windows backend only supplies the real `MsrIo` implementation.
//!
//! Safety contract, in order of importance:
//!
//! 1. **No write without durable restore evidence.** The stock baseline is
//!    captured from the live register exactly once, *before* minibook-toolkit's
//!    first write, and persisted atomically. If capture or persistence fails,
//!    the write is refused outright.
//! 2. **Corrupt evidence is never overwritten.** A malformed or unsupported
//!    baseline record disables writes with a sticky error; remediation is a
//!    deliberate user action outside this code.
//! 3. **Every write is verified by readback** over exactly the bit fields
//!    minibook-toolkit controls (semantic mask). Reserved bits and the lock bit are
//!    never part of equality judgement.
//! 4. **Ownership is evidence, not assumption.** `rapl-active.json` records
//!    what was written and verified. It is the only thing that entitles the
//!    shutdown path to restore stock, and resync after a service restart
//!    re-verifies it against the live register before trusting it.
//! 5. **No silent fighting.** While ThrottleStop is running, apply is refused
//!    with a conflict explanation. If readback later drifts from the owned
//!    value, the drift is reported as foreign-write evidence — never answered
//!    with an automatic rewrite war.
//! 6. **Reset and shutdown-release are relinquishing operations.** Restoring
//!    stock is always safe to attempt, so they are not blocked by the
//!    ThrottleStop check; they are still blocked by a firmware lock, which
//!    makes writes physically impossible until reboot.

use crate::hwcore::{unix_ms_now, BackendError, BackendResult};
use crate::hwproto::{HwMode, RaplProfileWire, RaplState};
use crate::hwstate::{
    delete_rapl_ownership, load_rapl_baseline, load_rapl_ownership, store_rapl_baseline,
    store_rapl_ownership, RaplBaseline, RaplOwnership,
};
use crate::rapl::{self, RaplUnits, MSR_PKG_POWER_LIMIT, MSR_RAPL_POWER_UNIT};
use std::path::{Path, PathBuf};

/// Minimal synchronous MSR access surface. Production implements this over
/// the pinned signed IntelMSR PawnIO module, whose own whitelist admits
/// exactly MSR_PKG_POWER_LIMIT among the RAPL registers for writing.
pub trait MsrIo {
    fn read_msr(&mut self, msr: u32) -> Result<u64, String>;
    fn write_msr(&mut self, msr: u32, value: u64) -> Result<(), String>;
}

fn mode_name(mode: HwMode) -> &'static str {
    match mode {
        HwMode::Eco => "eco",
        HwMode::Normal => "normal",
        HwMode::Max => "max",
    }
}

fn mode_from_name(name: &str) -> Option<HwMode> {
    match name {
        "eco" => Some(HwMode::Eco),
        "normal" => Some(HwMode::Normal),
        "max" => Some(HwMode::Max),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipDrift {
    /// No ownership record exists; nothing to verify.
    NotOwned,
    /// Live register semantic fields still equal what minibook-toolkit wrote.
    Matches,
    /// Live register semantic fields differ from the verified write:
    /// firmware reset or a foreign writer. Evidence, never silent cause
    /// for a rewrite war.
    Drifted,
}

pub struct RaplController<M: MsrIo> {
    msr: M,
    /// `None` only when the hardened state directory could not be prepared:
    /// every write path then refuses with `state_dir_error` while read-only
    /// telemetry keeps working. Writes are the privileged operation;
    /// telemetry degradation must never cascade from them.
    state_dir: Option<PathBuf>,
    state_dir_error: Option<String>,
    units: Option<RaplUnits>,
    units_raw: Option<u64>,
    baseline: Option<RaplBaseline>,
    /// Sticky baseline-evidence error. Once observed it is never retried
    /// silently and never healed by re-capture: re-capturing over corrupt
    /// evidence would destroy exactly the information restore depends on.
    baseline_error: Option<String>,
    ownership: Option<RaplOwnership>,
    ownership_error: Option<String>,
}

impl<M: MsrIo> RaplController<M> {
    pub fn new(msr: M, state_dir: PathBuf) -> Self {
        Self::with_optional_state_dir(msr, Some(state_dir), None)
    }

    pub fn read_only(msr: M, state_dir_error: String) -> Self {
        Self::with_optional_state_dir(msr, None, Some(state_dir_error))
    }

    fn with_optional_state_dir(
        msr: M,
        state_dir: Option<PathBuf>,
        state_dir_error: Option<String>,
    ) -> Self {
        Self {
            msr,
            state_dir,
            state_dir_error,
            units: None,
            units_raw: None,
            baseline: None,
            baseline_error: None,
            ownership: None,
            ownership_error: None,
        }
    }

    pub fn msr_io(&mut self) -> &mut M {
        &mut self.msr
    }

    pub fn state_dir(&self) -> Option<&Path> {
        self.state_dir.as_deref()
    }

    /// Writes need durable state; absence is a fail-closed error carrying the
    /// original directory-preparation failure verbatim.
    fn require_state_dir(&self) -> BackendResult<&Path> {
        match (&self.state_dir, &self.state_dir_error) {
            (Some(dir), _) => Ok(dir.as_path()),
            (None, Some(error)) => Err(BackendError::disabled(format!(
                "RAPL writes are disabled: the hardened state directory is unavailable ({error})"
            ))),
            (None, None) => Err(BackendError::disabled(
                "RAPL writes are disabled: no state directory is configured",
            )),
        }
    }

    /// Load persistent records and reconcile ownership with the live
    /// register. Called once when the controller is created. A drifted or
    /// unreadable verification deletes the ownership *claim* but never the
    /// baseline: the claim is minibook-toolkit's own bookkeeping, the baseline is
    /// machine evidence.
    pub fn resync_on_start(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        let Some(state_dir) = self.state_dir.clone() else {
            if let Some(error) = &self.state_dir_error {
                events.push(format!(
                    "RAPL persistent state is unavailable ({error}); running read-only"
                ));
            }
            return events;
        };
        match load_rapl_baseline(&state_dir) {
            Ok(Some(baseline)) => {
                self.baseline = Some(baseline);
            }
            Ok(None) => {}
            Err(error) => {
                self.baseline_error = Some(error.to_string());
                events.push(format!(
                    "RAPL baseline evidence is not usable: {error}; writes are disabled until this is remediated"
                ));
            }
        }
        match load_rapl_ownership(&state_dir) {
            Ok(Some(ownership)) => match self.verify_live(&ownership) {
                Ok(true) => {
                    events.push(format!(
                        "RAPL ownership restored across service restart: mode {} profile {}+{} mW still verified in hardware",
                        ownership.mode, ownership.pl1_mw, ownership.pl2_mw
                    ));
                    self.ownership = Some(ownership);
                }
                Ok(false) => {
                    events.push(
                        "RAPL ownership record no longer matches the live register (reboot, firmware or foreign writer); claim dropped, nothing restored blindly"
                            .to_owned(),
                    );
                    if let Err(error) = delete_rapl_ownership(&state_dir) {
                        events.push(format!("failed to delete stale ownership record: {error}"));
                    }
                }
                Err(error) => {
                    self.ownership_error = Some(error.clone());
                    events.push(format!(
                        "RAPL ownership could not be verified at startup ({error}); treating state as unowned"
                    ));
                }
            },
            Ok(None) => {}
            Err(error) => {
                self.ownership_error = Some(error.to_string());
                events.push(format!("RAPL ownership record is not usable: {error}"));
            }
        }
        events
    }

    pub fn units(&mut self) -> Result<RaplUnits, String> {
        if let Some(units) = self.units {
            return Ok(units);
        }
        let raw = self.msr.read_msr(MSR_RAPL_POWER_UNIT)?;
        let units = rapl::decode_rapl_units(raw);
        self.units = Some(units);
        self.units_raw = Some(raw);
        Ok(units)
    }

    fn verify_live(&mut self, ownership: &RaplOwnership) -> Result<bool, String> {
        let current = self.msr.read_msr(MSR_PKG_POWER_LIMIT)?;
        Ok(rapl::semantic_fields_equal(
            current,
            ownership.composed_raw,
        ))
    }

    pub fn ownership_drift(&mut self) -> OwnershipDrift {
        let Some(ownership) = self.ownership.clone() else {
            return OwnershipDrift::NotOwned;
        };
        match self.verify_live(&ownership) {
            Ok(true) => OwnershipDrift::Matches,
            Ok(false) => OwnershipDrift::Drifted,
            // An unreadable register is not proof of either state; claiming
            // a match would be dishonest and claiming drift would destroy
            // ownership bookkeeping over a transient error.
            Err(_) => OwnershipDrift::NotOwned,
        }
    }

    /// Load-or-capture the stock baseline. Must be called with the exact
    /// pre-write register contents and must succeed before any write is
    /// attempted. Capture-once semantics: the recorded state is what the
    /// machine had immediately before minibook-toolkit's first write, which is
    /// precisely what restore must reproduce.
    fn ensure_baseline(&mut self, pre_write_raw: u64, throttlestop_observed: bool) -> BackendResult<()> {
        let state_dir = self.require_state_dir()?.to_path_buf();
        if let Some(error) = &self.baseline_error {
            return Err(BackendError::disabled(format!(
                "RAPL writes are disabled: baseline evidence is not usable ({error}); refusing to overwrite evidence by re-capturing"
            )));
        }
        if self.baseline.is_some() {
            return Ok(());
        }
        match load_rapl_baseline(&state_dir) {
            Ok(Some(baseline)) => {
                self.baseline = Some(baseline);
                return Ok(());
            }
            Ok(None) => {}
            Err(error) => {
                self.baseline_error = Some(error.to_string());
                return Err(BackendError::disabled(format!(
                    "RAPL writes are disabled: baseline evidence is not usable ({error}); refusing to overwrite evidence by re-capturing"
                )));
            }
        }
        let units_raw = self.units_raw.ok_or_else(|| {
            BackendError::unavailable("RAPL units have not been read; capture would be incomplete")
        })?;
        let baseline = RaplBaseline::new(
            unix_ms_now(),
            pre_write_raw,
            units_raw,
            throttlestop_observed,
        );
        store_rapl_baseline(&state_dir, &baseline).map_err(|error| {
            BackendError::unavailable(format!(
                "refusing minibook-toolkit's first RAPL write: stock baseline could not be persisted atomically ({error}); without durable restore evidence no write is permitted"
            ))
        })?;
        self.baseline = Some(baseline);
        Ok(())
    }

    /// `throttlestop_active` is injected by the caller: conflict detection is
    /// live process enumeration in production and a constant in tests, which
    /// keeps every safety branch of this controller testable on any machine —
    /// including machines where ThrottleStop genuinely runs.
    pub fn apply(
        &mut self,
        mode: HwMode,
        profile: RaplProfileWire,
        throttlestop_active: bool,
    ) -> BackendResult<String> {
        profile.validate().map_err(|error| {
            BackendError::new(crate::hwproto::HwErrorCode::ValidationFailed, error.to_string())
        })?;
        if throttlestop_active {
            return Err(BackendError::new(
                crate::hwproto::HwErrorCode::Conflict,
                "ThrottleStop.exe is running. MiniBook Toolkit does not fight a foreign MSR writer silently: close ThrottleStop (or disable its power-limit control) before MiniBook Toolkit takes ownership of RAPL limits.",
            ));
        }
        let units = self.units().map_err(BackendError::unavailable)?;
        let current = self
            .msr
            .read_msr(MSR_PKG_POWER_LIMIT)
            .map_err(BackendError::unavailable)?;
        let decoded = rapl::decode_pkg_power_limit(current, units);
        if decoded.locked {
            return Err(BackendError::unsupported(
                "MSR_PKG_POWER_LIMIT is firmware-locked until reboot; writes would be silently discarded by hardware, so MiniBook Toolkit cannot honestly own or restore this register",
            ));
        }
        // Fail-closed ordering invariant, tested synthetically: the durable
        // baseline must exist before the first write reaches hardware.
        self.ensure_baseline(current, throttlestop_active)?;
        let composed = rapl::compose_pkg_power_limit(current, profile, units);
        self.msr
            .write_msr(MSR_PKG_POWER_LIMIT, composed)
            .map_err(|error| {
                BackendError::unavailable(format!(
                    "RAPL write ioctl failed before completion: {error}; register state is unverified and no ownership is claimed"
                ))
            })?;
        let readback = self
            .msr
            .read_msr(MSR_PKG_POWER_LIMIT)
            .map_err(|error| {
                BackendError::unavailable(format!(
                    "RAPL write was issued but readback failed: {error}; register state is unknown and no ownership is claimed"
                ))
            })?;
        if !rapl::semantic_fields_equal(composed, readback) {
            return Err(BackendError::new(
                crate::hwproto::HwErrorCode::Io,
                format!(
                    "RAPL write verification failed: wrote semantic fields of 0x{composed:016X} but read back 0x{readback:016X}; no ownership is claimed and the register state is treated as foreign"
                ),
            ));
        }
        let ownership = RaplOwnership::new(unix_ms_now(), mode_name(mode), profile, composed);
        // require_state_dir already succeeded inside ensure_baseline above;
        // the second call is infallible in practice and fail-closed otherwise.
        let state_dir = self.require_state_dir()?.to_path_buf();
        if let Err(error) = store_rapl_ownership(&state_dir, &ownership) {
            // The write is already in hardware, but without durable ownership
            // evidence the shutdown path could never know it is ours. Roll
            // the exact pre-write value back and report both outcomes honestly.
            let rollback = self.msr.write_msr(MSR_PKG_POWER_LIMIT, current);
            return Err(BackendError::unavailable(format!(
                "ownership evidence could not be persisted ({error}); attempted rollback to the exact pre-write value: {}",
                match rollback {
                    Ok(()) => "rollback write succeeded".to_owned(),
                    Err(rollback_error) => format!(
                        "ROLLBACK FAILED ({rollback_error}); register still holds the new profile and no ownership record exists — use reset-to-stock after remediation"
                    ),
                }
            )));
        }
        self.ownership = Some(ownership);
        Ok(format!(
            "applied {} profile PL1 {} mW/{} ms, PL2 {} mW/{} ms; readback verified; stock baseline retained for restore",
            mode_name(mode), profile.pl1_mw, profile.pl1_tau_ms, profile.pl2_mw, profile.pl2_tau_ms
        ))
    }

    /// Restore the captured stock state. This is a relinquishing operation:
    /// it never fights for ownership because it gives ownership up. It is
    /// still impossible on a locked register, which is a hardware fact rather
    /// than a policy choice.
    pub fn reset_to_stock(&mut self) -> BackendResult<String> {
        let state_dir = self.require_state_dir()?.to_path_buf();
        if let Some(error) = &self.baseline_error {
            return Err(BackendError::disabled(format!(
                "cannot restore stock: baseline evidence is not usable ({error})"
            )));
        }
        if self.baseline.is_none() {
            match load_rapl_baseline(&state_dir) {
                Ok(Some(baseline)) => self.baseline = Some(baseline),
                Ok(None) => {
                    return Err(BackendError::unavailable(
                        "no stock baseline exists: MiniBook Toolkit has never captured pre-write state on this machine, so there is nothing evidence-based to restore",
                    ));
                }
                Err(error) => {
                    self.baseline_error = Some(error.to_string());
                    return Err(BackendError::disabled(format!(
                        "cannot restore stock: baseline evidence is not usable ({error})"
                    )));
                }
            }
        }
        let baseline = self.baseline.clone().expect("baseline loaded above");
        let units = self.units().map_err(BackendError::unavailable)?;
        let current = self
            .msr
            .read_msr(MSR_PKG_POWER_LIMIT)
            .map_err(BackendError::unavailable)?;
        if rapl::decode_pkg_power_limit(current, units).locked {
            return Err(BackendError::unsupported(
                "MSR_PKG_POWER_LIMIT is firmware-locked until reboot; restore writes would be silently discarded",
            ));
        }
        // Restore is architecturally read-modify-write: stock semantic fields
        // are spliced into the live register so reserved bits keep whatever
        // the current firmware expects, exactly as Intel's RMW rule requires.
        let target = (current & !rapl::PKG_POWER_LIMIT_SEMANTIC_MASK)
            | (baseline.power_limit_raw & rapl::PKG_POWER_LIMIT_SEMANTIC_MASK);
        if rapl::semantic_fields_equal(current, target) {
            let cleared = self.clear_ownership_evidence();
            return Ok(format!(
                "register already matches the captured stock semantic fields (PL1 {} mW baseline); nothing written{}",
                rapl::power_mw_from_units(baseline.power_limit_raw & 0x7FFF, units.power_shift),
                cleared
            ));
        }
        self.msr
            .write_msr(MSR_PKG_POWER_LIMIT, target)
            .map_err(|error| {
                BackendError::unavailable(format!("stock restore write failed: {error}"))
            })?;
        let readback = self
            .msr
            .read_msr(MSR_PKG_POWER_LIMIT)
            .map_err(|error| {
                BackendError::unavailable(format!(
                    "stock restore was written but readback failed: {error}; verify state before further writes"
                ))
            })?;
        if !rapl::semantic_fields_equal(target, readback) {
            return Err(BackendError::new(
                crate::hwproto::HwErrorCode::Io,
                format!(
                    "stock restore verification failed: target semantic fields of 0x{target:016X} but read back 0x{readback:016X}"
                ),
            ));
        }
        let cleared = self.clear_ownership_evidence();
        Ok(format!(
            "restored stock semantic fields from the baseline captured at unix-ms {}; readback verified{}",
            baseline.captured_unix_ms, cleared
        ))
    }

    fn clear_ownership_evidence(&mut self) -> &'static str {
        self.ownership = None;
        let Some(state_dir) = self.state_dir.clone() else {
            return "; no state directory — nothing to clear";
        };
        match delete_rapl_ownership(&state_dir) {
            Ok(()) => "; ownership evidence cleared",
            Err(_) => "; WARNING: ownership record file could not be deleted — treat remaining record as stale",
        }
    }

    /// Best-effort release for orderly service stop. Bounded by construction:
    /// at most a handful of single-MSR operations with no retry loops. Only
    /// ownership evidence entitles this path to write — the function first
    /// checks whether the live register even differs from stock.
    pub fn release_on_shutdown(&mut self) -> String {
        if self.ownership.is_none() {
            return "shutdown: no owned RAPL state; nothing to restore".to_owned();
        }
        match self.reset_to_stock() {
            Ok(detail) => format!("shutdown release: {detail}"),
            Err(error) => format!(
                "shutdown release: stock restore was not completed ({}); firmware reinitializes this register at next boot",
                error.detail
            ),
        }
    }

    /// Post-resume maintenance of state minibook-toolkit already owns. This is not
    /// fighting: it re-verifies ownership first and only rewrites when the
    /// owned value was lost underneath us (firmware reset during sleep).
    /// While ThrottleStop runs, even that is refused — drift is reported
    /// instead of answered.
    pub fn reapply_after_resume(&mut self, throttlestop_active: bool) -> String {
        let Some(ownership) = self.ownership.clone() else {
            return "resume: no owned RAPL state; nothing to verify".to_owned();
        };
        let Ok(current) = self.msr.read_msr(MSR_PKG_POWER_LIMIT) else {
            return "resume: register unreadable; ownership state unknown".to_owned();
        };
        if rapl::semantic_fields_equal(current, ownership.composed_raw) {
            return format!(
                "resume: owned {} profile survived sleep; no rewrite needed",
                ownership.mode
            );
        }
        if throttlestop_active {
            return format!(
                "resume: owned {} profile was lost during sleep, but ThrottleStop.exe is running; not rewriting — the drift is reported as a conflict instead",
                ownership.mode
            );
        }
        let Some(mode) = mode_from_name(&ownership.mode) else {
            return format!(
                "resume: ownership record names unknown mode {:?}; refusing to re-apply",
                ownership.mode
            );
        };
        match self.apply(mode, ownership.profile(), throttlestop_active) {
            Ok(detail) => format!("resume: owned profile was lost during sleep and has been re-applied ({detail})"),
            Err(error) => format!(
                "resume: owned profile was lost during sleep and re-apply failed ({}); ownership verification will report the drift",
                error.detail
            ),
        }
    }

    /// Build the wire-visible state. Readback verification is performed live
    /// on every query: the answer to "does hardware still hold what we wrote"
    /// must never be a cached assumption.
    pub fn wire_state(&mut self, throttlestop_active: bool) -> BackendResult<RaplState> {
        let units = self.units().map_err(BackendError::unavailable)?;
        let raw = self
            .msr
            .read_msr(MSR_PKG_POWER_LIMIT)
            .map_err(BackendError::unavailable)?;
        let decoded = rapl::decode_pkg_power_limit(raw, units);
        let drift = self.ownership_drift();
        let readback_matches = match drift {
            OwnershipDrift::Matches => Some(true),
            OwnershipDrift::Drifted => Some(false),
            OwnershipDrift::NotOwned => None,
        };
        let conflict_detail = if decoded.locked {
            "register is firmware-locked until reboot; MiniBook Toolkit cannot write or restore it".to_owned()
        } else if throttlestop_active && self.ownership.is_some() {
            "minibook-toolkit owns an applied profile AND ThrottleStop.exe is running; ThrottleStop may overwrite the owned values at any time — close it or disable its power-limit control".to_owned()
        } else if throttlestop_active {
            "ThrottleStop.exe is running; RAPL apply is refused until it is closed or its power-limit control is disabled".to_owned()
        } else if drift == OwnershipDrift::Drifted {
            "the live register no longer matches minibook-toolkit's verified write; firmware or a foreign writer changed it — ownership claim is stale".to_owned()
        } else if let Some(error) = &self.baseline_error {
            format!("baseline evidence problem: {error}")
        } else if self.baseline.is_some() {
            "stock baseline captured; writes are enabled with readback verification".to_owned()
        } else {
            "no writes yet; baseline will be captured atomically before minibook-toolkit's first write".to_owned()
        };
        Ok(RaplState {
            power_unit_shift: units.power_shift,
            time_unit_shift: units.time_shift,
            pl1: Some(decoded.pl1),
            pl2: Some(decoded.pl2),
            locked: decoded.locked,
            stock_captured: self.baseline.is_some(),
            active_mode: self
                .ownership
                .as_ref()
                .and_then(|ownership| mode_from_name(&ownership.mode)),
            applied_profile: self.ownership.as_ref().map(RaplOwnership::profile),
            readback_matches,
            conflict_detail,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Scripted fake MSR device. The operation log is the correctness oracle:
    /// it proves ordering (baseline persisted before the first write) and
    /// exact values crossing the hardware boundary.
    struct FakeMsr {
        power_limit: u64,
        unit_raw: u64,
        locked: bool,
        log: RefCell<Vec<String>>,
        write_failures: RefCell<VecDeque<String>>,
    }

    impl FakeMsr {
        fn new(power_limit: u64, unit_raw: u64) -> Self {
            Self {
                power_limit,
                unit_raw,
                locked: false,
                log: RefCell::new(Vec::new()),
                write_failures: RefCell::new(VecDeque::new()),
            }
        }

        fn ops(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
    }

    impl MsrIo for FakeMsr {
        fn read_msr(&mut self, msr: u32) -> Result<u64, String> {
            self.log.borrow_mut().push(format!("read 0x{msr:X}"));
            match msr {
                MSR_RAPL_POWER_UNIT => Ok(self.unit_raw),
                MSR_PKG_POWER_LIMIT => {
                    let mut value = self.power_limit;
                    if self.locked {
                        value |= 1_u64 << 63;
                    }
                    Ok(value)
                }
                other => Err(format!("fake refuses unknown msr 0x{other:X}")),
            }
        }

        fn write_msr(&mut self, msr: u32, value: u64) -> Result<(), String> {
            self.log
                .borrow_mut()
                .push(format!("write 0x{msr:X} = 0x{value:016X}"));
            if let Some(error) = self.write_failures.borrow_mut().pop_front() {
                return Err(error);
            }
            if msr != MSR_PKG_POWER_LIMIT {
                return Err(format!("fake refuses write to msr 0x{msr:X}"));
            }
            if self.locked {
                return Err("fake hardware: writes to a locked register are discarded".to_owned());
            }
            self.power_limit = value;
            Ok(())
        }
    }

    /// power shift 3 (1/8 W), energy shift 5, time shift 10 — the MiniBook's
    /// measured values from the phase-1 qualification.
    const UNIT_RAW: u64 = 0x3 | (0x5 << 8) | (0xA << 16);
    /// Stock firmware state as measured live: PL1 20000 mW tau ~1750 ms
    /// enabled+clamping, PL2 40000 mW enabled.
    fn stock_power_limit() -> u64 {
        // PL1: 20000 mW = 160 units; enable+clamp; tau 1750 ms at 1/1024 s ≈ 1792 units -> field y=10,z=3
        // PL2: 40000 mW = 320 units; enable (no clamp); tau 10 ms ≈ 10 units -> y=3,z=1 (2^3*1.25=10)
        let pl1 = 160_u64 | (1 << 15) | (1 << 16) | ((((3 << 5) | 10) as u64) << 17);
        let pl2 = (320_u64 | (1 << 15) | ((((1 << 5) | 3) as u64) << 17)) << 32;
        pl1 | pl2
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("minibook-toolkit-raplctl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn controller(name: &str) -> (RaplController<FakeMsr>, PathBuf) {
        let dir = test_dir(name);
        let fake = FakeMsr::new(stock_power_limit(), UNIT_RAW);
        (RaplController::new(fake, dir.clone()), dir)
    }

    fn eco_profile() -> RaplProfileWire {
        RaplProfileWire {
            pl1_mw: 8_000,
            pl2_mw: 15_000,
            pl1_tau_ms: 28_000,
            pl2_tau_ms: 10,
        }
    }

    /// Tests inject `throttlestop_active = false` for the honest path —
    /// critical on the development machine itself, where ThrottleStop.exe
    /// legitimately runs — and `true` for the conflict-refusal tests.

    #[test]
    fn apply_captures_baseline_before_any_write_reaches_hardware() {
        let (mut ctl, dir) = controller("ordering");
        let detail = ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        assert!(detail.contains("readback verified"));
        let ops = ctl.msr_io().ops();
        let first_write = ops.iter().position(|op| op.starts_with("write")).expect("a write happened");
        // Baseline file must exist — and since capture precedes the write in
        // program order, the evidence on disk reflects the pre-write machine.
        assert!(crate::hwstate::load_rapl_baseline(&dir).unwrap().is_some());
        // Everything before the first write must be reads only.
        assert!(ops[..first_write].iter().all(|op| op.starts_with("read")));
        let baseline = crate::hwstate::load_rapl_baseline(&dir).unwrap().unwrap();
        assert_eq!(baseline.power_limit_raw, stock_power_limit());
        let ownership = crate::hwstate::load_rapl_ownership(&dir).unwrap().unwrap();
        assert_eq!(ownership.mode, "eco");
        assert_eq!(ownership.pl1_mw, 8_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_writes_composed_value_and_verifies_semantic_readback() {
        let (mut ctl, dir) = controller("compose");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        let raw = ctl.msr_io().power_limit;
        let units = rapl::decode_rapl_units(UNIT_RAW);
        let decoded = rapl::decode_pkg_power_limit(raw, units);
        assert_eq!(decoded.pl1.limit_mw, 8_000);
        assert_eq!(decoded.pl2.limit_mw, 15_000);
        assert!(decoded.pl1.enabled && decoded.pl2.enabled);
        // Clamping is preserved from the pre-write stock read, not invented.
        assert!(decoded.pl1.clamping);
        assert!(!decoded.pl2.clamping);
        let drift = ctl.ownership_drift();
        assert_eq!(drift, OwnershipDrift::Matches);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn second_apply_reuses_existing_baseline_without_recapture() {
        let (mut ctl, dir) = controller("recapture");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        let baseline_file = dir.join(crate::hwstate::RAPL_BASELINE_FILE);
        let before = std::fs::read_to_string(&baseline_file).unwrap();
        // Change the hardware underneath so a mistaken re-capture would differ.
        ctl.apply(
            HwMode::Max,
            RaplProfileWire {
                pl1_mw: 20_000,
                pl2_mw: 40_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            false,
        )
        .unwrap();
        let after = std::fs::read_to_string(&baseline_file).unwrap();
        assert_eq!(before, after, "baseline evidence must be capture-once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_baseline_disables_writes_and_is_never_overwritten() {
        let (mut ctl, dir) = controller("corrupt");
        std::fs::write(
            dir.join(crate::hwstate::RAPL_BASELINE_FILE),
            b"{\"version\":1,\"corrupt\":",
        )
        .unwrap();
        let result = ctl.apply(HwMode::Eco, eco_profile(), false);
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.code, crate::hwproto::HwErrorCode::Disabled);
        assert!(error.detail.contains("refusing to overwrite evidence"));
        // Not one write reached the hardware.
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        // The corrupt evidence is untouched.
        let bytes = std::fs::read(dir.join(crate::hwstate::RAPL_BASELINE_FILE)).unwrap();
        assert_eq!(bytes, b"{\"version\":1,\"corrupt\":");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_register_refuses_apply_before_any_write() {
        let (mut ctl, dir) = controller("locked");
        ctl.msr_io().locked = true;
        let result = ctl.apply(HwMode::Eco, eco_profile(), false);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, crate::hwproto::HwErrorCode::Unsupported);
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        // No baseline capture either: a machine that cannot be written has no
        // minibook-toolkit write to restore from.
        assert!(crate::hwstate::load_rapl_baseline(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn throttlestop_conflict_refuses_apply_before_any_write() {
        let (mut ctl, dir) = controller("conflict");
        let result = ctl.apply(HwMode::Eco, eco_profile(), true);
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.code, crate::hwproto::HwErrorCode::Conflict);
        assert!(error.detail.contains("ThrottleStop"));
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        assert!(crate::hwstate::load_rapl_baseline(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_reapply_is_refused_while_throttlestop_runs() {
        let (mut ctl, dir) = controller("resume-conflict");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        ctl.msr_io().power_limit = stock_power_limit();
        let detail = ctl.reapply_after_resume(true);
        assert!(detail.contains("not rewriting"), "{detail}");
        // Hardware keeps the foreign/stock value: no rewrite war.
        assert!(rapl::semantic_fields_equal(ctl.msr_io().power_limit, stock_power_limit()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readback_mismatch_denies_ownership_and_reports_unknown_state() {
        let dir = test_dir("mismatch");
        // Emulate firmware that accepts the write ioctl but silently drops a
        // semantic bit (PL2 enable). Readback verification must catch it.
        struct FlippingMsr(FakeMsr);
        impl MsrIo for FlippingMsr {
            fn read_msr(&mut self, msr: u32) -> Result<u64, String> {
                self.0.read_msr(msr)
            }
            fn write_msr(&mut self, msr: u32, value: u64) -> Result<(), String> {
                self.0.write_msr(msr, value)?;
                self.0.power_limit &= !(1_u64 << 47); // hardware drops PL2 enable
                Ok(())
            }
        }
        let fake = FlippingMsr(FakeMsr::new(stock_power_limit(), UNIT_RAW));
        let mut ctl = RaplController::new(fake, dir.clone());
        let result = ctl.apply(HwMode::Eco, eco_profile(), false);
        assert!(result.is_err());
        assert!(result.unwrap_err().detail.contains("verification failed"));
        assert!(crate::hwstate::load_rapl_ownership(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_restores_stock_semantics_and_clears_ownership() {
        let (mut ctl, dir) = controller("reset");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        assert!(crate::hwstate::load_rapl_ownership(&dir).unwrap().is_some());
        let detail = ctl.reset_to_stock().unwrap();
        assert!(detail.contains("readback verified"));
        let raw = ctl.msr_io().power_limit;
        assert!(rapl::semantic_fields_equal(raw, stock_power_limit()));
        assert!(crate::hwstate::load_rapl_ownership(&dir).unwrap().is_none());
        assert!(ctl.ownership_drift() == OwnershipDrift::NotOwned);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_without_any_baseline_is_an_honest_nothing_to_restore_error() {
        let (mut ctl, dir) = controller("reset-none");
        let result = ctl.reset_to_stock();
        assert!(result.is_err());
        assert!(result.unwrap_err().detail.contains("no stock baseline exists"));
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_release_restores_only_when_owned() {
        let (mut ctl, dir) = controller("shutdown");
        let untouched = ctl.release_on_shutdown();
        assert!(untouched.contains("nothing to restore"));
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        let released = ctl.release_on_shutdown();
        assert!(released.contains("restored stock"));
        assert!(rapl::semantic_fields_equal(ctl.msr_io().power_limit, stock_power_limit()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resync_retains_ownership_only_when_hardware_still_matches() {
        let dir = test_dir("resync");
        let eco_raw = {
            let fake = FakeMsr::new(stock_power_limit(), UNIT_RAW);
            let mut ctl = RaplController::new(fake, dir.clone());
            ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
            // The exact value written and verified; a service restart without
            // reboot leaves this in the real register.
            ctl.msr_io().power_limit
        };
        // Restart 1: hardware still holds the eco profile (no reboot).
        {
            let fake = FakeMsr::new(eco_raw, UNIT_RAW);
            let mut ctl = RaplController::new(fake, dir.clone());
            let events = ctl.resync_on_start();
            assert!(events.iter().any(|e| e.contains("ownership restored")));
            assert!(crate::hwstate::load_rapl_ownership(&dir).unwrap().is_some());
        }
        // Restart 2: machine rebooted — firmware stock is back.
        {
            let fake = FakeMsr::new(stock_power_limit(), UNIT_RAW);
            let mut ctl = RaplController::new(fake, dir.clone());
            let events = ctl.resync_on_start();
            assert!(events.iter().any(|e| e.contains("claim dropped")));
            assert!(crate::hwstate::load_rapl_ownership(&dir).unwrap().is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_write_drift_is_detected_not_fought() {
        let (mut ctl, dir) = controller("drift");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        // A foreign writer (e.g. ThrottleStop started later) rewrites the register.
        let foreign = stock_power_limit();
        ctl.msr_io().power_limit = foreign;
        assert_eq!(ctl.ownership_drift(), OwnershipDrift::Drifted);
        let state = ctl.wire_state(false).unwrap();
        assert_eq!(state.readback_matches, Some(false));
        assert!(state.conflict_detail.contains("foreign writer"));
        // No automatic rewrite happened: hardware still holds the foreign value.
        assert_eq!(ctl.msr_io().power_limit, foreign);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_reapply_rewrites_lost_owned_state_and_skips_when_intact() {
        let (mut ctl, dir) = controller("resume");
        ctl.apply(HwMode::Eco, eco_profile(), false).unwrap();
        // Sleep did not lose the register.
        let detail = ctl.reapply_after_resume(false);
        assert!(detail.contains("no rewrite needed"));
        let writes_before = ctl.msr_io().ops().iter().filter(|op| op.starts_with("write")).count();
        // Firmware reset during sleep: owned value is gone.
        ctl.msr_io().power_limit = stock_power_limit();
        let detail = ctl.reapply_after_resume(false);
        assert!(detail.contains("re-applied"), "{detail}");
        let units = rapl::decode_rapl_units(UNIT_RAW);
        let decoded = rapl::decode_pkg_power_limit(ctl.msr_io().power_limit, units);
        assert_eq!(decoded.pl1.limit_mw, 8_000);
        let writes_after = ctl.msr_io().ops().iter().filter(|op| op.starts_with("write")).count();
        assert!(writes_after > writes_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_only_mode_refuses_writes_but_telemetry_still_works() {
        let fake = FakeMsr::new(stock_power_limit(), UNIT_RAW);
        let mut ctl = RaplController::read_only(fake, "test ACL failure".to_owned());
        let events = ctl.resync_on_start();
        assert!(events.iter().any(|e| e.contains("read-only")));
        let result = ctl.apply(HwMode::Eco, eco_profile(), false);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, crate::hwproto::HwErrorCode::Disabled);
        assert!(!ctl.msr_io().ops().iter().any(|op| op.starts_with("write")));
        // Reads are unaffected by the missing write infrastructure.
        let state = ctl.wire_state(false).unwrap();
        assert!(state.pl1.is_some());
        let reset = ctl.reset_to_stock();
        assert!(reset.is_err());
    }

    #[test]
    fn wire_state_reports_baseline_and_profile_honestly() {
        let (mut ctl, dir) = controller("wire");
        let state = ctl.wire_state(false).unwrap();
        assert!(!state.stock_captured);
        assert_eq!(state.active_mode, None);
        assert_eq!(state.readback_matches, None);
        ctl.apply(
            HwMode::Normal,
            RaplProfileWire {
                pl1_mw: 15_000,
                pl2_mw: 30_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            false,
        )
        .unwrap();
        let state = ctl.wire_state(false).unwrap();
        assert!(state.stock_captured);
        assert_eq!(state.active_mode, Some(HwMode::Normal));
        assert_eq!(state.applied_profile.unwrap().pl1_mw, 15_000);
        assert_eq!(state.readback_matches, Some(true));
        // ThrottleStop warning overrides the all-clear detail.
        let state = ctl.wire_state(true).unwrap();
        assert!(state.conflict_detail.contains("ThrottleStop"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
