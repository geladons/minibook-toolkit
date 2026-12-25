//! Elevated EC transaction diagnostic probe (read-only qualification).
//!
//! This probe explains, with raw port-level facts, why ACPI EC read
//! transactions time out or succeed on this machine. It performs no EC RAM
//! writes and no MSR writes: the only port writes are the standard read
//! transaction command/address bytes, which are the unavoidable documented
//! read path. The data port is never read unless the EC itself raises OBF
//! for our own transaction.
//!
//! Bisection matrix captured in one run, per whitelist register:
//!   A — inline transaction logic, no mutex
//!   B — inline transaction logic, Global\Access_EC held
//!   C — the exact ecproto state machine used by the broker, no mutex
//! Any disagreement between the rows localizes the broker failure precisely.

#[cfg(windows)]
mod imp {
    use minibook_toolkit::ecproto::{self, EcPortIo};
    use minibook_toolkit::pawnio::{LPC_ACPI_EC_MODULE, PawnIoDevice, read_validated_module};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::core::PCWSTR;

    const REGISTERS: [(u8, &str); 9] = [
        (0x4A, "pwm_period"),
        (0x4B, "fan_duty"),
        (0x4F, "fan_flags"),
        (0x70, "cpu_temp"),
        (0x76, "fan_speed_hi"),
        (0x77, "fan_speed_lo"),
        (0x93, "battery_pct"),
        (0xC0, "version_1"),
        (0xC1, "version_2"),
    ];

    pub struct Device {
        dev: PawnIoDevice,
    }

    impl Device {
        fn raw_read(&self, port: u16) -> Result<u8, String> {
            let out = self
                .dev
                .execute("ioctl_pio_read", &[u64::from(port)], 1)
                .map_err(|error| error.to_string())?;
            if out.len() != 1 {
                return Err(format!("read returned {} cells", out.len()));
            }
            Ok(out[0] as u8)
        }

        fn raw_write(&self, port: u16, value: u8) -> Result<(), String> {
            self.dev
                .execute("ioctl_pio_write", &[u64::from(port), u64::from(value)], 0)
                .map_err(|error| error.to_string())?;
            Ok(())
        }
    }

