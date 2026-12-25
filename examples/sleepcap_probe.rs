//! Diagnostic probe for the round-8 sleep capability layer.
//!
//! This example is read-only. It prints the same structured facts feature
//! logic consumes, including partial probe errors, so support reports can
//! distinguish unavailable hardware from detection failure.

fn main() {
    let caps = minibook_toolkit::sleepcap::probe();
    println!("windows_platform: {}", caps.windows_platform);
    println!("hardware: {:?}", caps.hardware);
    println!("states: {:#?}", caps.states);
    println!("hibernation: {:?}", caps.hibernation);
    println!("fast_startup_enabled: {:?}", caps.fast_startup_enabled);
    println!(
        "fast_startup_policy_forced_on: {:?}",
        caps.fast_startup_policy_forced_on
    );
    println!(
        "fast_startup_effective_enabled: {:?}",
        caps.fast_startup_effective_enabled()
    );
    println!("wake_timers: {:?}", caps.wake_timers);
    println!("active_scheme: {:?}", caps.active_scheme);
    println!("active_actions: {:?}", caps.active_actions);
    println!("battery_present: {:?}", caps.battery_present);
    println!("sleepstudy_supported: {:?}", caps.sleepstudy_supported());
    println!("aoac_override_relevant: {}", caps.aoac_override_relevant());
    println!(
        "auto_hibernate_blockers: {:?}",
        caps.auto_hibernate_blockers()
    );
    println!("probe_errors: {:#?}", caps.probe_errors);
}
