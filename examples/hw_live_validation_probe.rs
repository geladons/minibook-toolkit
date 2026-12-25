//! Consolidated live-validation probe for the elevated round-9 harness.
//!
//! This is the ONLY probe in the project that intentionally performs
//! hardware writes, and it runs exclusively inside the user-approved
//! elevated harness. Its contract:
//!
//! * strictly bounded: fixed step count, fixed durations, no loops that can
//!   outlive the harness window;
//! * self-releasing: every phase ends by restoring the safe end state, and
//!   a best-effort release runs even when a step fails midway — the service
//!   shutdown/release path is the second net underneath;
//! * structured evidence: every line is timestamped `key=value` so the
//!   unprivileged orchestrator can diff machine facts instead of prose;
//! * honest either way: ThrottleStop conflict refusals, unsupported-machine
//!   errors and absent-driver failures are all VALID evidence — the probe
//!   records what truthfully happened, never what was hoped.
//!
//! Phases: baseline capture -> RAPL apply/verify/reset -> fan
//! takeover/ramp observation/release -> final state capture.

use minibook_toolkit::hwclient;
use minibook_toolkit::hwproto::{FanModeWire, HwMode, RaplProfileWire};
use std::time::{SystemTime, UNIX_EPOCH};

fn ts() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("t{millis}")
}

fn line(key: &str, value: impl AsRef<str>) {
    println!("{} {key}={}", ts(), value.as_ref());
}

fn probe(tag: &str) {
    match hwclient::fan_state() {
        Ok(state) => line(
            &format!("{tag}.fan"),
            format!(
                "state={:?} duty={:?} rpm={:?} marker={}/{} detail_len={}",
                state.control_state,
                state.duty_raw,
                state.rpm,
                state.marker_present,
                state.marker_is_ours,
                state.detail.len()
            ),
        ),
        Err(error) => line(&format!("{tag}.fan_error"), error.to_string()),
    }
    match hwclient::rapl_state() {
        Ok(state) => line(&format!("{tag}.rapl"), format!("{state:?}")),
        Err(error) => line(&format!("{tag}.rapl_error"), error.to_string()),
    }
    match hwclient::telemetry() {
        Ok(telemetry) => line(
            &format!("{tag}.telemetry"),
            format!(
                "pkg_centic={:?} power_mw={:?} duty={:?} rpm={:?} ec_cpu={:?}",
                telemetry.cpu_package_centic,
                telemetry.package_power_mw,
                telemetry.fan_duty_raw,
                telemetry.fan_rpm,
                telemetry.ec_cpu_c
            ),
        ),
        Err(error) => line(&format!("{tag}.telemetry_error"), error.to_string()),
    }
}

fn main() {
    line("phase", "baseline");
    probe("base");

    // --- RAPL write validation ---------------------------------------------
    // A deliberately mild profile well inside the validated envelope. The
    // exact watts matter less than the proof chain: apply -> service-side
    // baseline capture -> readback ownership -> reset -> verified stock
    // restore. If ThrottleStop is running the apply is REFUSED — that
    // refusal is itself the conflict-honesty validation.
    line("phase", "rapl");
    let profile = RaplProfileWire {
        pl1_mw: 20_000,
        pl2_mw: 40_000,
        pl1_tau_ms: 1_750,
        pl2_tau_ms: 10,
    };
    match hwclient::apply_rapl_profile(HwMode::Normal, profile) {
        Ok(detail) => line("rapl.apply", detail),
        Err(error) => line("rapl.apply_refused_or_failed", error.to_string()),
    }
    probe("rapl_mid");
    match hwclient::reset_rapl_to_stock() {
        Ok(detail) => line("rapl.reset", detail),
        Err(error) => line("rapl.reset_error", error.to_string()),
    }
    probe("rapl_post");

    // --- Fan control validation ---------------------------------------------
    // Quiet mode engagement, ~8 seconds of ramp/telemetry observation, then
    // release back to firmware automatic. The fan may become AUDIBLY slower
    // or faster during this window; the harness warns the user about that
    // before elevation. Every step is verified service-side; this probe only
    // observes through the same IPC the UI uses.
    line("phase", "fan");
    // The ownership/engage chain is a sequence of dependent EC transactions,
    // and this machine's EC loses individual transactions to concurrent
    // acpi.sys traffic even with spin-paced polling. Retrying the operation
    // is exactly what a real user client does against that reality, so the
    // validation mirrors production behavior: up to three bounded attempts,
    // each outcome logged honestly.
    let mut engaged = None;
    for attempt in 1..=3 {
        match hwclient::set_fan_mode(FanModeWire::Quiet) {
            Ok(detail) => {
                line("fan.engage_quiet", format!("attempt={attempt} {detail}"));
                engaged = Some(());
                break;
            }
            Err(error) => {
                line("fan.engage_refused_or_failed", format!("attempt={attempt} {error}"));
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                }
            }
        }
    }
    if engaged.is_none() {
        line("phase", "fan skipped — no ownership, nothing to release");
        probe("final");
        line("phase", "done");
        return;
    }
    for second in 1..=8 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        probe(&format!("fan_s{second}"));
    }
    match hwclient::set_fan_mode(FanModeWire::Auto) {
        Ok(detail) => line("fan.release_auto", detail),
        Err(error) => line("fan.release_error", error.to_string()),
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    probe("fan_post");

    line("phase", "final");
    probe("final");
    line("phase", "done");
}