    struct Ports<'a> {
        device: &'a Device,
    }

    impl EcPortIo for Ports<'_> {
        fn read_port(&mut self, port: u16) -> Result<u8, String> {
            self.device.raw_read(port)
        }
        fn write_port(&mut self, port: u16, value: u8) -> Result<(), String> {
            self.device.raw_write(port, value)
        }
    }

    /// One inline ACPI EC read transaction with per-stage outcome detail.
    /// This is the same protocol shape as the state machine, open-coded so
    /// the trace shows exactly where the firmware stops cooperating.
    fn inline_read(device: &Device, register: u8) -> String {
        let start = Instant::now();
        let deadline = Duration::from_millis(500);
        // Quiescent wait.
        loop {
            if start.elapsed() >= deadline {
                return "timeout:never-quiescent".to_owned();
            }
            match device.raw_read(0x66) {
                Ok(status) => {
                    if status & 0x02 == 0 && status & 0x01 == 0 && status & 0x20 == 0 {
                        break;
                    }
                }
                Err(error) => return format!("io-error:{error}"),
            }
            std::thread::sleep(Duration::from_micros(250));
        }
        if let Err(error) = device.raw_write(0x66, 0x80) {
            return format!("command-write-error:{error}");
        }
        // Wait IBF clear, write address.
        loop {
            if start.elapsed() >= deadline {
                return "timeout:ibf-after-command".to_owned();
            }
            match device.raw_read(0x66) {
                Ok(status) => {
                    if status & 0x02 == 0 {
                        break;
                    }
                }
                Err(error) => return format!("io-error:{error}"),
            }
            std::thread::sleep(Duration::from_micros(250));
        }
        if let Err(error) = device.raw_write(0x62, register) {
            return format!("address-write-error:{error}");
        }
        // Wait OBF, read exactly our byte.
        loop {
            if start.elapsed() >= deadline {
                return "timeout:obf".to_owned();
            }
            match device.raw_read(0x66) {
                Ok(status) => {
                    if status & 0x01 != 0 {
                        return match device.raw_read(0x62) {
                            Ok(value) => format!("ok:0x{value:02X}"),
                            Err(error) => format!("data-read-error:{error}"),
                        };
                    }
                }
                Err(error) => return format!("io-error:{error}"),
            }
            std::thread::sleep(Duration::from_micros(250));
        }
    }

    struct MutexGuard(HANDLE);

    impl MutexGuard {
        fn acquire_global_access_ec() -> Result<Option<Self>, String> {
            let wide: Vec<u16> = r"Global\Access_EC"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let handle = unsafe {
                CreateMutexW(
                    None,
                    false,
                    PCWSTR::from_raw(wide.as_ptr()),
                )
                .map_err(|error| format!("CreateMutexW: {error}"))?
            };
            let wait = unsafe { WaitForSingleObject(handle, 500) };
            if wait == WAIT_OBJECT_0 {
                Ok(Some(Self(handle)))
            } else {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(format!("mutex wait result 0x{:X}", wait.0))
            }
        }
    }

    impl Drop for MutexGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn diagnose() -> Result<String, String> {
        let module_dir = minibook_toolkit::hwbackend::default_module_directory();
        let blob = read_validated_module(&module_dir, LPC_ACPI_EC_MODULE)
            .map_err(|error| format!("pinned module unreadable: {error}"))?;
        let dev = PawnIoDevice::open().map_err(|error| error.to_string())?;
        dev.load_module(&blob).map_err(|error| error.to_string())?;
        let device = Device { dev };
        let mut out = Vec::new();

        // Passive status baseline.
        // Section E0: cold-start characterization. MUST run before every
        // other transaction: the round-1 live evidence showed the first EC
        // transaction after module load timing out while later ones succeed,
        // and this measurement pinpoints exactly when the EC starts
        // responding after a cold open. Single-shot inline reads (one
        // transaction each, no retries) at 200 ms spacing; the offset is
        // relative to the first attempt. Status-port reads do not engage
        // the EC command state machine, but even they are deferred until
        // after this section so the measurement is perfectly cold.
        let cold_start = Instant::now();
        for attempt in 1..=10 {
            let offset = cold_start.elapsed().as_millis();
            let result = inline_read(&device, 0x4A);
            out.push(format!(
                "E0_coldstart attempt={attempt} offset_ms={offset} result={result}"
            ));
            if result.starts_with("ok:") && attempt >= 2 {
                // Once responding, two consecutive successes are enough
                // evidence of recovery; remaining attempts would be noise.
                let confirm = inline_read(&device, 0x4A);
                out.push(format!(
                    "E0_coldstart confirm offset_ms={} result={confirm}",
                    cold_start.elapsed().as_millis()
                ));
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        let mut samples = Vec::new();
        for _ in 0..20 {
            let value = device.raw_read(0x66).map_err(|e| format!("status read: {e}"))?;
            samples.push(format!("{value:02X}"));
            std::thread::sleep(Duration::from_millis(5));
        }
        out.push(format!("passive_status_x20={}", samples.join(" ")));

        // Matrix A: inline, no mutex, per register.
        for (register, name) in REGISTERS {
            let result = inline_read(&device, register);
            out.push(format!("A_inline_nomutex reg=0x{register:02X} ({name}): {result}"));
        }

        // Matrix B: inline, mutex held, per register.
        match MutexGuard::acquire_global_access_ec() {
            Ok(Some(_guard)) => {
                for (register, name) in REGISTERS {
                    let result = inline_read(&device, register);
                    out.push(format!("B_inline_mutex reg=0x{register:02X} ({name}): {result}"));
                }
            }
            Ok(None) => out.push("B_inline_mutex: mutex not acquired".to_owned()),
            Err(error) => out.push(format!("B_inline_mutex: mutex error {error}")),
        }

        // Matrix C: exact broker state machine, no mutex.
        for (register, name) in REGISTERS {
            let mut ports = Ports { device: &device };
            let result = match ecproto::ec_read_byte(&mut ports, register) {
                Ok(value) => format!("ok:0x{value:02X}"),
                Err(error) => format!("{error}"),
            };
            out.push(format!("C_ecproto_nomutex reg=0x{register:02X} ({name}): {result}"));
        }

        // Matrix D: exact broker state machine, mutex held.
        match MutexGuard::acquire_global_access_ec() {
            Ok(Some(_guard)) => {
                for (register, name) in REGISTERS {
                    let mut ports = Ports { device: &device };
                    let result = match ecproto::ec_read_byte(&mut ports, register) {
                        Ok(value) => format!("ok:0x{value:02X}"),
                        Err(error) => format!("{error}"),
                    };
                    out.push(format!("D_ecproto_mutex reg=0x{register:02X} ({name}): {result}"));
                }
            }
            Ok(None) => out.push("D_ecproto_mutex: mutex not acquired".to_owned()),
            Err(error) => out.push(format!("D_ecproto_mutex: mutex error {error}")),
        }

        // Section E2: transaction-reliability characterization. Round-2
        // evidence showed the service-path reads failing intermittently even
        // with the cooperative mutex held, while inline bursts mostly
        // succeed. This experiment discriminates the two candidate
        // mechanisms - byte theft by a racing ACPI driver versus a genuinely
        // slow EC - because they demand opposite fixes (faster response
        // pickup versus longer timeouts):
        //
        //   * 15 single-shot transactions per representative register,
        //     each timed in microseconds: the success-latency distribution
        //     shows whether healthy responses are microseconds or tens of
        //     milliseconds.
        //   * POST-TIMEOUT WATCH: after each timed-out transaction the
        //     status port is watched for another 1000 ms WITHOUT issuing
        //     anything. If OBF raises late, the EC was merely slow. If OBF
        //     never raises, the response byte was consumed by someone else
        //     or the command never executed - theft/race, not slowness.
        //   * A passive-noise baseline: OBF/SCI raises observed while we
        //     touch nothing, measuring the background event rate our
        //     transactions race against.
        for (register, name) in [(0x4B_u8, "fan_duty"), (0x70_u8, "cpu_temp")] {
            let mut success_us: Vec<u128> = Vec::new();
            let mut failures: Vec<String> = Vec::new();
            let mut watched = 0_usize;
            for _ in 0..15 {
                let started = Instant::now();
                let result = inline_read(&device, register);
                let elapsed = started.elapsed().as_micros();
                if result.starts_with("ok:") {
                    success_us.push(elapsed);
                } else {
                    failures.push(format!("{result}@{elapsed}us"));
                    if result.contains("timeout") && watched < 3 {
                        watched += 1;
                        // Post-timeout watch: observe, never issue.
                        let watch_start = Instant::now();
                        let mut late = String::from("no-late-obf");
                        while watch_start.elapsed() < Duration::from_millis(1000) {
                            if let Ok(status) = device.raw_read(0x66) {
                                if status & 0x01 != 0 {
                                    late = format!(
                                        "LATE-OBF at +{}ms",
                                        watch_start.elapsed().as_millis()
                                    );
                                    break;
                                }
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        out.push(format!(
                            "E2_posttimeout reg=0x{register:02X} watch={late}"
                        ));
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let latency = if success_us.is_empty() {
                "none".to_owned()
            } else {
                let mut sorted = success_us.clone();
                sorted.sort();
                format!(
                    "min={}us med={}us max={}us n={}",
                    sorted[0],
                    sorted[sorted.len() / 2],
                    sorted[sorted.len() - 1],
                    sorted.len()
                )
            };
            out.push(format!(
                "E2_stats reg=0x{register:02X} ({name}): success[{latency}] failures={} [{}]",
                failures.len(),
                failures.join(" ")
            ));
        }

        // Passive noise baseline: 2 seconds of pure status observation.
        let noise_start = Instant::now();
        let mut obf_events = 0_u32;
        let mut sci_events = 0_u32;
        let mut last_status = 0_u8;
        while noise_start.elapsed() < Duration::from_millis(2000) {
            if let Ok(status) = device.raw_read(0x66) {
                if status & 0x01 != 0 && last_status & 0x01 == 0 {
                    obf_events += 1;
                }
                if status & 0x20 != 0 && last_status & 0x20 == 0 {
                    sci_events += 1;
                }
                last_status = status;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        out.push(format!(
            "E2_passive_noise obf_raises={obf_events} sci_raises={sci_events} in 2000ms"
        ));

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
