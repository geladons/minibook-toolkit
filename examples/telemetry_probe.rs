//! Read-only local telemetry probe used for round-9 validation.
//!
//! This example never opens a driver, EC, MSR, SMBus device or power-control
//! API. It samples only the documented operating-system counters exposed by
//! `sysmon`, prints them once, and exits.

use minibook_toolkit::sysmon;
use std::time::Duration;

fn main() {
    let mut cpu = sysmon::CpuSampler::default();
    let mut gpu = sysmon::GpuSampler::default();
    let _ = cpu.sample();
    let _ = gpu.sample();
    std::thread::sleep(Duration::from_millis(1000));

    println!("cpu_percent={:?}", cpu.sample());
    println!("cpu_mhz={:?}", sysmon::read_cpu_mhz());
    println!("memory={:?}", sysmon::read_memory_status());
    println!("battery={:?}", sysmon::read_battery());
    println!("battery_wmi={:?}", sysmon::read_battery_wmi_details());
    println!("gpu={:?}", gpu.sample());
}
