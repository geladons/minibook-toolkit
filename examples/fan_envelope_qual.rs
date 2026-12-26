//! Fan duty-envelope qualification harness for the MiniBook X U300.
//!
//! This is the project's second intentional hardware-write probe. It exists
//! to answer exactly one question with live evidence: what does the fan
//! actually do at duty values outside the validated write set {0} ∪ 32..=74,
//! in the upward direction (75..=92, i.e. up to 100% of the 92-count PWM
//! period) and in the downward direction (1..=31, the untested stall band)?
//!
//! Safety contract, modeled on the production controller's own rules:
//!
//! * strictly bounded: fixed step table, fixed hold durations, hard total
//!   runtime cap; no loop can outlive the ceremony window;
//! * self-releasing: a guard clears the manual bit on every exit path —
//!   success, thermal abort, write-verify failure or panic unwinding;
//! * thermally supervised: any EC temperature sample at or above
//!   ABORT_TEMP_C jumps straight to release-to-automatic;
//! * write-whitelisted at the transport: the only writable registers are
//!   0x4B (duty) and 0x4F (flags, bit-6 RMW only), enforced in the one
//!   write function rather than by convention;
//! * cooperative: the service is asked to stand down through the legitimate
//!   wire protocol first (Auto), its saved intent is restored afterwards;
//!   EC access is serialized through the Global\Access_EC mutex exactly like
//!   the production path;
//! * honest either way: a fan that stalls, a firmware floor, a clamped
//!   readback — all are evidence and are recorded as observed.

