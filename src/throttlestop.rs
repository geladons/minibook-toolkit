//! ThrottleStop companion configuration.
//!
//! ThrottleStop is a third-party product; minibook-toolkit never downloads, bundles
//! or impersonates it. The companion only configures an installation the user
//! already has. Two facts shape the implementation:
//!
//! 1. ThrottleStop stores the relevant per-profile Options dialog state in the
//!    hexadecimal `Options1..Options4` masks in `ThrottleStop.ini` beside the
//!    executable. ThrottleStop rewrites that file when it exits, so editing it
//!    while the program is running is not reliable.
//! 2. ThrottleStop normally runs elevated. An ordinary minibook-toolkit process
//!    therefore cannot reliably stop it or restart it with the rights it
//!    expects. Configuration is intentionally delegated to a short-lived copy
//!    of this same executable launched with ShellExecute `runas` after the
//!    user's UAC consent. No UAC bypass or token manipulation is used.
//!
//! Bit facts: ThrottleStop 9.7 serializes the Options dialog's "Start
//! minimized" checkbox into bit `0x80` and "Minimize on close" into bit
//! `0x800` of each per-profile Options mask. Both bits are kept as named
//! constants in this one place so future ThrottleStop versions can be
//! revalidated and adjusted without scattering magic numbers.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// ThrottleStop 9.7 Options mask bit backing the "Start minimized" checkbox.
/// The installed binary reads bit 7 into that checkbox and writes the checkbox
/// back as bit 7. This supersedes an earlier timing-sensitive behavioral
/// decode that misidentified the bit as `0x10`.
pub const START_MINIMIZED_BIT: u32 = 0x80;

/// ThrottleStop 9.7 Options mask bit backing the "Minimize on close"
/// checkbox. The installed binary reads bit 11 into that checkbox and writes
/// the checkbox back as bit 11.
pub const MINIMIZE_ON_CLOSE_BIT: u32 = 0x800;

pub const INVISIBLE_START_BITS: u32 = START_MINIMIZED_BIT | MINIMIZE_ON_CLOSE_BIT;

const TS_EXE_NAME: &str = "ThrottleStop.exe";
const TS_INI_NAME: &str = "ThrottleStop.ini";
const HELPER_ARG: &str = "--throttlestop-helper";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub exe_path: PathBuf,
    pub ini_path: PathBuf,
}

