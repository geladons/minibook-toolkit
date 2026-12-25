//! Read-only 256-byte ACPI EC window capture and offline diff tool.
//!
//! Safety contract of the capture mode:
//!
//! * no EC RAM write command is ever emitted;
//! * the only port writes are the architecturally required bytes of the
//!   standard ACPI read transaction: command 0x80 to port 0x66, then the
//!   register offset to port 0x62;
//! * ports are limited to 0x62/0x66 and the status/command port value is
//!   further limited to the READ command;
//! * no I2EC/PNPCFG access, no SMBus access, no charger writes, no suspend or
//!   power-state action;
//! * the cooperative `Global\Access_EC` mutex is held per transaction, as in
//!   the production read path.
//!
//! The diff mode is offline and works cross-platform.

use minibook_toolkit::ecrecon;
use std::path::PathBuf;

const DEFAULT_ROUNDS: usize = 3;
const DEFAULT_DELAY_MS: u64 = 2;

enum Command {
    Capture {
        label: String,
        output: PathBuf,
        rounds: usize,
        delay_ms: u64,
        force: bool,
    },
    Diff {
        inputs: Vec<PathBuf>,
        output: Option<PathBuf>,
    },
    Help,
}

fn usage() -> &'static str {
    concat!(
        "ec_charge_recon — read-only EC charge-control reconnaissance\n",
        "\n",
        "USAGE\n",
        "  ec_charge_recon capture --label LABEL --output FILE [--rounds N] [--delay-ms N] [--force]\n",
        "  ec_charge_recon diff [--output REPORT.md] CAPTURE.json CAPTURE.json [CAPTURE.json ...]\n",
        "\n",
        "CAPTURE SAFETY\n",
        "  Capture is strictly read-only at the EC RAM level. The only port writes are\n",
        "  the standard ACPI read transaction command/address bytes. No write command,\n",
        "  I2EC indexing, SMBus transaction, charger access or power transition is used.\n",
        "\n",
        "RECOMMENDED EXPERIMENT\n",
        "  Capture battery → charging → battery again, three rounds per state, then run:\n",
        "  ec_charge_recon diff battery-before.json charging.json battery-after.json\n"
    )
}

fn parse_u64(flag: &str, value: Option<&String>) -> Result<u64, String> {
    let value = value.ok_or_else(|| format!("{flag} requires a value"))?;
    value
        .parse::<u64>()
        .map_err(|_| format!("{flag} expects an unsigned integer, got {value:?}"))
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "capture" => {
            let mut label = None;
            let mut output = None;
            let mut rounds = DEFAULT_ROUNDS as u64;
            let mut delay_ms = DEFAULT_DELAY_MS;
            let mut force = false;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--label" => {
                        label = Some(
                            args.get(index + 1)
                                .cloned()
                                .ok_or("--label requires a value")?,
                        );
                        index += 2;
                    }
                    "--output" => {
                        output = Some(PathBuf::from(
                            args.get(index + 1).ok_or("--output requires a value")?,
                        ));
                        index += 2;
                    }
                    "--rounds" => {
                        rounds = parse_u64("--rounds", args.get(index + 1))?;
                        index += 2;
                    }
                    "--delay-ms" => {
                        delay_ms = parse_u64("--delay-ms", args.get(index + 1))?;
                        index += 2;
                    }
                    "--force" => {
                        force = true;
                        index += 1;
                    }
                    unknown => return Err(format!("unknown capture argument {unknown:?}")),
                }
            }
            let label = label.ok_or("capture requires --label")?;
            if label.trim().is_empty()
                || label.chars().count() > 80
                || label.chars().any(char::is_control)
            {
                return Err("capture label must be 1-80 non-control characters".to_owned());
            }
            if rounds == 0 || rounds as usize > ecrecon::MAX_CAPTURE_ROUNDS {
                return Err(format!(
                    "--rounds must be 1..={}",
                    ecrecon::MAX_CAPTURE_ROUNDS
                ));
            }
            if delay_ms > 50 {
                return Err("--delay-ms is bounded to 0..=50 for this diagnostic".to_owned());
            }
            Ok(Command::Capture {
                label,
                output: output.ok_or("capture requires --output")?,
                rounds: rounds as usize,
                delay_ms,
                force,
            })
        }
        "diff" => {
            let mut inputs = Vec::new();
            let mut output = None;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--output" => {
                        output = Some(PathBuf::from(
                            args.get(index + 1).ok_or("--output requires a value")?,
                        ));
                        index += 2;
                    }
                    "-h" | "--help" => return Ok(Command::Help),
                    unknown if unknown.starts_with('-') => {
                        return Err(format!("unknown diff argument {unknown:?}"));
                    }
                    path => {
                        inputs.push(PathBuf::from(path));
                        index += 1;
                    }
                }
            }
            if inputs.len() < 2 {
                return Err("diff requires at least two capture JSON paths".to_owned());
            }
            Ok(Command::Diff { inputs, output })
        }
        unknown => Err(format!("unknown command {unknown:?}; use --help")),
    }
}

