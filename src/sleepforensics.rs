//! Sleep-forensics aggregation for the UI.
//!
//! This module is the read-only boundary between the durable journal/capability
//! probes and presentation. It deliberately performs no system mutation. The
//! potentially slow parts (`powercfg` probing and journal loading) are executed
//! on a short-lived worker by the app; the UI only renders this immutable
//! snapshot.
//!
//! Two honesty rules shape the math:
//!
//! * drain statistics for S3/Modern-Standby sleep exclude sessions Windows
//!   classifies as hibernate — otherwise the near-zero hibernate samples would
//!   make sleep drain look better than it is;
//! * guardian savings are explicitly marked as a counterfactual estimate. We
//!   cannot know what would have happened had the machine stayed asleep, so the
//!   estimator uses the recent measured sleep-drain rate over the duration the
//!   machine actually spent in hibernate after an initial sleep→hibernate
//!   escalation. Wake-from-hibernate preservation is counted as activity but
//!   excluded from that estimate because its alternative was an awake machine,
//!   not continued sleep.

use crate::sleepcap::SleepCapabilities;
use crate::sleepjournal::{
    assess_drain, rolling_stats, DrainDirection, RollingDrainStats, SleepJournal,
    SleepJournalRecord, SleepSession,
};
use std::path::{Path, PathBuf};

pub const ROLLING_WINDOW_SESSIONS: usize = 20;
pub const RECENT_UI_SESSIONS: usize = 8;
const GUARDIAN_HIBERNATE_MATCH_WINDOW_MS: i64 = 180_000;

/// Condensed wake diagnostics from read-only powercfg queries. Text is kept
/// raw because Windows localizes it; the UI labels what each block means and
/// never invents a translation of arbitrary Windows prose.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WakeDiagnostics {
    pub lastwake_text: Option<String>,
    pub waketimers_text: Option<String>,
    /// Devices currently armed to wake the machine (`powercfg /devicequery
    /// wake_armed`). Raw text is localized by Windows and therefore not
    /// machine-parsed.
    pub wake_armed_devices_text: Option<String>,
    pub errors: Vec<String>,
}

/// Aggregated guardian activity derived from durable decision records.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardianActivity {
    pub decision_count: usize,
    pub hibernate_requests: usize,
    pub rehibernate_requests: usize,
    pub hibernate_errors: usize,
    pub last_unix_ms: Option<i64>,
    pub last_action: Option<String>,
    pub last_reason: Option<String>,
    /// Counterfactual avoided capacity loss in percentage points. `None` means
    /// either no measured sleep-drain baseline or no guardian-triggered
    /// hibernate session could be matched; it is never a fake zero.
    pub estimated_saved_percent_points: Option<f64>,
    pub estimate_matched_hibernations: usize,
    pub estimate_unmatched_requests: usize,
}

impl Default for GuardianActivity {
    fn default() -> Self {
        Self {
            decision_count: 0,
            hibernate_requests: 0,
            rehibernate_requests: 0,
            hibernate_errors: 0,
            last_unix_ms: None,
            last_action: None,
            last_reason: None,
            estimated_saved_percent_points: None,
            estimate_matched_hibernations: 0,
            estimate_unmatched_requests: 0,
        }
    }
}

/// Immutable snapshot rendered by panel/settings.
#[derive(Debug, Clone)]
pub struct SleepForensicsSnapshot {
    pub journal_path: PathBuf,
    pub malformed_lines: usize,
    pub capabilities: SleepCapabilities,
    pub stats: RollingDrainStats,
    pub sessions_total: usize,
    /// Newest first, bounded for UI memory/rendering cost.
    pub recent_sessions: Vec<SleepSession>,
    pub guardian: GuardianActivity,
    pub wake_diagnostics: WakeDiagnostics,
    /// Power-Troubleshooter import performed before aggregation. `None` means
    /// either no import was requested (the deterministic aggregation entry
    /// point) or the importer is unsupported on this platform, not that zero
    /// events were examined; `event_import_error` preserves infrastructure
    /// failure without discarding the already durable live journal.
    pub event_import: Option<crate::sleepevents::EventImportReport>,
    pub event_import_error: Option<String>,
    pub loaded_unix_ms: i64,
}

/// True when Windows classified the low-power session as hibernate. Unknown
/// states stay in the sleep baseline: discarding them would throw away the
/// only measurements available on systems where event metadata is incomplete.
pub fn is_hibernate_session(session: &SleepSession) -> bool {
    session.effective_state == Some(5) || session.target_state == Some(5)
}

