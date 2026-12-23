//! Elevated EC transaction diagnostic probe (read-only qualification).
//!
//! This probe exists to explain, with raw port-level facts, why ACPI EC read
//! transactions time out or succeed on this machine. It performs no EC RAM
//! writes and no MSR writes: the only port writes are the standard read
//! transaction command/address bytes, which are the unavoidable and
//! documented read path. The data port is never read unless the EC itself
//! raises OBF for our own transaction.
//!
//! Evidence captured:
//! 1. twenty raw status-port samples 5 ms apart (flat zero / flat 0xFF /
//!    live varying bits are decisively different hardware facts);
//! 2. per-microstep transaction traces: every status byte actually observed
//!    between writing the read command and the outcome, including whether
//!    IBF ever sets (proof the EC firmware is processing) and whether OBF
//!    ever rises.

#[cfg(windows)]
mod imp {
    use power_mode::pawnio::{LPC_ACPI_EC_MODULE, PawnIoDevice, read_validated_module};
    use std::time::{Duration, Instant};

    pub struct Device {
        dev: PawnIoDevice,
    }

    impl Device {
        fn read_port(&self, port: u16) -> Result<u8, String> {
            let out = self
                .dev
                .execute("ioctl_pio_read", &[u64::from(port)], 1)
                .map_err(|error| error.to_string())?;
            if out.len() != 1 {
                return Err(format!("read returned {} cells", out.len()));
            }
            Ok(out[0] as u8)
        }

        fn write_port(&self, port: u16, value: u8) -> Result<(), String> {
            self.dev
                .execute("ioctl_pio_write", &[u64::from(port), u64::from(value)], 0)
                .map_err(|error| error.to_string())?;
            Ok(())
        }
    }

    pub fn diagnose() -> Result<String, String> {
        let module_dir = power_mode::hwbackend::default_module_directory();
        let blob = read_validated_module(&module_dir, LPC_ACPI_EC_MODULE)
            .map_err(|error| format!("pinned module unreadable: {error}"))?;
        let dev = PawnIoDevice::open().map_err(|error| error.to_string())?;
        dev.load_module(&blob).map_err(|error| error.to_string())?;
        let device = Device { dev };
        let mut out = Vec::new();

        // Phase 1: passive status observation, no writes at all.
        out.push("phase1_passive_status_samples:".to_owned());
        let mut samples = Vec::new();
        for _ in 0..20 {
            let value = device.read_port(0x66).map_err(|e| format!("status read: {e}"))?;
            samples.push(format!("{value:02X}"));
            std::thread::sleep(Duration::from_millis(5));
        }
        out.push(format!("  status x20 = {}", samples.join(" ")));

        // Phase 2: traced read transaction for EC offset 0x70 (documented
        // PECI CPU temperature mirror in the U300 firmware model).
        for attempt in 1..=2 {
            out.push(format!("phase2_transaction_attempt_{attempt}:"));
            let start = Instant::now();
            let deadline = Duration::from_millis(500);
            let mut trace: Vec<String> = Vec::new();
            let mut last_status: Option<u8> = None;
            let note = |trace: &mut Vec<String>, last: &mut Option<u8>, status: u8, stage: &str| {
                if *last != Some(status) {
                    trace.push(format!(
                        "    +{:>4.1?} status={status:02X} {stage}",
                        start.elapsed()
                    ));
                    *last = Some(status);
                }
            };

            let mut result = String::from("incomplete");
            // Wait for quiescent state.
            let mut quiescent = false;
            while start.elapsed() < deadline {
                let status = device.read_port(0x66).map_err(|e| format!("status: {e}"))?;
                note(&mut trace, &mut last_status, status, "pre-command");
                if status & 0x02 == 0 && status & 0x01 == 0 && status & 0x20 == 0 {
                    quiescent = true;
                    break;
                }
                std::thread::sleep(Duration::from_micros(250));
            }
            if !quiescent {
                result = "never-quiescent".to_owned();
            } else {
                trace.push(format!("    writing command 0x80 at {:?}", start.elapsed()));
                if let Err(error) = device.write_port(0x66, 0x80) {
                    result = format!("command-write-error {error}");
                } else {
                    // Wait for IBF clear then write address.
                    let mut wrote_addr = false;
                    while start.elapsed() < deadline {
                        let status = device.read_port(0x66).map_err(|e| format!("status: {e}"))?;
                        note(&mut trace, &mut last_status, status, "post-command");
                        if status & 0x02 == 0 {
                            trace.push(format!("    writing address 0x70 at {:?}", start.elapsed()));
                            if let Err(error) = device.write_port(0x62, 0x70) {
                                result = format!("address-write-error {error}");
                            }
                            wrote_addr = result.is_empty() || result == "incomplete";
                            break;
                        }
                        std::thread::sleep(Duration::from_micros(250));
                    }
                    if wrote_addr {
                        // Wait for OBF and read exactly our byte.
                        let mut done = false;
                        while start.elapsed() < deadline {
                            let status = device.read_port(0x66).map_err(|e| format!("status: {e}"))?;
                            note(&mut trace, &mut last_status, status, "awaiting-obf");
                            if status & 0x01 != 0 {
                                match device.read_port(0x62) {
                                    Ok(value) => {
                                        result = format!("SUCCESS value=0x{value:02X}");
                                    }
                                    Err(error) => result = format!("data-read-error {error}"),
                                }
                                done = true;
                                break;
                            }
                            std::thread::sleep(Duration::from_micros(250));
                        }
                        if !done && result == "incomplete" {
                            result = format!("timeout awaiting OBF after {:?}", start.elapsed());
                        }
                    } else if result == "incomplete" {
                        result = "timeout waiting IBF clear after command".to_owned();
                    }
                }
            }
            out.extend(trace);
            out.push(format!("  outcome: {result}"));
        }
        Ok(out.join("\n"))
    }
}

#[cfg(windows)]
fn main() {
    match imp::diagnose() {
        Ok(report) => println!("{report}"),
        Err(error) => {
            println!("diagnostic_error={error}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ec_diagnostic_probe is a Windows-only qualification tool");
    std::process::exit(1);
}