#[cfg(windows)]
mod windows_capture {
    use minibook_toolkit::ecproto::{
        self, EcPortIo, EC_COMMAND_READ, EC_DATA_PORT, EC_STATUS_COMMAND_PORT,
    };
    use minibook_toolkit::ecrecon::{
        self, EcByteError, EcRound, PowerContext, SnapshotFile, EC_SPACE_SIZE, SNAPSHOT_SCHEMA,
    };
    use minibook_toolkit::pawnio::{read_validated_module, PawnIoDevice, LPC_ACPI_EC_MODULE};
    use std::path::Path;
    use std::time::{Duration, Instant};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::System::Threading::{
        CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };

    const ACCESS_EC_MUTEX_NAME: &str = r"Global\Access_EC";
    const ACCESS_EC_MUTEX_WAIT_MS: u32 = 500;
    const ROUND_PAUSE_MS: u64 = 250;
    /// A completely wedged EC transaction path otherwise costs up to three
    /// 500 ms deadlines per byte, which would turn a systemic failure into a
    /// twenty-minute three-round scan. Occasional byte failures are evidence;
    /// a long uninterrupted failure run means the transport itself is down.
    const MAX_CONSECUTIVE_BYTE_ERRORS: usize = 16;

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
                return Err(format!(
                    "refusing EC port read outside 0x62/0x66: 0x{port:X}"
                ));
            }
            self.device.raw_read(port)
        }

        fn write_port(&mut self, port: u16, value: u8) -> Result<(), String> {
            if port == EC_STATUS_COMMAND_PORT && value != EC_COMMAND_READ {
                return Err(format!(
                    "refusing non-read EC command 0x{value:02X}; capture mode is read-only"
                ));
            }
            if port != EC_DATA_PORT && port != EC_STATUS_COMMAND_PORT {
                return Err(format!(
                    "refusing EC port write outside 0x62/0x66: 0x{port:X}"
                ));
            }
            // The data-port byte is still not an EC RAM write: in command 0x80
            // it is the offset being read. Command 0x81 is unreachable here
            // because the status/command guard above rejects it.
            self.device.raw_write(port, value)
        }
    }

    struct AccessEcGuard {
        handle: HANDLE,
        acquired: bool,
        abandoned: bool,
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
                        if error.code()
                            == windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) =>
                    {
                        CreateMutexW(None, false, name).map_err(|error| {
                            format!("create/open {ACCESS_EC_MUTEX_NAME}: {error}")
                        })?
                    }
                    Err(error) => return Err(format!("open {ACCESS_EC_MUTEX_NAME}: {error}")),
                }
            };
            let wait = unsafe { WaitForSingleObject(handle, ACCESS_EC_MUTEX_WAIT_MS) };
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                Ok(Self {
                    handle,
                    acquired: true,
                    abandoned: wait == WAIT_ABANDONED,
                })
            } else {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                if wait == WAIT_TIMEOUT {
                    Err(format!(
                        "timed out acquiring {ACCESS_EC_MUTEX_NAME} within {ACCESS_EC_MUTEX_WAIT_MS} ms"
                    ))
                } else {
                    Err(format!(
                        "waiting for {ACCESS_EC_MUTEX_NAME} returned unexpected event 0x{:X}",
                        wait.0
                    ))
                }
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

    fn read_ec_byte_serialized(device: &Device, register: u8) -> Result<u8, String> {
        let guard = AccessEcGuard::acquire()?;
        let mut ports = Ports { device };
        let result = ecproto::ec_read_byte(&mut ports, register)
            .map_err(|error| format!("EC 0x{register:02X}: {error}"));
        if guard.abandoned {
            match result {
                Ok(value) => Ok(value),
                Err(error) => Err(format!("{error}; Access_EC was inherited abandoned")),
            }
        } else {
            result
        }
    }

    fn power_context() -> Option<PowerContext> {
        minibook_toolkit::sysmon::read_battery().map(|battery| PowerContext {
            ac_line: Some(battery.on_ac),
            battery_present: Some(battery.present),
            charging: Some(battery.charging),
            discharging: Some(battery.discharging),
            percent: battery.percent,
            rate_mw: battery.rate_mw,
            remaining_mwh: battery.remaining_mwh,
            max_mwh: battery.max_mwh,
        })
    }

    fn scan_round(device: &Device, index: usize, delay_ms: u64) -> Result<EcRound, String> {
        let started_unix_ms = ecrecon::unix_ms_now();
        let started = Instant::now();
        let mut map = [None; EC_SPACE_SIZE];
        let mut errors = Vec::new();
        let mut consecutive_errors = 0_usize;
        for offset in 0..=u8::MAX {
            match read_ec_byte_serialized(device, offset) {
                Ok(value) => {
                    map[usize::from(offset)] = Some(value);
                    consecutive_errors = 0;
                }
                Err(error) => {
                    consecutive_errors += 1;
                    errors.push(EcByteError { offset, error });
                    if consecutive_errors >= MAX_CONSECUTIVE_BYTE_ERRORS {
                        return Err(format!(
                            "aborting scan round {index}: {MAX_CONSECUTIVE_BYTE_ERRORS} consecutive EC byte-read failures through offset 0x{offset:02X}; transport is systemically unhealthy, so no partial capture is written"
                        ));
                    }
                }
            }
            if delay_ms != 0 && offset != u8::MAX {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
        }
        let error_count = errors.len() as u32;
        Ok(EcRound {
            index: index as u32,
            started_unix_ms,
            duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            inter_byte_delay_ms: delay_ms,
            bytes_hex: ecrecon::encode_ec_map(&map),
            error_count,
            errors,
        })
    }

    pub fn capture(
        label: String,
        output: &Path,
        rounds: usize,
        delay_ms: u64,
        force: bool,
    ) -> Result<String, String> {
        if output.exists() && !force {
            return Err(format!(
                "{} already exists; use --force only if this evidence is intentionally replaceable",
                output.display()
            ));
        }

        let module_dir = minibook_toolkit::hwbackend::default_module_directory();
        let blob = read_validated_module(&module_dir, LPC_ACPI_EC_MODULE)
            .map_err(|error| format!("pinned LpcACPIEC module unreadable: {error}"))?;
        let dev = PawnIoDevice::open().map_err(|error| error.to_string())?;
        dev.load_module(&blob).map_err(|error| error.to_string())?;
        let device = Device { dev };

        // Cold-start warmup observed in round 9: the first transaction after a
        // module load can wedge even on a healthy machine. One sacrificial read
        // of the known-safe fan-duty byte exercises the same documented read
        // path; its result is deliberately discarded.
        let warmup = read_ec_byte_serialized(&device, 0x4B);
        std::thread::sleep(Duration::from_millis(200));

        let power = power_context();
        let captured_unix_ms = ecrecon::unix_ms_now();
        let mut scanned_rounds = Vec::with_capacity(rounds);
        for index in 0..rounds {
            scanned_rounds.push(scan_round(&device, index, delay_ms)?);
            if index + 1 != rounds {
                std::thread::sleep(Duration::from_millis(ROUND_PAUSE_MS));
            }
        }

        let snapshot = SnapshotFile {
            schema: SNAPSHOT_SCHEMA.to_owned(),
            label,
            tool: concat!("ec_charge_recon ", env!("CARGO_PKG_VERSION")).to_owned(),
            captured_unix_ms,
            power,
            rounds: scanned_rounds,
        };
        ecrecon::write_snapshot(output, &snapshot)?;

        let total_errors: usize = snapshot.rounds.iter().map(|round| round.errors.len()).sum();
        let total_ms: u64 = snapshot.rounds.iter().map(|round| round.duration_ms).sum();
        Ok(format!(
            "capture written: {}; rounds={} total_scan_ms={} byte_errors={} warmup={}",
            output.display(),
            snapshot.rounds.len(),
            total_ms,
            total_errors,
            match warmup {
                Ok(value) => format!("ok:0x{value:02X}"),
                Err(error) => format!("discarded-error:{error}"),
            }
        ))
    }
}

fn run_diff(inputs: Vec<PathBuf>, output: Option<PathBuf>) -> Result<String, String> {
    let mut snapshots = Vec::with_capacity(inputs.len());
    for input in &inputs {
        snapshots.push(ecrecon::read_snapshot(input)?);
    }
    let analysis = ecrecon::analyze_snapshots(&snapshots)?;
    let markdown = ecrecon::render_diff_markdown(&analysis);
    if let Some(output) = output {
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
        }
        std::fs::write(&output, &markdown)
            .map_err(|error| format!("failed to write {}: {error}", output.display()))?;
        Ok(format!("diff report written: {}", output.display()))
    } else {
        println!("{markdown}");
        Ok(format!(
            "diff complete: {} stable changed bytes, {} incomplete/volatile bytes",
            analysis.stable_changes.len(),
            analysis.incomplete_bytes.len()
        ))
    }
}