fn decision_parts(record: &SleepJournalRecord) -> Option<(i64, &str, &str)> {
    match record {
        SleepJournalRecord::GuardianDecision {
            observed_unix_ms,
            action,
            reason,
            ..
        } => Some((*observed_unix_ms, action.as_str(), reason.as_str())),
        _ => None,
    }
}

/// Count guardian decisions and compute the explicitly labeled counterfactual
/// savings estimate. Association is temporal and conservative: only a
/// hibernate-classified session starting within 180 s after a hibernate request
/// counts, and every hibernate session can explain at most one request.
pub fn guardian_activity(
    records: &[SleepJournalRecord],
    sessions: &[SleepSession],
    baseline_percent_per_hour: Option<f64>,
) -> GuardianActivity {
    let mut activity = GuardianActivity::default();
    let mut decisions = Vec::new();
    for record in records {
        if let Some((observed, action, reason)) = decision_parts(record) {
            activity.decision_count += 1;
            match action {
                "hibernate_requested" => activity.hibernate_requests += 1,
                "rehibernate_requested" => activity.rehibernate_requests += 1,
                "hibernate_error" => activity.hibernate_errors += 1,
                _ => {}
            }
            if activity.last_unix_ms.is_none_or(|last| observed >= last) {
                activity.last_unix_ms = Some(observed);
                activity.last_action = Some(action.to_owned());
                activity.last_reason = Some(reason.to_owned());
            }
            // Only the initial sleep→hibernate escalation has the documented
            // counterfactual "what if the machine had stayed asleep?".
            // Re-hibernate preservation handles a wake from a state that was
            // already hibernate; its alternative is an awake machine, whose
            // power use cannot be represented honestly by the sleep-drain
            // baseline. Those requests remain counted above but are excluded
            // from the estimate rather than inventing precision.
            if action == "hibernate_requested" {
                decisions.push(observed);
            }
        }
    }
    decisions.sort_unstable();

    let Some(rate) = baseline_percent_per_hour else {
        activity.estimate_unmatched_requests = decisions.len();
        return activity;
    };
    if rate <= 0.0 || !rate.is_finite() {
        activity.estimate_unmatched_requests = decisions.len();
        return activity;
    }

    let mut used_sessions = vec![false; sessions.len()];
    let mut saved_total = 0.0;
    for decision_ms in decisions {
        let mut best: Option<(usize, i64)> = None;
        for (index, session) in sessions.iter().enumerate() {
            if used_sessions[index] || !is_hibernate_session(session) {
                continue;
            }
            let delta = session.sleep_unix_ms - decision_ms;
            if delta < -30_000 || delta > GUARDIAN_HIBERNATE_MATCH_WINDOW_MS {
                continue;
            }
            let distance = delta.abs();
            if best.map_or(true, |(_, best_distance)| distance < best_distance) {
                best = Some((index, distance));
            }
        }
        let Some((index, _)) = best else {
            activity.estimate_unmatched_requests += 1;
            continue;
        };
        used_sessions[index] = true;
        activity.estimate_matched_hibernations += 1;
        let session = &sessions[index];
        let hours = session.duration_ms().max(0) as f64 / 3_600_000.0;
        let counterfactual_sleep_loss = rate * hours;
        // Hibernate endpoints often exist because the live monitor measures
        // them. If a measured loss exists, subtract it: the estimate is avoided
        // loss, not merely what S3 might have consumed. Charging/no measured
        // drop contributes zero actual loss rather than inflating savings.
        let actual_hibernate_loss = assess_drain(session)
            .filter(|measurement| measurement.direction == DrainDirection::Drain)
            .map(|measurement| measurement.percent_points)
            .unwrap_or(0.0);
        saved_total += (counterfactual_sleep_loss - actual_hibernate_loss).max(0.0);
    }

    if activity.estimate_matched_hibernations > 0 {
        activity.estimated_saved_percent_points = Some(saved_total);
    }
    activity
}

/// Load and aggregate everything the sleep UI needs, without querying the
/// operating-system event log. Keeping this entry point pure with respect to
/// the host event service makes journal aggregation deterministic in tests and
/// prevents every synthetic fixture from spawning a real `wevtutil` process.
pub fn load_snapshot(path: impl AsRef<Path>) -> Result<SleepForensicsSnapshot, String> {
    load_snapshot_impl(path, false)
}

/// Load the UI snapshot after first importing recent Power-Troubleshooter
/// history. This is the explicit OS boundary used by the application's worker
/// thread; import failure must not discard live endpoints that are already
/// durable in the journal. It is synchronous and may invoke several read-only
/// subprocesses on Windows, so it must never run on the UI thread.
pub fn load_snapshot_with_event_import(
    path: impl AsRef<Path>,
) -> Result<SleepForensicsSnapshot, String> {
    load_snapshot_impl(path, true)
}