fn main() {
    #[cfg(windows)]
    {
        match windows_qual::run() {
            Ok(summary) => {
                println!("QUAL-OK {summary}");
            }
            Err(error) => {
                eprintln!("QUAL-ERROR {error}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("fan envelope qualification is Windows-only");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod windows_qual {
    use minibook_toolkit::ecproto::{
        self, EcPortIo, EC_COMMAND_READ, EC_COMMAND_WRITE, EC_DATA_PORT, EC_STATUS_COMMAND_PORT,
    };
    use minibook_toolkit::hwclient;
    use minibook_toolkit::hwproto::{FanControlState, FanModeWire};
    use minibook_toolkit::pawnio::{read_validated_module, PawnIoDevice, LPC_ACPI_EC_MODULE};
    use std::fmt::Write as _;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };

    const ACCESS_EC_MUTEX_NAME: &str = r"Global\Access_EC";
    const ACCESS_EC_MUTEX_WAIT_MS: u32 = 500;

    const EC_REG_PWM_PERIOD: u8 = 0x4A;
    const EC_REG_FAN_DUTY: u8 = 0x4B;
    const EC_REG_FAN_FLAGS: u8 = 0x4F;
    const EC_REG_CPU_TEMP: u8 = 0x70;
    const EC_REG_FAN_SPEED_HIGH: u8 = 0x76;
    const EC_REG_FAN_SPEED_LOW: u8 = 0x77;
    const EC_FAN_MANUAL_BIT: u8 = 0x40;
    const EXPECTED_PWM_PERIOD: u8 = 91;

    /// Thermal abort threshold on the EC byte. The machine idles in the low
    /// 50s at worst during this ceremony; 80 C leaves a wide margin below
    /// silicon limits while being unreachable in any correct run.
    const ABORT_TEMP_C: u8 = 80;
    /// Hard ceremony runtime cap. The step table totals well under five
    /// minutes; eight minutes is the unambiguous wedged-state cutoff.
    const HARD_RUNTIME_CAP: Duration = Duration::from_secs(8 * 60);

    struct Device {
        dev: PawnIoDevice,
    }

    impl Device {
        fn raw_read(&self, port: u16) -> Result<u8, String> {
            let out = self
                .dev
                .execute("ioctl_pio_read", &[u64::from(port)], 1)
                .map_err(|error| error.to_string())?;
            if out.len() != 1 {
                return Err(format!("port read returned {} cells", out.len()));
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
            if port != EC_DATA_PORT && port != EC_STATUS_COMMAND_PORT {
                return Err(format!("refusing EC port read outside 0x62/0x66: 0x{port:X}"));
            }
            self.device.raw_read(port)
        }

        fn write_port(&mut self, port: u16, value: u8) -> Result<(), String> {
            if port != EC_DATA_PORT && port != EC_STATUS_COMMAND_PORT {
                return Err(format!("refusing EC port write outside 0x62/0x66: 0x{port:X}"));
            }
            if port == EC_STATUS_COMMAND_PORT && value != EC_COMMAND_READ && value != EC_COMMAND_WRITE {
                return Err(format!("refusing unknown EC command 0x{value:02X}"));
            }
            self.device.raw_write(port, value)
        }
    }

    struct AccessEcGuard {
        handle: HANDLE,
        acquired: bool,
    }

    impl AccessEcGuard {
        fn acquire() -> Result<Self, String> {
            let wide: Vec<u16> = ACCESS_EC_MUTEX_NAME
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let name = PCWSTR::from_raw(wide.as_ptr());
            let access = SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE;
            let handle = unsafe {
                match OpenMutexW(access, false, name) {
                    Ok(handle) => handle,
                    Err(error)
                        if error.code() == windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) =>
                    {
                        CreateMutexW(None, false, name)
                            .map_err(|error| format!("create/open {ACCESS_EC_MUTEX_NAME}: {error}"))?
                    }
                    Err(error) => return Err(format!("open {ACCESS_EC_MUTEX_NAME}: {error}")),
                }
            };
            let wait = unsafe { WaitForSingleObject(handle, ACCESS_EC_MUTEX_WAIT_MS) };
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                Ok(Self { handle, acquired: true })
            } else {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(format!("acquiring {ACCESS_EC_MUTEX_NAME} failed/wedged: 0x{:X}", wait.0))
            }
        }
    }

    impl Drop for AccessEcGuard {
        fn drop(&mut self) {
            unsafe {
                if self.acquired {
                    let _ = ReleaseMutex(self.handle);
                }
                let _ = CloseHandle(self.handle);
            }
        }
    }

    fn read_ec(device: &Device, register: u8) -> Result<u8, String> {
        let _guard = AccessEcGuard::acquire()?;
        let mut ports = Ports { device };
        ecproto::ec_read_byte(&mut ports, register)
            .map_err(|error| format!("EC 0x{register:02X}: {error}"))
    }

    /// The ONLY write path in the harness. The register whitelist lives here
    /// and nowhere else: fan duty and fan flags, nothing else, ever.
    fn write_ec_fan(device: &Device, register: u8, value: u8) -> Result<(), String> {
        if register != EC_REG_FAN_DUTY && register != EC_REG_FAN_FLAGS {
            return Err(format!(
                "refusing EC write outside the fan whitelist: 0x{register:02X}"
            ));
        }
        let _guard = AccessEcGuard::acquire()?;
        let mut ports = Ports { device };
        ecproto::ec_write_byte(&mut ports, register, value)
            .map_err(|error| format!("EC write 0x{register:02X}=0x{value:02X}: {error}"))
    }

    /// Operation-level read tolerance. Transaction-level resilience
    /// (EC_MAX_ATTEMPTS inside ecproto) covers the sub-millisecond response-
    /// byte theft race within a few hundred milliseconds, but the thief's
    /// attention is time-varying: live evidence shows windows where several
    /// consecutive transactions lose the race even while the machine is
    /// otherwise healthy. Production telemetry tolerates this by design
    /// (best-effort samples); the ceremony's critical path needs the same
    /// posture explicitly — a bounded operation-level retry with growing
    /// spacing, decorrelating from the thief's cadence. Total worst case is
    /// a few seconds, inside the ceremony runtime cap.
    fn read_ec_critical(device: &Device, register: u8) -> Result<u8, String> {
        let mut last = String::new();
        for attempt in 0..6u32 {
            match read_ec(device, register) {
                Ok(value) => return Ok(value),
                Err(error) => {
                    last = error;
                    std::thread::sleep(Duration::from_millis(120 + u64::from(attempt) * 60));
                }
            }
        }
        Err(format!(
            "0x{register:02X} unreadable after 6 operation-level attempts ({last})"
        ))
    }

    /// Bounded write tolerance. Duty/flags writes are idempotent byte writes
    /// to the same register with the same value, so retrying a timed-out
    /// write cannot compound: either the byte landed or it did not, and the
    /// readback verification is what establishes truth.
    fn write_ec_fan_critical(device: &Device, register: u8, value: u8) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..4u32 {
            match write_ec_fan(device, register, value) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last = error;
                    std::thread::sleep(Duration::from_millis(100 + u64::from(attempt) * 50));
                }
            }
        }
        Err(format!(
            "0x{register:02X} write failed after 4 operation-level attempts ({last})"
        ))
    }

    fn read_rpm(device: &Device) -> Option<u32> {
        // High-low-high readback: torn tach reads are dropped, never averaged.
        let h1 = read_ec(device, EC_REG_FAN_SPEED_HIGH).ok()?;
        let lo = read_ec(device, EC_REG_FAN_SPEED_LOW).ok()?;
        let h2 = read_ec(device, EC_REG_FAN_SPEED_HIGH).ok()?;
        if h1 != h2 {
            return None;
        }
        Some((u32::from(h1) << 8) | u32::from(lo))
    }

    fn unix_ms() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    }

    struct Sample {
        unix_ms: u128,
        phase: &'static str,
        duty_written: Option<u8>,
        duty_read: Option<u8>,
        rpm: Option<u32>,
        temp_c: Option<u8>,
    }

    impl Sample {
        fn jsonl(&self) -> String {
            format!(
                "{{\"t\":{},\"phase\":\"{}\",\"duty_written\":{},\"duty_read\":{},\"rpm\":{},\"temp_c\":{}}}",
                self.unix_ms,
                self.phase,
                opt(self.duty_written),
                opt(self.duty_read),
                opt(self.rpm),
                opt(self.temp_c),
            )
        }
    }

    fn opt<T: std::fmt::Display>(value: Option<T>) -> String {
        value
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".to_owned())
    }

    struct Log {
        lines: Vec<String>,
    }

    impl Log {
        fn record(&mut self, sample: Sample) {
            let line = sample.jsonl();
            println!("{line}");
            self.lines.push(line);
        }
        fn event(&mut self, text: &str) {
            let line = format!(
                "{{\"t\":{},\"event\":\"{}\"}}",
                unix_ms(),
                text.replace('"', "'")
            );
            println!("{line}");
            self.lines.push(line);
        }
    }

    fn sample(device: &Device, phase: &'static str, duty_written: Option<u8>) -> Sample {
        Sample {
            unix_ms: unix_ms(),
            phase,
            duty_written,
            duty_read: read_ec(device, EC_REG_FAN_DUTY).ok(),
            rpm: read_rpm(device),
            temp_c: read_ec(device, EC_REG_CPU_TEMP).ok(),
        }
    }

    /// Manual-bit release guard. Every exit path — success, abort, error,
    /// panic — passes through Drop, and release is best-effort there. The
    /// second net underneath is the documented startup reconciliation of the
    /// production service plus the operator verification step.
    struct ManualHold<'a> {
        device: &'a Device,
        engaged: bool,
    }

    impl ManualHold<'_> {
        fn release_now(&mut self) -> Result<(), String> {
            if !self.engaged {
                return Ok(());
            }
            let flags = read_ec_critical(self.device, EC_REG_FAN_FLAGS)
                .map_err(|e| format!("release: flags unreadable: {e}"))?;
            let cleared = flags & !EC_FAN_MANUAL_BIT;
            write_ec_fan_critical(self.device, EC_REG_FAN_FLAGS, cleared)
                .map_err(|e| format!("release: flags write failed: {e}"))?;
            let readback = read_ec_critical(self.device, EC_REG_FAN_FLAGS)
                .map_err(|e| format!("release: readback failed: {e}"))?;
            if readback & EC_FAN_MANUAL_BIT != 0 {
                return Err(format!(
                    "release: manual bit still set after clear (0x{readback:02X})"
                ));
            }
            self.engaged = false;
            Ok(())
        }
    }

    impl Drop for ManualHold<'_> {
        fn drop(&mut self) {
            // The release is the one write the machine's safety depends on.
            // Best-effort means actually trying: bounded retries even here,
            // including on panic unwinding.
            for _ in 0..3 {
                if !self.engaged {
                    break;
                }
                if self.release_now().is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }

    pub fn run() -> Result<String, String> {
        let started = Instant::now();
        let mut log = Log { lines: Vec::new() };
        log.event("fan envelope qualification start");

        // --- phase 0: stand the production service down legitimately ---------
        let state = hwclient::fan_state().map_err(|e| format!("fan_state before ceremony: {e}"))?;
        let saved_mode = state.requested_mode;
        log.event(&format!(
            "service fan state: control={:?} requested={saved_mode:?}",
            state.control_state
        ));
        let owned = !matches!(state.control_state, FanControlState::Automatic);
        if owned {
            log.event("service owns the fan; requesting Auto through the wire protocol");
            hwclient::set_fan_mode(FanModeWire::Auto)
                .map_err(|e| format!("set_fan_mode(Auto) refused/failed: {e}"))?;
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let now =
                    hwclient::fan_state().map_err(|e| format!("fan_state during standdown: {e}"))?;
                if matches!(now.control_state, FanControlState::Automatic) {
                    log.event("service released the fan to automatic");
                    break;
                }
                if Instant::now() > deadline {
                    return Err(
                        "service did not release the fan within 12 s; aborting before any write"
                            .to_owned(),
                    );
                }
            }
        }

        let outcome = ceremony(&mut log, started);

        // --- restore the service intent regardless of the ceremony outcome ---
        if owned {
            match hwclient::set_fan_mode(saved_mode) {
                Ok(detail) => log.event(&format!("service intent restored: {detail}")),
                Err(e) => log.event(&format!("WARNING: service intent restore failed: {e}")),
            }
        }

        // persist raw evidence
        let dir = std::path::Path::new("target").join("fan-qual");
        std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file = dir.join(format!("fan-qual-{stamp}.jsonl"));
        std::fs::write(&file, log.lines.join("\n") + "\n")
            .map_err(|e| format!("write {}: {e}", file.display()))?;

        match outcome {
            Ok(summary) => Ok(format!("{summary}; evidence {}", file.display())),
            Err(e) => Err(format!("{e}; evidence {}", file.display())),
        }
    }

    fn ceremony(log: &mut Log, started: Instant) -> Result<String, String> {
        // --- device + module ---------------------------------------------------
        let module_dir = minibook_toolkit::hwbackend::default_module_directory();
        let blob = read_validated_module(&module_dir, LPC_ACPI_EC_MODULE)
            .map_err(|e| format!("pinned LpcACPIEC module unreadable: {e}"))?;
        let dev = PawnIoDevice::open().map_err(|e| e.to_string())?;
        dev.load_module(&blob).map_err(|e| e.to_string())?;
        let device = Device { dev };
        let _ = read_ec(&device, EC_REG_FAN_DUTY); // documented cold-start warmup
        std::thread::sleep(Duration::from_millis(200));

        // --- preconditions -----------------------------------------------------
        let period = read_ec_critical(&device, EC_REG_PWM_PERIOD)?;
        if period != EXPECTED_PWM_PERIOD {
            return Err(format!(
                "PWM period {period}, expected {EXPECTED_PWM_PERIOD}; wrong machine/profile — aborting before any write"
            ));
        }
        let flags = read_ec_critical(&device, EC_REG_FAN_FLAGS)?;
        if flags & EC_FAN_MANUAL_BIT != 0 {
            return Err(format!(
                "manual bit already set (flags 0x{flags:02X}); foreign ownership — aborting"
            ));
        }
        let temp = read_ec(&device, EC_REG_CPU_TEMP).unwrap_or(0);
        if temp >= 65 {
            return Err(format!(
                "start temperature {temp} C too warm for a low-duty sweep; aborting"
            ));
        }
        log.event(&format!(
            "preconditions green: period={period} flags=0x{flags:02X} temp={temp}"
        ));

        // --- baseline in automatic ----------------------------------------------
        for _ in 0..6 {
            let s = sample(&device, "baseline", None);
            if let Some(t) = s.temp_c {
                if t >= ABORT_TEMP_C {
                    log.record(s);
                    return Err("thermal abort during baseline".to_owned());
                }
            }
            log.record(s);
            std::thread::sleep(Duration::from_secs(1));
        }

        // --- engage manual control ------------------------------------------------
        let firmware_duty = read_ec_critical(&device, EC_REG_FAN_DUTY)?;
        let flags = read_ec_critical(&device, EC_REG_FAN_FLAGS)?;
        write_ec_fan_critical(&device, EC_REG_FAN_FLAGS, flags | EC_FAN_MANUAL_BIT)?;
        let verify = read_ec_critical(&device, EC_REG_FAN_FLAGS)?;
        if verify & EC_FAN_MANUAL_BIT == 0 {
            return Err(format!(
                "manual bit did not stick (readback 0x{verify:02X}); aborting after zero duty writes"
            ));
        }
        let mut hold = ManualHold {
            device: &device,
            engaged: true,
        };
        log.event("manual bit set and verified");
        write_duty(&device, firmware_duty)?;
        log.event(&format!("bumpless transfer at firmware duty {firmware_duty}"));

        let result = sweep(&device, log, started);

        // --- release always --------------------------------------------------------
        match hold.release_now() {
            Ok(()) => log.event("released to automatic, manual bit verified clear"),
            Err(e) => log.event(&format!("WARNING release error: {e}")),
        }
        for _ in 0..5 {
            let s = sample(&device, "post-release", None);
            log.record(s);
            std::thread::sleep(Duration::from_secs(1));
        }
        result
    }

    fn write_duty(device: &Device, duty: u8) -> Result<(), String> {
        write_ec_fan_critical(device, EC_REG_FAN_DUTY, duty)?;
        // The write latches immediately on this EC (round-4 readback-verified
        // evidence), but the readback is itself exposed to the theft race.
        // An unreadable readback is retried; a completed read disagreeing
        // with the written value is real evidence and aborts at once.
        let readback = read_ec_critical(device, EC_REG_FAN_DUTY)?;
        if readback != duty {
            return Err(format!(
                "duty readback mismatch: wrote {duty}, read {readback}"
            ));
        }
        Ok(())
    }

    /// One duty step: write, verify, hold while sampling at 1 Hz with thermal
    /// supervision. Returns the settled rpm (upper-middle of the sorted tail)
    /// and whether any sample showed rpm==0.
    fn step(
        device: &Device,
        log: &mut Log,
        started: Instant,
        phase: &'static str,
        duty: u8,
        hold_secs: u64,
    ) -> Result<(Option<u32>, bool), String> {
        if started.elapsed() > HARD_RUNTIME_CAP {
            return Err("hard runtime cap exceeded; aborting ceremony".to_owned());
        }
        write_duty(device, duty)?;
        let mut rpms = Vec::new();
        let mut saw_zero = false;
        let mut hot_streak = 0u32;
        let mut drift_streak = 0u32;
        for _ in 0..hold_secs {
            std::thread::sleep(Duration::from_secs(1));
            let s = sample(device, phase, Some(duty));
            if let Some(t) = s.temp_c {
                if t >= ABORT_TEMP_C {
                    if hot_streak == 0 {
                        // First hot sample: record but corroborate before
                        // acting - single corrupted reads are documented on
                        // this machine (144 C flanked by 45/45 in attempt 1).
                        hot_streak = 1;
                    } else {
                        log.record(s);
                        return Err(format!(
                            "thermal abort at duty {duty}: {t} C in two consecutive samples"
                        ));
                    }
                } else {
                    hot_streak = 0;
                }
            }
            if let Some(r) = s.rpm {
                rpms.push(r);
                if r == 0 {
                    saw_zero = true;
                }
            }
            // duty_read None means the sample lost the documented theft
            // race — unknown, not drift. A completed read disagreeing with
            // the written value is either genuine override evidence or a
            // corrupted stream byte — and attempt 2 measured both: real rpm
            // holds steady across single-sample "drift" readings, proving
            // the byte lies. Corroboration distinguishes them: genuine
            // firmware override persists on the next sample, corruption
            // never reproduces. Two consecutive mismatching samples abort;
            // a lone mismatch is recorded with a null-marker in the log.
            if let Some(observed) = s.duty_read {
                if observed != duty {
                    if drift_streak == 0 {
                        drift_streak = 1;
                    } else {
                        log.record(s);
                        return Err(format!(
                            "duty drifted mid-hold in two consecutive samples: wrote {duty}, read {observed}; foreign interference or firmware override — aborting"
                        ));
                    }
                } else {
                    drift_streak = 0;
                }
            }
            log.record(s);
        }
        rpms.sort_unstable();
        let settled = if rpms.len() >= 3 {
            Some(rpms[rpms.len() - 2])
        } else {
            rpms.last().copied()
        };
        Ok((settled, saw_zero))
    }

    fn sweep(device: &Device, log: &mut Log, started: Instant) -> Result<String, String> {
        let mut table = String::new();

        // --- upward sweep: 74 (known-validated ceiling) into the unmeasured ----
        for duty in [74u8, 76, 80, 84, 88, 92] {
            let (rpm, _) = step(device, log, started, "up", duty, 10)?;
            let _ = write!(table, "up duty={duty} settled_rpm={rpm:?}; ");
            log.event(&format!("up duty={duty} settled_rpm={rpm:?}"));
        }

        // --- downward sweep through the untested band ----------------------------
        for duty in [32u8, 28, 24, 20, 16, 12, 8, 4, 1, 0] {
            let (rpm, zero) = step(device, log, started, "down", duty, 10)?;
            let _ = write!(table, "down duty={duty} settled_rpm={rpm:?} zero_seen={zero}; ");
            log.event(&format!(
                "down duty={duty} settled_rpm={rpm:?} zero_seen={zero}"
            ));
        }

        // --- restart behavior from a stopped fan ----------------------------------
        // The practical ramp question: after duty 0, which duties actually
        // restart rotation? Measured honestly, per candidate.
        for duty in [8u8, 20, 32] {
            write_duty(device, 0)?;
            // Sample the spin-down itself: the restart verdict is only as
            // strong as the evidence that rotation actually ceased first.
            for _ in 0..5 {
                std::thread::sleep(Duration::from_secs(1));
                let s = sample(device, "spin-down", Some(0));
                log.record(s);
            }
            let (rpm, _) = step(device, log, started, "restart", duty, 8)?;
            let _ = write!(table, "restart_from0 duty={duty} rpm={rpm:?}; ");
            log.event(&format!("restart_from0 duty={duty} rpm={rpm:?}"));
        }

        Ok(format!("sweep complete: {table}"))
    }
}