impl Install {
    fn from_exe_path(path: PathBuf) -> Result<Self, String> {
        let is_ts_exe = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.eq_ignore_ascii_case(TS_EXE_NAME))
            .unwrap_or(false);
        if !is_ts_exe {
            return Err(format!(
                "configured ThrottleStop path {} does not end in {TS_EXE_NAME}",
                path.display()
            ));
        }
        if !path.is_file() {
            return Err(format!(
                "ThrottleStop executable not found at {}",
                path.display()
            ));
        }
        let ini_path = path
            .parent()
            .ok_or_else(|| format!("{} has no parent directory", path.display()))?
            .join(TS_INI_NAME);
        if !ini_path.is_file() {
            return Err(format!(
                "ThrottleStop.ini not found beside {}",
                path.display()
            ));
        }
        Ok(Self {
            exe_path: path,
            ini_path,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IniPatch {
    pub before: [u32; 4],
    pub after: [u32; 4],
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigureReport {
    pub exe_path: PathBuf,
    pub ini_path: PathBuf,
    pub before: [u32; 4],
    pub after: [u32; 4],
    pub changed: bool,
    pub stopped_count: usize,
    pub restarted: bool,
}

/// Locate ThrottleStop. A config override wins when present; otherwise scan
/// the per-user winget package layout for `TechPowerUp.ThrottleStop_*` and
/// accept the first package directory that contains the executable and ini.
pub fn detect_install(override_path: Option<&str>) -> Result<Install, String> {
    if let Some(path) = override_path.map(str::trim).filter(|path| !path.is_empty()) {
        return Install::from_exe_path(PathBuf::from(path));
    }

    let local = dirs::data_local_dir()
        .ok_or_else(|| "could not determine the per-user LocalAppData directory".to_owned())?;
    let packages = local.join("Microsoft").join("WinGet").join("Packages");
    let entries = fs::read_dir(&packages).map_err(|err| {
        format!(
            "ThrottleStop is not configured in MiniBook Toolkit and the winget package directory {} cannot be read: {err}",
            packages.display()
        )
    })?;

    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("enumerate {}: {err}", packages.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("TechPowerUp.ThrottleStop_") {
            continue;
        }
        let exe = entry.path().join(TS_EXE_NAME);
        if exe.is_file() {
            candidates.push(exe);
        }
    }
    candidates.sort();
    let Some(exe) = candidates.into_iter().next() else {
        return Err(format!(
            "ThrottleStop winget installation not found under {}; set windows.throttlestop_path in config.toml if it is installed elsewhere",
            packages.display()
        ));
    };
    Install::from_exe_path(exe)
}

fn parse_mask(key: &str, value: &str) -> Result<u32, String> {
    let trimmed = value.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16)
            .map_err(|err| format!("parse {key} hexadecimal value {trimmed:?}: {err}"))
    } else {
        trimmed
            .parse::<u32>()
            .map_err(|err| format!("parse {key} decimal value {trimmed:?}: {err}"))
    }
}

/// OR the requested bits into all four per-profile `OptionsN` masks while
/// preserving every unrelated line and line ending. Missing masks are a hard
/// error rather than an invitation to invent ThrottleStop's defaults.
pub fn patch_ini_text(input: &str, bits: u32) -> Result<(String, IniPatch), String> {
    let mut output = String::with_capacity(input.len() + 32);
    let mut before = [0_u32; 4];
    let mut after = [0_u32; 4];
    let mut seen = [false; 4];
    let mut changed = false;

    for segment in input.split_inclusive('\n') {
        let (body, ending) = if let Some(body) = segment.strip_suffix("\r\n") {
            (body, "\r\n")
        } else if let Some(body) = segment.strip_suffix('\n') {
            (body, "\n")
        } else {
            (segment, "")
        };

        let mut replaced = false;
        if let Some(eq) = body.find('=') {
            let key = body[..eq].trim();
            if let Some(number) = key
                .strip_prefix("Options")
                .or_else(|| key.strip_prefix("options"))
                .and_then(|suffix| suffix.parse::<usize>().ok())
            {
                if (1..=4).contains(&number) {
                    let index = number - 1;
                    let old = parse_mask(key, &body[eq + 1..])?;
                    let new = old | bits;
                    before[index] = old;
                    after[index] = new;
                    seen[index] = true;
                    changed |= new != old;
                    output.push_str(&format!("Options{number}=0x{new:08X}{ending}"));
                    replaced = true;
                }
            }
        }
        if !replaced {
            output.push_str(segment);
        }
    }

    if !seen.iter().all(|present| *present) {
        let missing: Vec<String> = seen
            .iter()
            .enumerate()
            .filter(|(_, present)| !**present)
            .map(|(index, _)| format!("Options{}", index + 1))
            .collect();
        return Err(format!(
            "ThrottleStop.ini does not contain required per-profile mask(s) {}; refusing to invent defaults",
            missing.join(", ")
        ));
    }

    Ok((
        output,
        IniPatch {
            before,
            after,
            changed,
        },
    ))
}

/// Patch the ini file, retaining a one-time pre-patch backup beside it.
/// ThrottleStop must already be stopped; otherwise it can rewrite this file
/// on exit and destroy the edit.
///
/// Backup compatibility is deliberately asymmetric across the rebrand: new
/// installations create `*.minibook-toolkit-backup`, while a pre-rebrand
/// `*.power-mode-backup` remains valid evidence of the original pre-patch
/// bytes. The legacy file is not copied, renamed or superseded — duplication
/// would only make the true original ambiguous.
pub fn patch_ini_file(ini_path: &Path, bits: u32) -> Result<IniPatch, String> {
    let input = fs::read_to_string(ini_path)
        .map_err(|err| format!("read {}: {err}", ini_path.display()))?;
    let (output, patch) = patch_ini_text(&input, bits)?;

    let backup = ini_path.with_file_name(format!("{TS_INI_NAME}.minibook-toolkit-backup"));
    let legacy_backup = ini_path.with_file_name(format!("{TS_INI_NAME}.power-mode-backup"));
    if !backup.exists() && !legacy_backup.exists() {
        fs::copy(ini_path, &backup).map_err(|err| {
            format!(
                "create one-time backup {} before patching: {err}",
                backup.display()
            )
        })?;
    }

    let tmp = ini_path.with_file_name(format!("{TS_INI_NAME}.minibook-toolkit-tmp"));
    fs::write(&tmp, output).map_err(|err| format!("write {}: {err}", tmp.display()))?;
    if ini_path.exists() {
        fs::remove_file(ini_path)
            .map_err(|err| format!("replace {}: {err}", ini_path.display()))?;
    }
    fs::rename(&tmp, ini_path)
        .map_err(|err| format!("move {} to {}: {err}", tmp.display(), ini_path.display()))?;
    Ok(patch)
}

#[cfg(windows)]
mod windows_process {
    use core::ffi::c_void;
    use std::mem::size_of;

    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

    #[repr(C)]
    pub struct ProcessEntry32W {
        pub size: u32,
        pub usage: u32,
        pub process_id: u32,
        pub default_heap_id: usize,
        pub module_id: u32,
        pub threads: u32,
        pub parent_process_id: u32,
        pub priority_class_base: i32,
        pub flags: u32,
        pub exe_file: [u16; 260],
    }

    impl Default for ProcessEntry32W {
        fn default() -> Self {
            Self {
                size: size_of::<Self>() as u32,
                usage: 0,
                process_id: 0,
                default_heap_id: 0,
                module_id: 0,
                threads: 0,
                parent_process_id: 0,
                priority_class_base: 0,
                flags: 0,
                exe_file: [0; 260],
            }
        }
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
        pub fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        pub fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        pub fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        pub fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
        pub fn TerminateProcess(handle: *mut c_void, exit_code: u32) -> i32;
    }
}

#[cfg(windows)]
fn wide_file_name(chars: &[u16]) -> String {
    let len = chars.iter().position(|c| *c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..len])
}

/// Enumerate process IDs whose image name is exactly ThrottleStop.exe. This
/// avoids external taskkill/tasklist subprocesses entirely, so the elevated
/// helper itself cannot create console windows either.
#[cfg(windows)]
pub fn throttlestop_process_ids() -> Result<Vec<u32>, String> {
    use windows_process::*;

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot as isize == -1 {
        return Err(format!(
            "CreateToolhelp32Snapshot failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut result = Vec::new();
    let mut entry = ProcessEntry32W::default();
    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while has_entry {
        if wide_file_name(&entry.exe_file).eq_ignore_ascii_case(TS_EXE_NAME) {
            result.push(entry.process_id);
        }
        entry = ProcessEntry32W::default();
        has_entry = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    Ok(result)
}

#[cfg(windows)]
fn normalized_path_text(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .replace('/', "\\")
        .to_ascii_lowercase()
}

/// Best-effort image path query. Access-denied processes are reported as None
/// and therefore skipped rather than killed blindly; the real helper is
/// elevated and can query the target installation normally.
#[cfg(windows)]
fn process_image_path(pid: u32) -> Result<Option<String>, String> {
    use windows_process::*;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Ok(None);
    }
    let mut buffer = [0_u16; 1024];
    let mut len = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) } != 0;
    unsafe {
        CloseHandle(handle);
    }
    if !ok {
        return Ok(None);
    }
    Ok(Some(String::from_utf16_lossy(&buffer[..len as usize])))
}

/// Processes named ThrottleStop.exe whose image path matches the detected
/// installation. This prevents the companion from killing an unrelated copy
/// merely because it has the same executable file name.
#[cfg(windows)]
pub fn throttlestop_process_ids_for(install: &Install) -> Result<Vec<u32>, String> {
    let wanted = normalized_path_text(&install.exe_path);
    let mut result = Vec::new();
    for pid in throttlestop_process_ids()? {
        if let Some(image) = process_image_path(pid)? {
            if normalized_path_text(Path::new(&image)) == wanted {
                result.push(pid);
            }
        }
    }
    Ok(result)
}

#[cfg(windows)]
pub fn stop_running(install: &Install) -> Result<usize, String> {
    use windows_process::*;

    let ids = throttlestop_process_ids_for(install)?;
    let mut errors = Vec::new();
    for pid in &ids {
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, *pid) };
        if handle.is_null() {
            errors.push(format!(
                "open ThrottleStop pid {pid} for termination: {}",
                std::io::Error::last_os_error()
            ));
            continue;
        }
        let terminated = unsafe { TerminateProcess(handle, 1) } != 0;
        let terminate_error = if terminated {
            None
        } else {
            Some(std::io::Error::last_os_error())
        };
        unsafe {
            CloseHandle(handle);
        }
        if let Some(err) = terminate_error {
            errors.push(format!("terminate ThrottleStop pid {pid}: {err}"));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if throttlestop_process_ids_for(install)?.is_empty() {
            return Ok(ids.len());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "ThrottleStop process(es) {:?} did not exit within 5 s",
                throttlestop_process_ids_for(install).unwrap_or_default()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(windows)]
pub fn start_throttlestop(install: &Install) -> Result<(), String> {
    let working_dir = install
        .exe_path
        .parent()
        .ok_or_else(|| format!("{} has no parent", install.exe_path.display()))?;
    std::process::Command::new(&install.exe_path)
        .current_dir(working_dir)
        .spawn()
        .map_err(|err| format!("start {}: {err}", install.exe_path.display()))?;

    // ThrottleStop performs driver initialization before its main window/tray
    // appears. Give it a short bounded grace period, then verify that an image
    // with the expected name exists instead of treating CreateProcess success
    // as proof of a useful start.
    std::thread::sleep(Duration::from_millis(1500));
    if throttlestop_process_ids_for(install)?.is_empty() {
        return Err("ThrottleStop.exe was spawned but is not running 1.5 s later".to_owned());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn throttlestop_process_ids() -> Result<Vec<u32>, String> {
    Err("ThrottleStop process control is not implemented on this platform".to_owned())
}

#[cfg(not(windows))]
pub fn stop_running(install: &Install) -> Result<usize, String> {
    let _ = install;
    Err("ThrottleStop process control is not implemented on this platform".to_owned())
}

#[cfg(not(windows))]
pub fn start_throttlestop(install: &Install) -> Result<(), String> {
    let _ = install;
    Err("ThrottleStop process control is not implemented on this platform".to_owned())
}

/// The stop -> patch -> start protocol executed inside the elevated helper.
/// If patching fails after a successful stop, a restart is still attempted so
/// the user's ThrottleStop installation is not left down unnecessarily.
pub fn configure_install(install: &Install) -> Result<ConfigureReport, String> {
    let stopped_count = stop_running(install)?;
    let patch_result = patch_ini_file(&install.ini_path, INVISIBLE_START_BITS);
    let restart_result = start_throttlestop(install);

    match (patch_result, restart_result) {
        (Ok(patch), Ok(())) => Ok(ConfigureReport {
            exe_path: install.exe_path.clone(),
            ini_path: install.ini_path.clone(),
            before: patch.before,
            after: patch.after,
            changed: patch.changed,
            stopped_count,
            restarted: true,
        }),
        (Ok(patch), Err(start_err)) => Err(format!(
            "Options masks were patched from {:?} to {:?}, but ThrottleStop could not be restarted: {start_err}",
            patch.before, patch.after
        )),
        (Err(patch_err), Ok(())) => Err(format!(
            "could not patch ThrottleStop.ini: {patch_err}; ThrottleStop was restarted unmodified"
        )),
        (Err(patch_err), Err(start_err)) => Err(format!(
            "could not patch ThrottleStop.ini: {patch_err}; restart also failed: {start_err}"
        )),
    }
}

fn sanitize_field(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

fn write_key_value_file(path: &Path, pairs: &[(String, String)]) -> Result<(), String> {
    let mut text = String::new();
    for (key, value) in pairs {
        text.push_str(key);
        text.push('=');
        text.push_str(&sanitize_field(value));
        text.push('\n');
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text).map_err(|err| format!("write {}: {err}", tmp.display()))?;
    if path.exists() {
        fs::remove_file(path).map_err(|err| format!("replace {}: {err}", path.display()))?;
    }
    fs::rename(&tmp, path)
        .map_err(|err| format!("move {} to {}: {err}", tmp.display(), path.display()))
}

fn read_key_value_file(path: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let mut result = std::collections::BTreeMap::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            result.insert(key.to_owned(), value.to_owned());
        }
    }
    Ok(result)
}

fn parse_mask_list(value: &str) -> Result<[u32; 4], String> {
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() != 4 {
        return Err(format!(
            "expected four comma-separated masks, got {value:?}"
        ));
    }
    let mut result = [0_u32; 4];
    for (index, part) in parts.iter().enumerate() {
        result[index] = parse_mask("report mask", part)?;
    }
    Ok(result)
}

fn report_pairs(
    status: &str,
    detail: &str,
    report: Option<&ConfigureReport>,
) -> Vec<(String, String)> {
    let mut pairs = vec![
        ("status".to_owned(), status.to_owned()),
        ("detail".to_owned(), detail.to_owned()),
    ];
    if let Some(report) = report {
        pairs.push(("exe".to_owned(), report.exe_path.display().to_string()));
        pairs.push(("ini".to_owned(), report.ini_path.display().to_string()));
        pairs.push((
            "before".to_owned(),
            report
                .before
                .iter()
                .map(|mask| format!("0x{mask:08X}"))
                .collect::<Vec<_>>()
                .join(","),
        ));
        pairs.push((
            "after".to_owned(),
            report
                .after
                .iter()
                .map(|mask| format!("0x{mask:08X}"))
                .collect::<Vec<_>>()
                .join(","),
        ));
        pairs.push((
            "changed".to_owned(),
            if report.changed { "1" } else { "0" }.to_owned(),
        ));
        pairs.push(("stopped_count".to_owned(), report.stopped_count.to_string()));
        pairs.push((
            "restarted".to_owned(),
            if report.restarted { "1" } else { "0" }.to_owned(),
        ));
    }
    pairs
}

fn write_terminal_result(
    result_path: &Path,
    status: &str,
    detail: &str,
    report: Option<&ConfigureReport>,
) {
    let pairs = report_pairs(status, detail, report);
    if let Err(err) = write_key_value_file(result_path, &pairs) {
        // Last-resort non-atomic write: without a result file the caller can
        // only time out, which would hide the real failure completely.
        let mut text = String::new();
        for (key, value) in report_pairs(
            "error",
            &format!("could not write detailed result: {err}"),
            None,
        ) {
            text.push_str(&format!("{key}={value}\n"));
        }
        let _ = fs::write(result_path, text);
    }
}

/// Parse one terminal helper result. `Ok(None)` means the file exists but is
/// only a progress marker; callers keep waiting.
pub fn parse_terminal_result(
    result_path: &Path,
) -> Result<Option<Result<ConfigureReport, String>>, String> {
    let values = read_key_value_file(result_path)?;
    let status = values
        .get("status")
        .ok_or_else(|| format!("{} has no status line", result_path.display()))?;
    if status == "running" {
        return Ok(None);
    }
    let detail = values.get("detail").cloned().unwrap_or_default();
    if status == "error" {
        return Ok(Some(Err(detail)));
    }
    if status != "ok" {
        return Err(format!("unknown helper result status {status:?}"));
    }

    let get = |key: &str| -> Result<&String, String> {
        values
            .get(key)
            .ok_or_else(|| format!("helper result missing {key}"))
    };
    let report = ConfigureReport {
        exe_path: PathBuf::from(get("exe")?),
        ini_path: PathBuf::from(get("ini")?),
        before: parse_mask_list(get("before")?)?,
        after: parse_mask_list(get("after")?)?,
        changed: get("changed")? == "1",
        stopped_count: get("stopped_count")?
            .parse::<usize>()
            .map_err(|err| format!("parse stopped_count: {err}"))?,
        restarted: get("restarted")? == "1",
    };
    Ok(Some(Ok(report)))
}

#[cfg(windows)]
fn write_job_file(job_path: &Path, result_path: &Path, install: &Install) -> Result<(), String> {
    write_key_value_file(
        job_path,
        &[
            ("exe".to_owned(), install.exe_path.display().to_string()),
            ("result".to_owned(), result_path.display().to_string()),
        ],
    )
}

fn read_job_file(job_path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let values = read_key_value_file(job_path)?;
    let exe = values
        .get("exe")
        .ok_or_else(|| "helper job missing exe line".to_owned())?;
    let result = values
        .get("result")
        .ok_or_else(|| "helper job missing result line".to_owned())?;
    Ok((PathBuf::from(exe), PathBuf::from(result)))
}

/// Entry point of the elevated copy of this same executable. It deliberately
/// returns a process exit code instead of joining normal app startup, so the
/// helper never creates a tray icon, writes the user config or enters eframe.
pub fn run_helper_cli(job_path: &Path) -> i32 {
    let result_path = match read_job_file(job_path) {
        Ok((_, result_path)) => result_path,
        Err(err) => {
            eprintln!("minibook-toolkit ThrottleStop helper: {err}");
            return 2;
        }
    };
    let _ = write_key_value_file(
        &result_path,
        &[
            ("status".to_owned(), "running".to_owned()),
            ("detail".to_owned(), "helper started".to_owned()),
        ],
    );

    let outcome: Result<ConfigureReport, String> = (|| {
        let (exe, _) = read_job_file(job_path)?;
        let install = Install::from_exe_path(exe)?;
        configure_install(&install)
    })();

    match outcome {
        Ok(report) => {
            write_terminal_result(&result_path, "ok", "configured", Some(&report));
            0
        }
        Err(message) => {
            write_terminal_result(&result_path, "error", &message, None);
            1
        }
    }
}

pub fn helper_cli_arg() -> &'static str {
    HELPER_ARG
}

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn shell_execute_error_message(code: isize) -> String {
    let explanation = match code {
        0 => "out of memory or resources",
        2 => "file not found",
        3 => "path not found",
        5 => "access denied",
        8 => "out of memory",
        26 => "sharing violation",
        27 => "incomplete or invalid file association",
        28 => "DDE timeout",
        29 => "DDE transaction failed",
        30 => "DDE busy",
        31 => "no association for the file type",
        32 => "DLL not found",
        1155 => "no application associated with the file",
        1223 => "the user canceled the UAC elevation prompt",
        _ => "ShellExecuteW failed",
    };
    format!("{explanation} (ShellExecuteW code {code})")
}

#[cfg(windows)]
pub fn launch_elevated_helper(job_path: &Path) -> Result<(), String> {
    use core::ffi::c_void;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> isize;
    }

    if job_path.display().to_string().contains('"') {
        return Err(format!(
            "helper job path {} contains a quote and cannot be passed safely",
            job_path.display()
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|err| format!("determine current minibook-toolkit executable path: {err}"))?;
    let params = format!("{} \"{}\"", HELPER_ARG, job_path.display());
    let operation = wide_null("runas");
    let file = wide_null(&exe.display().to_string());
    let parameters = wide_null(&params);
    const SW_HIDE: i32 = 0;
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_HIDE,
        )
    };
    if result <= 32 {
        return Err(shell_execute_error_message(result));
    }
    Ok(())
}

/// Complete parent-side operation. This function is synchronous by design and
/// is always called on a dedicated worker thread: ShellExecute itself can
/// block behind UAC consent, and the helper additionally needs time to stop,
/// patch and restart ThrottleStop.
#[cfg(windows)]
pub fn configure_with_elevation(override_path: Option<&str>) -> Result<ConfigureReport, String> {
    let install = detect_install(override_path)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let unique = format!("minibook-toolkit-ts-{}-{nonce}", std::process::id());
    let job_path = std::env::temp_dir().join(format!("{unique}.job"));
    let result_path = std::env::temp_dir().join(format!("{unique}.result"));

    write_job_file(&job_path, &result_path, &install)?;
    let launch_result = launch_elevated_helper(&job_path);
    if let Err(err) = launch_result {
        let _ = fs::remove_file(&job_path);
        let _ = fs::remove_file(&result_path);
        return Err(err);
    }

    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if result_path.exists() {
            match parse_terminal_result(&result_path) {
                Ok(Some(outcome)) => {
                    let _ = fs::remove_file(&job_path);
                    let _ = fs::remove_file(&result_path);
                    return outcome;
                }
                Ok(None) => {}
                Err(err) => {
                    let _ = fs::remove_file(&job_path);
                    let _ = fs::remove_file(&result_path);
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            let _ = fs::remove_file(&job_path);
            let _ = fs::remove_file(&result_path);
            return Err(
                "elevated ThrottleStop helper did not produce a result within 45 s; it may have failed to start or been closed before completion"
                    .to_owned(),
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(not(windows))]
pub fn configure_with_elevation(override_path: Option<&str>) -> Result<ConfigureReport, String> {
    let _ = override_path;
    Err("ThrottleStop companion configuration is only implemented on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_keep_throttlestop_97_dialog_bits_distinct() {
        assert_eq!(START_MINIMIZED_BIT, 0x80);
        assert_eq!(MINIMIZE_ON_CLOSE_BIT, 0x800);
        assert_eq!(INVISIBLE_START_BITS, 0x880);
    }

    #[test]
    fn patch_or_bits_into_all_profiles_and_preserves_unrelated_lines() {
        let input = "[ThrottleStop]\r\nStartMinimized=1\r\nOptions1=0x00300120\r\nOptions2=0x00300130\r\nOptions3=16\r\nOptions4=0x00000000\r\nDutyCycle1=16\r\n";
        let (output, patch) = patch_ini_text(input, INVISIBLE_START_BITS).unwrap();
        assert_eq!(patch.before, [0x00300120, 0x00300130, 16, 0]);
        assert_eq!(patch.after, [0x003009A0, 0x003009B0, 0x890, 0x880]);
        assert!(patch.changed);
        assert!(output.contains("StartMinimized=1\r\n"));
        assert!(output.contains("DutyCycle1=16\r\n"));
        assert!(output.contains("Options1=0x003009A0\r\n"));
        assert!(output.contains("Options4=0x00000880\r\n"));
    }

    #[test]
    fn patch_is_idempotent_when_bits_already_present() {
        let input =
            "[ThrottleStop]\nOptions1=0x880\nOptions2=0x880\nOptions3=0x880\nOptions4=0x880\n";
        let (output, patch) = patch_ini_text(input, INVISIBLE_START_BITS).unwrap();
        assert!(!patch.changed);
        assert_eq!(patch.before, patch.after);
        assert!(output.contains("Options1=0x00000880\n"));
    }

    #[test]
    fn patch_refuses_missing_profile_masks() {
        let input = "[ThrottleStop]\nOptions1=0x880\nOptions2=0x880\nOptions3=0x880\n";
        let err = patch_ini_text(input, INVISIBLE_START_BITS).unwrap_err();
        assert!(err.contains("Options4"));
        assert!(err.contains("refusing to invent defaults"));
    }

    #[test]
    fn patch_rejects_malformed_masks() {
        let input = "Options1=banana\nOptions2=0\nOptions3=0\nOptions4=0\n";
        assert!(patch_ini_text(input, INVISIBLE_START_BITS)
            .unwrap_err()
            .contains("parse Options1"));
    }

    #[test]
    fn terminal_result_roundtrip_reports_configure_details() {
        let path = std::env::temp_dir().join(format!(
            "minibook-toolkit-ts-test-result-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let report = ConfigureReport {
            exe_path: PathBuf::from(r"C:\TS\ThrottleStop.exe"),
            ini_path: PathBuf::from(r"C:\TS\ThrottleStop.ini"),
            before: [0x120, 0x120, 0x120, 0x120],
            after: [0x9a0, 0x9a0, 0x9a0, 0x9a0],
            changed: true,
            stopped_count: 1,
            restarted: true,
        };
        write_terminal_result(&path, "ok", "configured", Some(&report));
        let parsed = parse_terminal_result(&path).unwrap().unwrap().unwrap();
        assert_eq!(parsed, report);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn running_result_is_not_terminal() {
        let path = std::env::temp_dir().join(format!(
            "minibook-toolkit-ts-test-running-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_key_value_file(
            &path,
            &[
                ("status".to_owned(), "running".to_owned()),
                ("detail".to_owned(), "helper started".to_owned()),
            ],
        )
        .unwrap();
        assert!(parse_terminal_result(&path).unwrap().is_none());
        let _ = fs::remove_file(path);
    }

    fn temp_ini_tree(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "minibook-toolkit-ts-ini-test-{}-{}-{}",
            test,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const INI_INPUT: &str = "Options1=0\nOptions2=0\nOptions3=0\nOptions4=0\n";

    #[test]
    fn patch_creates_one_time_backup_before_first_write() {
        let dir = temp_ini_tree("new-backup");
        let ini = dir.join(TS_INI_NAME);
        fs::write(&ini, INI_INPUT).unwrap();
        patch_ini_file(&ini, INVISIBLE_START_BITS).unwrap();
        let backup = dir.join(format!("{TS_INI_NAME}.minibook-toolkit-backup"));
        assert_eq!(fs::read_to_string(backup).unwrap(), INI_INPUT);
        assert!(fs::read_to_string(&ini).unwrap().contains("Options1=0x00000880"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pre_rebrand_backup_is_recognized_and_never_duplicated() {
        let dir = temp_ini_tree("legacy-backup");
        let ini = dir.join(TS_INI_NAME);
        fs::write(&ini, INI_INPUT).unwrap();
        let legacy_backup = dir.join(format!("{TS_INI_NAME}.power-mode-backup"));
        fs::write(&legacy_backup, "original pre-patch bytes\n").unwrap();
        patch_ini_file(&ini, INVISIBLE_START_BITS).unwrap();
        assert_eq!(
            fs::read_to_string(&legacy_backup).unwrap(),
            "original pre-patch bytes\n"
        );
        assert!(
            !dir.join(format!("{TS_INI_NAME}.minibook-toolkit-backup")).exists(),
            "the true pre-rebrand original must not be shadowed by a second backup"
        );
        let _ = fs::remove_dir_all(dir);
    }
}