fn load_snapshot_impl(
    path: impl AsRef<Path>,
    import_events: bool,
) -> Result<SleepForensicsSnapshot, String> {
    let journal = SleepJournal::load(path)?;
    // Event-log history is imported only when the application explicitly asks
    // for it. Composite dedupe makes repeated UI refreshes idempotent. The
    // mutable binding exists only on Windows; keeping it conditional preserves
    // a warning-free Linux compile instead of hiding a real unused-mut signal.
    #[cfg(windows)]
    let mut journal = journal;
    #[cfg(windows)]
    let (event_import, event_import_error) = if import_events {
        match crate::sleepevents::import_recent_sessions(&mut journal, 50) {
            Ok(report) => (Some(report), None),
            Err(err) => (None, Some(err)),
        }
    } else {
        (None, None)
    };
    #[cfg(not(windows))]
    let (event_import, event_import_error) = {
        let _ = import_events;
        (None, None)
    };

    let sessions = journal.sessions();
    let sleep_sessions: Vec<SleepSession> = sessions
        .iter()
        .filter(|session| !is_hibernate_session(session))
        .cloned()
        .collect();
    let stats = rolling_stats(&sleep_sessions, ROLLING_WINDOW_SESSIONS);
    let guardian = guardian_activity(
        journal.records(),
        &sessions,
        stats.weighted_percent_per_hour,
    );
    let sessions_total = sessions.len();
    let mut recent_sessions = sessions;
    recent_sessions.sort_by_key(|session| (session.sleep_unix_ms, session.wake_unix_ms));
    if recent_sessions.len() > RECENT_UI_SESSIONS {
        recent_sessions = recent_sessions.split_off(recent_sessions.len() - RECENT_UI_SESSIONS);
    }
    recent_sessions.reverse();

    Ok(SleepForensicsSnapshot {
        journal_path: journal.path().to_path_buf(),
        malformed_lines: journal.malformed_lines(),
        capabilities: crate::sleepcap::probe(),
        stats,
        sessions_total,
        recent_sessions,
        guardian,
        wake_diagnostics: collect_wake_diagnostics(),
        event_import,
        event_import_error,
        loaded_unix_ms: unix_time_ms(),
    })
}

fn unix_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn run_powercfg_readonly(args: &[&str]) -> Result<String, String> {
    let mut command = std::process::Command::new("powercfg.exe");
    command.args(args);
    crate::process::hide_console_window(&mut command);
    let output = command
        .output()
        .map_err(|err| format!("spawn powercfg {:?}: {err}", args))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "powercfg {:?} exited with {}: {}{}",
            args,
            output.status,
            stdout.trim(),
            stderr.trim()
        ))
    }
}

#[cfg(windows)]
fn condense_powercfg_text(text: &str, max_lines: usize) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(max_lines)
        .collect();
    if lines.is_empty() {
        None
    } else {
        let mut joined = lines.join("\n");
        const MAX_CHARS: usize = 1_800;
        if joined.len() > MAX_CHARS {
            joined.truncate(MAX_CHARS);
            joined.push('…');
        }
        Some(joined)
    }
}

#[cfg(windows)]
fn collect_wake_diagnostics() -> WakeDiagnostics {
    let mut result = WakeDiagnostics::default();
    match run_powercfg_readonly(&["/lastwake"]) {
        Ok(text) => result.lastwake_text = condense_powercfg_text(&text, 12),
        Err(err) => result.errors.push(format!("powercfg /lastwake: {err}")),
    }
    match run_powercfg_readonly(&["/waketimers"]) {
        Ok(text) => result.waketimers_text = condense_powercfg_text(&text, 16),
        Err(err) => result.errors.push(format!("powercfg /waketimers: {err}")),
    }
    match run_powercfg_readonly(&["/devicequery", "wake_armed"]) {
        Ok(text) => result.wake_armed_devices_text = condense_powercfg_text(&text, 20),
        Err(err) => result
            .errors
            .push(format!("powercfg /devicequery wake_armed: {err}")),
    }
    result
}

#[cfg(not(windows))]
fn collect_wake_diagnostics() -> WakeDiagnostics {
    WakeDiagnostics {
        lastwake_text: None,
        waketimers_text: None,
        wake_armed_devices_text: None,
        errors: vec!["powercfg wake diagnostics exist only on Windows".to_owned()],
    }
}