fn run() -> Result<String, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args)? {
        Command::Help => {
            println!("{}", usage());
            Ok("help displayed".to_owned())
        }
        Command::Diff { inputs, output } => run_diff(inputs, output),
        Command::Capture {
            label,
            output,
            rounds,
            delay_ms,
            force,
        } => {
            #[cfg(windows)]
            {
                windows_capture::capture(label, &output, rounds, delay_ms, force)
            }
            #[cfg(not(windows))]
            {
                let _ = (label, output, rounds, delay_ms, force);
                Err(
                    "capture mode is Windows-only; diff mode is available on this platform"
                        .to_owned(),
                )
            }
        }
    }
}

fn main() {
    match run() {
        Ok(message) => println!("{message}"),
        Err(error) => {
            eprintln!("ec_charge_recon error: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn capture_parser_defaults_to_bounded_three_round_scan() {
        let parsed = parse_args(&args(&[
            "capture",
            "--label",
            "battery",
            "--output",
            "battery.json",
        ]))
        .unwrap();
        match parsed {
            Command::Capture {
                rounds,
                delay_ms,
                force,
                ..
            } => {
                assert_eq!(rounds, 3);
                assert_eq!(delay_ms, 2);
                assert!(!force);
            }
            _ => panic!("expected capture"),
        }
    }

    #[test]
    fn capture_parser_rejects_unbounded_round_count() {
        assert!(parse_args(&args(&[
            "capture",
            "--label",
            "battery",
            "--output",
            "battery.json",
            "--rounds",
            "99",
        ]))
        .is_err());
    }

    #[test]
    fn diff_parser_accepts_multiple_positional_captures() {
        let parsed = parse_args(&args(&["diff", "a.json", "b.json", "c.json"])).unwrap();
        match parsed {
            Command::Diff { inputs, output } => {
                assert_eq!(inputs.len(), 3);
                assert!(output.is_none());
            }
            _ => panic!("expected diff"),
        }
    }
}