/// Wake-source classification sufficient for human-facing UI. Numeric wake
/// source types are intentionally not translated as authoritative meanings:
/// they are not a stable documented contract. Owner/path evidence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeSourceKind {
    OurTimer,
    OtherTimerOrSource,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeSourceSummary {
    pub kind: WakeSourceKind,
    /// Short human-readable object name, normally the executable/device leaf.
    pub object_name: Option<String>,
    pub raw_type: Option<u32>,
}

fn path_leaf(text: &str) -> Option<String> {
    let trimmed = text.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|leaf| !leaf.is_empty())
        .map(str::to_owned)
}

pub fn summarize_wake_source(session: &SleepSession, our_exe_file_name: &str) -> WakeSourceSummary {
    let owner = session.wake_timer_owner.as_deref().unwrap_or_default();
    let text = session.wake_source_text.as_deref().unwrap_or_default();
    let object_name = path_leaf(owner).or_else(|| path_leaf(text));
    let our_exe = our_exe_file_name.to_ascii_lowercase();
    let owner_l = owner.to_ascii_lowercase();
    let text_l = text.to_ascii_lowercase();
    let kind = if !our_exe.is_empty() && (owner_l.contains(&our_exe) || text_l == our_exe) {
        WakeSourceKind::OurTimer
    } else if object_name.is_some() {
        WakeSourceKind::OtherTimerOrSource
    } else {
        WakeSourceKind::Unknown
    };
    WakeSourceSummary {
        kind,
        object_name,
        raw_type: session.wake_source_type,
    }
}

/// Split a duration into whole hours and remaining minutes for localized UI.
/// Values below one minute report one minute rather than a misleading zero.
pub fn duration_hours_minutes(duration_ms: i64) -> (i64, i64) {
    let minutes = (duration_ms.max(0) + 59_999) / 60_000;
    (minutes / 60, minutes % 60)
}

/// Format Unix milliseconds as an explicit UTC timestamp. The journal stores
/// UTC; showing UTC is more honest than silently applying an unknown timezone
/// in a support artifact. The civil-date conversion is the standard proleptic
/// Gregorian algorithm and is unit-tested at epoch boundaries.
pub fn format_unix_ms_utc(unix_ms: i64) -> String {
    let days = unix_ms.div_euclid(86_400_000);
    let millis_of_day = unix_ms.rem_euclid(86_400_000);
    let hour = millis_of_day / 3_600_000;
    let minute = millis_of_day % 3_600_000 / 60_000;
    let second = millis_of_day % 60_000 / 1_000;

    // Howard Hinnant's civil-from-days algorithm, shifted from Unix epoch to
    // 0000-03-01. i64 arithmetic keeps negative timestamps correct too.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleepjournal::{BatteryEndpoint, SessionProvenance};

    fn endpoint(remaining: u32) -> BatteryEndpoint {
        BatteryEndpoint {
            remaining_mwh: remaining,
            max_mwh: 28_880,
            on_ac: false,
            charging: false,
        }
    }

    fn session(start: i64, end: i64, state: Option<u32>, drop_mwh: u32) -> SleepSession {
        SleepSession {
            sleep_unix_ms: start,
            wake_unix_ms: end,
            entry_battery: Some(endpoint(20_000)),
            exit_battery: Some(endpoint(20_000 - drop_mwh)),
            provenance: SessionProvenance::Merged,
            live_session_id: None,
            automatic_wake: Some(true),
            event_record_id: Some(1),
            target_state: state,
            effective_state: state,
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        }
    }

    #[test]
    fn guardian_activity_counts_actions_and_latest_decision() {
        let records = vec![
            SleepJournalRecord::guardian_decision(
                "a",
                10,
                "no_action",
                "user_present",
                1,
                None,
                "unknown",
                "sleep",
            ),
            SleepJournalRecord::guardian_decision(
                "b",
                20,
                "hibernate_requested",
                "deadline_elapsed_unattended",
                1,
                None,
                "our_timer",
                "sleep",
            ),
            SleepJournalRecord::guardian_decision(
                "c",
                30,
                "rehibernate_requested",
                "preserve_hibernate_intent",
                1,
                None,
                "our_timer",
                "hibernate",
            ),
        ];
        let activity = guardian_activity(&records, &[], None);
        assert_eq!(activity.decision_count, 3);
        assert_eq!(activity.hibernate_requests, 1);
        assert_eq!(activity.rehibernate_requests, 1);
        assert_eq!(activity.last_unix_ms, Some(30));
        assert_eq!(
            activity.last_reason.as_deref(),
            Some("preserve_hibernate_intent")
        );
        // Only the initial hibernate request is estimate-eligible; the
        // rehibernate preservation request is activity but has no sleep-state
        // counterfactual.
        assert_eq!(activity.estimate_unmatched_requests, 1);
        assert_eq!(activity.estimated_saved_percent_points, None);
    }

    #[test]
    fn guardian_savings_are_counterfactual_and_subtract_hibernate_loss() {
        // Decision at 10 s; matching hibernate runs for two hours. Baseline is
        // 1%/h, counterfactual S3 loss 2 percentage points. Hibernate itself
        // measurably lost 0.25 point (72.2 mWh on the 28.88 Wh fixture), so the
        // honest avoided-loss estimate is 1.75 points.
        let decision_ms = 10_000;
        let hibernate = session(
            decision_ms + 5_000,
            decision_ms + 5_000 + 2 * 3_600_000,
            Some(5),
            72,
        );
        let records = vec![SleepJournalRecord::guardian_decision(
            "a",
            decision_ms,
            "hibernate_requested",
            "deadline_elapsed_unattended",
            1,
            Some(120),
            "our_timer",
            "sleep",
        )];
        let activity = guardian_activity(&records, &[hibernate], Some(1.0));
        assert_eq!(activity.estimate_matched_hibernations, 1);
        assert_eq!(activity.estimate_unmatched_requests, 0);
        let estimate = activity.estimated_saved_percent_points.unwrap();
        assert!((estimate - 1.7503).abs() < 0.01, "estimate={estimate}");
    }

    #[test]
    fn rehibernate_preservation_is_not_dressed_up_as_sleep_savings() {
        let decision_ms = 10_000;
        let hibernate = session(
            decision_ms + 5_000,
            decision_ms + 5_000 + 2 * 3_600_000,
            Some(5),
            0,
        );
        let records = vec![SleepJournalRecord::guardian_decision(
            "a",
            decision_ms,
            "rehibernate_requested",
            "preserve_hibernate_intent",
            1,
            None,
            "our_timer",
            "hibernate",
        )];
        let activity = guardian_activity(&records, &[hibernate], Some(1.0));
        assert_eq!(activity.rehibernate_requests, 1);
        assert_eq!(activity.estimate_matched_hibernations, 0);
        assert_eq!(activity.estimate_unmatched_requests, 0);
        assert_eq!(activity.estimated_saved_percent_points, None);
    }

    #[test]
    fn hibernate_classification_uses_target_or_effective_state() {
        assert!(is_hibernate_session(&session(0, 1, Some(5), 0)));
        assert!(!is_hibernate_session(&session(0, 1, Some(4), 0)));
        assert!(!is_hibernate_session(&session(0, 1, None, 0)));
    }

    #[test]
    fn wake_source_prefers_owner_leaf_and_detects_our_exe() {
        let mut item = session(0, 1, Some(4), 0);
        item.wake_timer_owner = Some("\\Device\\HarddiskVolume4\\apps\\minibook-toolkit.exe".to_owned());
        let summary = summarize_wake_source(&item, "minibook-toolkit.exe");
        assert_eq!(summary.kind, WakeSourceKind::OurTimer);
        assert_eq!(summary.object_name.as_deref(), Some("minibook-toolkit.exe"));

        item.wake_timer_owner = Some("\\Device\\HarddiskVolume4\\apps\\other.exe".to_owned());
        let summary = summarize_wake_source(&item, "minibook-toolkit.exe");
        assert_eq!(summary.kind, WakeSourceKind::OtherTimerOrSource);
        assert_eq!(summary.object_name.as_deref(), Some("other.exe"));
    }

    #[test]
    fn utc_formatter_matches_known_epochs() {
        assert_eq!(format_unix_ms_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_unix_ms_utc(86_400_000), "1970-01-02 00:00:00 UTC");
        assert_eq!(format_unix_ms_utc(-1), "1969-12-31 23:59:59 UTC");
        // 2024-02-29 12:34:56 UTC = 1709210096000 ms.
        assert_eq!(
            format_unix_ms_utc(1_709_210_096_000),
            "2024-02-29 12:34:56 UTC"
        );
    }

    #[test]
    fn duration_parts_round_subminute_up_honestly() {
        assert_eq!(duration_hours_minutes(0), (0, 0));
        assert_eq!(duration_hours_minutes(1), (0, 1));
        assert_eq!(duration_hours_minutes(2 * 3_600_000 + 14 * 60_000), (2, 14));
    }

    #[cfg(windows)]
    #[test]
    fn condense_powercfg_text_bounds_lines_and_size() {
        let text = (0..30)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let condensed = condense_powercfg_text(&text, 3).unwrap();
        assert_eq!(condensed, "line 0\nline 1\nline 2");
    }
}
