//! Append-only sleep-session journal and drain mathematics.
//!
//! The journal is deliberately event-sourced. A sleep entry observation is
//! written and flushed before the machine freezes; the matching exit record is
//! appended after resume. Power-Troubleshooter event-log sessions are separate
//! records with authoritative firmware/OS timestamps and wake-source metadata.
//! [`rebuild_sessions`] folds these append-only facts into complete sessions
//! without ever rewriting history.
//!
//! Drain calculations use milliwatt-hour capacity endpoints, not integer
//! percent. Even then the result is an estimate: firmware capacity registers
//! are quantized. The types therefore carry honesty flags (`short_session`,
//! `ac_powered`, direction) instead of collapsing uncertainty into a fake
//! precise scalar.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Process-local serializer for journal appends. The sleep-broadcast monitor
/// and UI/event-import workers are different threads; append mode alone does
/// not provide a Rust-level ordering guarantee for one complete JSON line.
static JOURNAL_APPEND_LOCK: Mutex<()> = Mutex::new(());

pub const JOURNAL_VERSION: u32 = 1;
pub const JOURNAL_FILE_NAME: &str = "sleep-journal.jsonl";
pub const SHORT_SESSION_THRESHOLD_MS: i64 = 15 * 60 * 1000;
const LIVE_EVENT_MERGE_SLEEP_TOLERANCE_MS: i64 = 120_000;
const LIVE_EVENT_MERGE_WAKE_TOLERANCE_MS: i64 = 300_000;

pub fn default_journal_path() -> PathBuf {
    crate::config::default_config_dir().join(JOURNAL_FILE_NAME)
}

/// Battery capacity/state at one endpoint of a sleep session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryEndpoint {
    pub remaining_mwh: u32,
    pub max_mwh: u32,
    pub on_ac: bool,
    pub charging: bool,
}

impl BatteryEndpoint {
    pub fn from_status(status: &crate::sysmon::BatteryStatus) -> Option<Self> {
        if !status.present {
            return None;
        }
        Some(Self {
            remaining_mwh: status.remaining_mwh?,
            max_mwh: status.max_mwh?,
            on_ac: status.on_ac,
            charging: status.charging,
        })
    }
}

/// One append-only journal record. `kind` and `v` are explicit in every line
/// so future schema evolution can be additive and mixed-version files remain
/// diagnosable. Timestamps are Unix milliseconds UTC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SleepJournalRecord {
    SleepEnter {
        v: u32,
        session_id: String,
        observed_unix_ms: i64,
        battery: Option<BatteryEndpoint>,
    },
    SleepExit {
        v: u32,
        session_id: String,
        observed_unix_ms: i64,
        battery: Option<BatteryEndpoint>,
        /// true for PBT_APMRESUMEAUTOMATIC, false for user-initiated resume,
        /// None for implementations/platforms that cannot distinguish them.
        automatic: Option<bool>,
    },
    EventLogSession {
        v: u32,
        event_record_id: u64,
        sleep_unix_ms: i64,
        wake_unix_ms: i64,
        target_state: Option<u32>,
        effective_state: Option<u32>,
        wake_source_type: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wake_source_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wake_timer_owner: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wake_timer_context: Option<String>,
    },
    /// Durable audit trail for one guardian escalation decision. Strings are
    /// stable machine-readable reason/evidence keys rather than localized UI
    /// text; the UI translates them at render time. These records are not
    /// sleep endpoints and are deliberately ignored by session reconstruction.
    GuardianDecision {
        v: u32,
        session_id: String,
        observed_unix_ms: i64,
        action: String,
        reason: String,
        sleep_duration_ms: i64,
        threshold_minutes: Option<u32>,
        wake_evidence: String,
        previous_power_state: String,
    },
}

impl SleepJournalRecord {
    pub fn sleep_enter(
        session_id: impl Into<String>,
        observed_unix_ms: i64,
        battery: Option<BatteryEndpoint>,
    ) -> Self {
        Self::SleepEnter {
            v: JOURNAL_VERSION,
            session_id: session_id.into(),
            observed_unix_ms,
            battery,
        }
    }

    pub fn sleep_exit(
        session_id: impl Into<String>,
        observed_unix_ms: i64,
        battery: Option<BatteryEndpoint>,
        automatic: Option<bool>,
    ) -> Self {
        Self::SleepExit {
            v: JOURNAL_VERSION,
            session_id: session_id.into(),
            observed_unix_ms,
            battery,
            automatic,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn event_log_session(
        event_record_id: u64,
        sleep_unix_ms: i64,
        wake_unix_ms: i64,
        target_state: Option<u32>,
        effective_state: Option<u32>,
        wake_source_type: Option<u32>,
        wake_source_text: Option<String>,
        wake_timer_owner: Option<String>,
        wake_timer_context: Option<String>,
    ) -> Self {
        Self::EventLogSession {
            v: JOURNAL_VERSION,
            event_record_id,
            sleep_unix_ms,
            wake_unix_ms,
            target_state,
            effective_state,
            wake_source_type,
            wake_source_text,
            wake_timer_owner,
            wake_timer_context,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn guardian_decision(
        session_id: impl Into<String>,
        observed_unix_ms: i64,
        action: impl Into<String>,
        reason: impl Into<String>,
        sleep_duration_ms: i64,
        threshold_minutes: Option<u32>,
        wake_evidence: impl Into<String>,
        previous_power_state: impl Into<String>,
    ) -> Self {
        Self::GuardianDecision {
            v: JOURNAL_VERSION,
            session_id: session_id.into(),
            observed_unix_ms,
            action: action.into(),
            reason: reason.into(),
            sleep_duration_ms,
            threshold_minutes,
            wake_evidence: wake_evidence.into(),
            previous_power_state: previous_power_state.into(),
        }
    }

    fn event_key(&self) -> Option<(u64, i64, i64)> {
        match self {
            Self::EventLogSession {
                event_record_id,
                sleep_unix_ms,
                wake_unix_ms,
                ..
            } => Some((*event_record_id, *sleep_unix_ms, *wake_unix_ms)),
            _ => None,
        }
    }

    fn event_record_id(&self) -> Option<u64> {
        self.event_key().map(|key| key.0)
    }
}

/// Where the timestamps/metadata of a reconstructed session came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionProvenance {
    /// Only minibook-toolkit's live broadcast observations exist.
    Live,
    /// Only the Windows Power-Troubleshooter event exists; battery endpoints
    /// may be absent because minibook-toolkit cannot measure the past.
    EventLog,
    /// Event-log endpoints/metadata merged with live battery observations.
    Merged,
}

/// Folded view of one complete sleep interval. Event-log timestamps are
/// authoritative when both sources exist because the broadcast handlers fire
/// slightly before/after the true kernel transition.
#[derive(Debug, Clone, PartialEq)]
pub struct SleepSession {
    pub sleep_unix_ms: i64,
    pub wake_unix_ms: i64,
    pub entry_battery: Option<BatteryEndpoint>,
    pub exit_battery: Option<BatteryEndpoint>,
    pub provenance: SessionProvenance,
    pub live_session_id: Option<String>,
    pub automatic_wake: Option<bool>,
    pub event_record_id: Option<u64>,
    pub target_state: Option<u32>,
    pub effective_state: Option<u32>,
    pub wake_source_type: Option<u32>,
    pub wake_source_text: Option<String>,
    pub wake_timer_owner: Option<String>,
    pub wake_timer_context: Option<String>,
}

impl SleepSession {
    pub fn duration_ms(&self) -> i64 {
        self.wake_unix_ms - self.sleep_unix_ms
    }
}

#[derive(Debug, Clone, Copy)]
struct LiveObservation {
    enter_ms: i64,
    exit_ms: i64,
    entry_battery: Option<BatteryEndpoint>,
    exit_battery: Option<BatteryEndpoint>,
    automatic: Option<bool>,
}

#[derive(Debug, Clone)]
struct EventObservation {
    event_record_id: u64,
    sleep_ms: i64,
    wake_ms: i64,
    target_state: Option<u32>,
    effective_state: Option<u32>,
    wake_source_type: Option<u32>,
    wake_source_text: Option<String>,
    wake_timer_owner: Option<String>,
    wake_timer_context: Option<String>,
}

/// Reconstruct complete sessions from append-only records. Corrupt or
/// incomplete live entries are ignored rather than paired speculatively.
/// Event dedupe uses the same composite `(EventRecordID, sleep, wake)` key as
/// the importer: IDs can restart after the user clears the System log, so the
/// numeric id alone must not discard a different real session.
pub fn rebuild_sessions(records: &[SleepJournalRecord]) -> Vec<SleepSession> {
    #[derive(Default)]
    struct LiveParts {
        enter: Option<(i64, Option<BatteryEndpoint>)>,
        exit: Option<(i64, Option<BatteryEndpoint>, Option<bool>)>,
    }

    let mut live_parts: BTreeMap<String, LiveParts> = BTreeMap::new();
    let mut event_keys = BTreeSet::new();
    let mut events = Vec::new();

    for record in records {
        match record {
            SleepJournalRecord::SleepEnter {
                session_id,
                observed_unix_ms,
                battery,
                ..
            } => {
                live_parts
                    .entry(session_id.clone())
                    .or_default()
                    .enter
                    .get_or_insert((*observed_unix_ms, *battery));
            }
            SleepJournalRecord::SleepExit {
                session_id,
                observed_unix_ms,
                battery,
                automatic,
                ..
            } => {
                // The latest exit wins. Duplicate exit lines can occur only
                // through manual file editing or an interrupted future writer;
                // using the latest is deterministic and never invents data.
                live_parts.entry(session_id.clone()).or_default().exit =
                    Some((*observed_unix_ms, *battery, *automatic));
            }
            SleepJournalRecord::EventLogSession {
                event_record_id,
                sleep_unix_ms,
                wake_unix_ms,
                target_state,
                effective_state,
                wake_source_type,
                wake_source_text,
                wake_timer_owner,
                wake_timer_context,
                ..
            } => {
                if event_keys.insert((*event_record_id, *sleep_unix_ms, *wake_unix_ms)) {
                    events.push(EventObservation {
                        event_record_id: *event_record_id,
                        sleep_ms: *sleep_unix_ms,
                        wake_ms: *wake_unix_ms,
                        target_state: *target_state,
                        effective_state: *effective_state,
                        wake_source_type: *wake_source_type,
                        wake_source_text: wake_source_text.clone(),
                        wake_timer_owner: wake_timer_owner.clone(),
                        wake_timer_context: wake_timer_context.clone(),
                    });
                }
            }
            SleepJournalRecord::GuardianDecision { .. } => {
                // Audit metadata only. It must never influence endpoint pairing
                // or drain mathematics.
            }
        }
    }

    let mut live = Vec::new();
    for (session_id, parts) in live_parts {
        if let (Some((enter_ms, entry_battery)), Some((exit_ms, exit_battery, automatic))) =
            (parts.enter, parts.exit)
        {
            live.push((
                session_id,
                LiveObservation {
                    enter_ms,
                    exit_ms,
                    entry_battery,
                    exit_battery,
                    automatic,
                },
            ));
        }
    }

    let mut used_live = BTreeSet::new();
    let mut sessions = Vec::new();

    for event in &events {
        let mut best: Option<(usize, i64)> = None;
        for (index, (_id, observation)) in live.iter().enumerate() {
            if used_live.contains(&index) {
                continue;
            }
            let sleep_delta = (observation.enter_ms - event.sleep_ms).abs();
            let wake_delta = (observation.exit_ms - event.wake_ms).abs();
            if sleep_delta <= LIVE_EVENT_MERGE_SLEEP_TOLERANCE_MS
                && wake_delta <= LIVE_EVENT_MERGE_WAKE_TOLERANCE_MS
            {
                let score = sleep_delta + wake_delta;
                if best.map_or(true, |(_, best_score)| score < best_score) {
                    best = Some((index, score));
                }
            }
        }

        if let Some((index, _)) = best {
            used_live.insert(index);
            let (session_id, observation) = &live[index];
            sessions.push(SleepSession {
                sleep_unix_ms: event.sleep_ms,
                wake_unix_ms: event.wake_ms,
                entry_battery: observation.entry_battery,
                exit_battery: observation.exit_battery,
                provenance: SessionProvenance::Merged,
                live_session_id: Some(session_id.clone()),
                automatic_wake: observation.automatic,
                event_record_id: Some(event.event_record_id),
                target_state: event.target_state,
                effective_state: event.effective_state,
                wake_source_type: event.wake_source_type,
                wake_source_text: event.wake_source_text.clone(),
                wake_timer_owner: event.wake_timer_owner.clone(),
                wake_timer_context: event.wake_timer_context.clone(),
            });
        } else {
            sessions.push(SleepSession {
                sleep_unix_ms: event.sleep_ms,
                wake_unix_ms: event.wake_ms,
                entry_battery: None,
                exit_battery: None,
                provenance: SessionProvenance::EventLog,
                live_session_id: None,
                automatic_wake: None,
                event_record_id: Some(event.event_record_id),
                target_state: event.target_state,
                effective_state: event.effective_state,
                wake_source_type: event.wake_source_type,
                wake_source_text: event.wake_source_text.clone(),
                wake_timer_owner: event.wake_timer_owner.clone(),
                wake_timer_context: event.wake_timer_context.clone(),
            });
        }
    }

    for (index, (session_id, observation)) in live.iter().enumerate() {
        if used_live.contains(&index) {
            continue;
        }
        sessions.push(SleepSession {
            sleep_unix_ms: observation.enter_ms,
            wake_unix_ms: observation.exit_ms,
            entry_battery: observation.entry_battery,
            exit_battery: observation.exit_battery,
            provenance: SessionProvenance::Live,
            live_session_id: Some(session_id.clone()),
            automatic_wake: observation.automatic,
            event_record_id: None,
            target_state: None,
            effective_state: None,
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        });
    }

    sessions.sort_by_key(|session| (session.sleep_unix_ms, session.wake_unix_ms));
    sessions
}

/// Direction of the capacity delta. `NoMeasuredDrop` is intentionally not a
/// promise of zero power use: it means the quantized endpoint registers did
/// not move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrainDirection {
    Drain,
    NoMeasuredDrop,
    Charge,
}

/// Numeric drain estimate plus the context required for honest presentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrainMeasurement {
    pub drain_mwh: i64,
    pub percent_points: f64,
    pub percent_per_hour: f64,
    pub direction: DrainDirection,
    pub short_session: bool,
    pub ac_powered: bool,
}

/// Compute the battery-capacity delta of one session. Returns None when an
/// endpoint or valid duration/capacity scale is absent. Negative drain means
/// the battery gained charge and is preserved as a negative number rather
/// than clamped away.
pub fn assess_drain(session: &SleepSession) -> Option<DrainMeasurement> {
    let entry = session.entry_battery?;
    let exit = session.exit_battery?;
    let duration_ms = session.duration_ms();
    if duration_ms <= 0 || entry.max_mwh == 0 {
        return None;
    }
    let drain_mwh = entry.remaining_mwh as i64 - exit.remaining_mwh as i64;
    let percent_points = drain_mwh as f64 * 100.0 / entry.max_mwh as f64;
    let hours = duration_ms as f64 / 3_600_000.0;
    let percent_per_hour = percent_points / hours;
    let direction = if drain_mwh > 0 {
        DrainDirection::Drain
    } else if drain_mwh == 0 {
        DrainDirection::NoMeasuredDrop
    } else {
        DrainDirection::Charge
    };
    Some(DrainMeasurement {
        drain_mwh,
        percent_points,
        percent_per_hour,
        direction,
        short_session: duration_ms < SHORT_SESSION_THRESHOLD_MS,
        ac_powered: entry.on_ac || exit.on_ac,
    })
}

/// Rolling drain statistics over the most recent complete sessions. The
/// primary average is energy-weighted (total capacity loss / total sleep
/// time), because an unweighted mean lets many tiny sessions dominate a long
/// overnight measurement. The plain mean is retained for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RollingDrainStats {
    pub window_size: usize,
    pub total_sessions: usize,
    pub sessions_with_battery_data: usize,
    pub included_sessions: usize,
    pub ac_powered_sessions: usize,
    pub short_sessions: usize,
    pub no_measured_drop_sessions: usize,
    pub total_sleep_ms: i64,
    pub total_drain_mwh: i64,
    pub weighted_percent_per_hour: Option<f64>,
    pub mean_percent_per_hour: Option<f64>,
}

pub fn rolling_stats(sessions: &[SleepSession], window_size: usize) -> RollingDrainStats {
    let mut ordered: Vec<&SleepSession> = sessions.iter().collect();
    ordered.sort_by_key(|session| session.wake_unix_ms);
    if window_size == 0 {
        ordered.clear();
    } else if ordered.len() > window_size {
        ordered = ordered.split_off(ordered.len() - window_size);
    }

    let mut stats = RollingDrainStats {
        window_size,
        total_sessions: ordered.len(),
        sessions_with_battery_data: 0,
        included_sessions: 0,
        ac_powered_sessions: 0,
        short_sessions: 0,
        no_measured_drop_sessions: 0,
        total_sleep_ms: 0,
        total_drain_mwh: 0,
        weighted_percent_per_hour: None,
        mean_percent_per_hour: None,
    };

    let mut ratio_sum = 0.0;
    let mut weighted_ratio_time_sum = 0.0;
    for session in ordered {
        let Some(measurement) = assess_drain(session) else {
            continue;
        };
        stats.sessions_with_battery_data += 1;
        if measurement.ac_powered {
            stats.ac_powered_sessions += 1;
            continue;
        }
        if measurement.short_session {
            stats.short_sessions += 1;
        }
        if measurement.direction == DrainDirection::NoMeasuredDrop {
            stats.no_measured_drop_sessions += 1;
        }
        if measurement.direction == DrainDirection::Charge {
            continue;
        }
        stats.included_sessions += 1;
        stats.total_sleep_ms += session.duration_ms();
        stats.total_drain_mwh += measurement.drain_mwh;
        ratio_sum += measurement.percent_per_hour;
        let hours = session.duration_ms() as f64 / 3_600_000.0;
        weighted_ratio_time_sum += measurement.percent_per_hour * hours;
    }

    if stats.included_sessions > 0 {
        stats.mean_percent_per_hour = Some(ratio_sum / stats.included_sessions as f64);
        if stats.total_sleep_ms > 0 {
            let total_hours = stats.total_sleep_ms as f64 / 3_600_000.0;
            stats.weighted_percent_per_hour = Some(weighted_ratio_time_sum / total_hours);
        }
    }
    stats
}

/// Loaded journal plus non-fatal structural diagnostics. Individual malformed
/// lines never invalidate the rest of an append-only file.
#[derive(Debug)]
pub struct SleepJournal {
    path: PathBuf,
    records: Vec<SleepJournalRecord>,
    malformed_lines: usize,
}

/// Append one complete JSONL record without first parsing the journal. This
/// path is used by the power-broadcast monitor thread, where latency matters
/// and where loading a multi-year journal just to append one line would be
/// needless work. The process-local mutex serializes complete lines.
pub fn append_record_to_path(
    path: impl AsRef<Path>,
    record: &SleepJournalRecord,
) -> Result<(), String> {
    let path = path.as_ref();
    let _append_guard = JOURNAL_APPEND_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    let mut line = serde_json::to_string(record)
        .map_err(|err| format!("serialize sleep journal record: {err}"))?;
    line.push('\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|err| format!("open {} for append: {err}", path.display()))?;
    file.write_all(line.as_bytes())
        .map_err(|err| format!("append {}: {err}", path.display()))?;
    file.sync_data()
        .map_err(|err| format!("flush {}: {err}", path.display()))?;
    Ok(())
}

impl SleepJournal {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(format!("read {}: {err}", path.display())),
        };
        let (records, malformed_lines) = parse_journal_text(&text);
        Ok(Self {
            path,
            records,
            malformed_lines,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn records(&self) -> &[SleepJournalRecord] {
        &self.records
    }

    pub fn malformed_lines(&self) -> usize {
        self.malformed_lines
    }

    pub fn sessions(&self) -> Vec<SleepSession> {
        rebuild_sessions(&self.records)
    }

    pub fn has_event_record(&self, event_record_id: u64) -> bool {
        self.records
            .iter()
            .any(|record| record.event_record_id() == Some(event_record_id))
    }

    /// EventRecordID is unique only inside one live event log generation. If
    /// a user clears the System log, IDs can restart; the endpoint timestamps
    /// are therefore part of the dedupe key. This still prevents repeated
    /// imports of the same event without collateral loss after a log clear.
    pub fn has_event_session(&self, key: (u64, i64, i64)) -> bool {
        self.records
            .iter()
            .any(|record| record.event_key() == Some(key))
    }

    /// Append one record and update the in-memory view only after the write
    /// has been flushed. `sync_data` is intentional: the sleep-enter write is
    /// the last user-space evidence before the machine may freeze for hours.
    pub fn append(&mut self, record: SleepJournalRecord) -> Result<(), String> {
        append_record_to_path(&self.path, &record)?;
        self.records.push(record);
        Ok(())
    }

    pub fn append_event_session_once(
        &mut self,
        record: SleepJournalRecord,
    ) -> Result<bool, String> {
        let Some(key) = record.event_key() else {
            return Err("append_event_session_once requires an event log record".to_owned());
        };
        if self.has_event_session(key) {
            return Ok(false);
        }
        self.append(record)?;
        Ok(true)
    }
}

pub fn parse_journal_text(text: &str) -> (Vec<SleepJournalRecord>, usize) {
    let mut records = Vec::new();
    let mut malformed = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<SleepJournalRecord>(line) {
            Ok(record) => records.push(record),
            Err(_) => malformed += 1,
        }
    }
    (records, malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(remaining: u32, on_ac: bool) -> BatteryEndpoint {
        BatteryEndpoint {
            remaining_mwh: remaining,
            max_mwh: 28_880,
            on_ac,
            charging: on_ac,
        }
    }

    fn live_pair(id: &str, enter: i64, exit: i64) -> Vec<SleepJournalRecord> {
        vec![
            SleepJournalRecord::sleep_enter(id, enter, Some(endpoint(22_526, false))),
            SleepJournalRecord::sleep_exit(id, exit, Some(endpoint(22_237, false)), Some(true)),
        ]
    }

    fn event_record(id: u64, sleep: i64, wake: i64) -> SleepJournalRecord {
        SleepJournalRecord::event_log_session(
            id,
            sleep,
            wake,
            Some(4),
            Some(4),
            Some(6),
            Some("timer.exe".to_owned()),
            Some("\\Device\\test\\timer.exe".to_owned()),
            None,
        )
    }

    #[test]
    fn jsonl_record_roundtrips_as_single_line() {
        let record = SleepJournalRecord::sleep_enter(
            "live-1",
            1_797_980_000_000,
            Some(endpoint(22_526, false)),
        );
        let line = serde_json::to_string(&record).unwrap();
        assert!(!line.contains('\n'));
        assert!(line.contains("\"kind\":\"sleep_enter\""));
        let parsed: SleepJournalRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, record);
    }

    #[test]
    fn malformed_lines_are_counted_without_losing_valid_records() {
        let good = serde_json::to_string(&SleepJournalRecord::sleep_enter("a", 1, None)).unwrap();
        let text = format!("{good}\nnot-json\n{{\"kind\":\"future\"}}\n");
        let (records, malformed) = parse_journal_text(&text);
        assert_eq!(records.len(), 1);
        assert_eq!(malformed, 2);
    }

    #[test]
    fn guardian_decision_roundtrips_and_never_becomes_a_sleep_session() {
        let decision = SleepJournalRecord::guardian_decision(
            "live-a",
            70_200,
            "hibernate",
            "deadline_elapsed_unattended",
            60_000,
            Some(120),
            "our_timer",
            "sleep",
        );
        let line = serde_json::to_string(&decision).unwrap();
        assert!(line.contains("\"kind\":\"guardian_decision\""));
        let parsed: SleepJournalRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, decision);

        let mut records = live_pair("live-a", 10_000, 70_000);
        records.push(parsed);
        let sessions = rebuild_sessions(&records);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].sleep_unix_ms, 10_000);
        assert_eq!(sessions[0].wake_unix_ms, 70_000);
    }

    #[test]
    fn live_and_event_records_merge_by_time_proximity() {
        let mut records = live_pair("live-a", 10_100, 70_200);
        records.push(event_record(42, 10_000, 70_000));
        let sessions = rebuild_sessions(&records);
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.provenance, SessionProvenance::Merged);
        assert_eq!(session.sleep_unix_ms, 10_000);
        assert_eq!(session.wake_unix_ms, 70_000);
        assert_eq!(session.event_record_id, Some(42));
        assert_eq!(session.live_session_id.as_deref(), Some("live-a"));
        assert_eq!(session.wake_source_text.as_deref(), Some("timer.exe"));
        assert!(session.entry_battery.is_some());
    }

    #[test]
    fn unmatched_live_and_event_sessions_remain_distinct() {
        let mut records = live_pair("live-a", 10_000, 20_000);
        records.push(event_record(42, 500_000, 600_000));
        let sessions = rebuild_sessions(&records);
        assert_eq!(sessions.len(), 2);
        assert!(sessions
            .iter()
            .any(|session| session.provenance == SessionProvenance::Live));
        assert!(sessions
            .iter()
            .any(|session| session.provenance == SessionProvenance::EventLog));
    }

    #[test]
    fn same_event_record_id_after_log_clear_does_not_discard_distinct_session() {
        let records = vec![
            event_record(7, 1_000, 2_000),
            event_record(7, 10_000, 20_000),
            // Exact composite duplicates are still importer/rebuilder noise and
            // must collapse to one session.
            event_record(7, 10_000, 20_000),
        ];
        let sessions = rebuild_sessions(&records);
        assert_eq!(sessions.len(), 2);
        assert!(sessions
            .iter()
            .any(|session| session.sleep_unix_ms == 1_000 && session.wake_unix_ms == 2_000));
        assert!(sessions
            .iter()
            .any(|session| session.sleep_unix_ms == 10_000 && session.wake_unix_ms == 20_000));
    }

    #[test]
    fn duplicate_live_enter_keeps_first_and_exit_latest() {
        let records = vec![
            SleepJournalRecord::sleep_enter("x", 1_000, None),
            SleepJournalRecord::sleep_enter("x", 2_000, None),
            SleepJournalRecord::sleep_exit("x", 3_000, None, None),
            SleepJournalRecord::sleep_exit("x", 4_000, None, Some(false)),
        ];
        let sessions = rebuild_sessions(&records);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].sleep_unix_ms, 1_000);
        assert_eq!(sessions[0].wake_unix_ms, 4_000);
        assert_eq!(sessions[0].automatic_wake, Some(false));
    }

    #[test]
    fn drain_measurement_uses_mwh_and_preserves_honesty_flags() {
        let session = SleepSession {
            sleep_unix_ms: 0,
            wake_unix_ms: 2 * 3_600_000,
            entry_battery: Some(endpoint(22_526, false)),
            exit_battery: Some(endpoint(22_237, false)),
            provenance: SessionProvenance::Merged,
            live_session_id: None,
            automatic_wake: None,
            event_record_id: None,
            target_state: None,
            effective_state: None,
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        };
        let measurement = assess_drain(&session).unwrap();
        assert_eq!(measurement.drain_mwh, 289);
        assert!((measurement.percent_points - 1.00069).abs() < 0.0001);
        assert!((measurement.percent_per_hour - 0.50034).abs() < 0.0001);
        assert_eq!(measurement.direction, DrainDirection::Drain);
        assert!(!measurement.short_session);
        assert!(!measurement.ac_powered);
    }

    #[test]
    fn drain_measurement_marks_zero_charge_and_ac_truthfully() {
        let mut session = SleepSession {
            sleep_unix_ms: 0,
            wake_unix_ms: 10 * 60_000,
            entry_battery: Some(endpoint(22_526, false)),
            exit_battery: Some(endpoint(22_526, false)),
            provenance: SessionProvenance::Live,
            live_session_id: None,
            automatic_wake: None,
            event_record_id: None,
            target_state: None,
            effective_state: None,
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        };
        let zero = assess_drain(&session).unwrap();
        assert_eq!(zero.direction, DrainDirection::NoMeasuredDrop);
        assert!(zero.short_session);

        session.exit_battery = Some(endpoint(22_815, true));
        let charged = assess_drain(&session).unwrap();
        assert_eq!(charged.direction, DrainDirection::Charge);
        assert!(charged.ac_powered);
        assert!(charged.percent_per_hour < 0.0);
    }

    #[test]
    fn rolling_stats_are_energy_weighted_and_exclude_ac_charge_sessions() {
        fn session(end_ms: i64, duration_ms: i64, drop: u32, on_ac: bool) -> SleepSession {
            SleepSession {
                sleep_unix_ms: end_ms - duration_ms,
                wake_unix_ms: end_ms,
                entry_battery: Some(endpoint(20_000, on_ac)),
                exit_battery: Some(endpoint(20_000 - drop, on_ac)),
                provenance: SessionProvenance::Merged,
                live_session_id: None,
                automatic_wake: None,
                event_record_id: None,
                target_state: None,
                effective_state: None,
                wake_source_type: None,
                wake_source_text: None,
                wake_timer_owner: None,
                wake_timer_context: None,
            }
        }
        let sessions = vec![
            session(3_600_000, 3_600_000, 289, false),
            session(7_200_000, 2 * 3_600_000, 289, false),
            session(10_800_000, 3_600_000, 0, true),
        ];
        let stats = rolling_stats(&sessions, 10);
        assert_eq!(stats.total_sessions, 3);
        assert_eq!(stats.sessions_with_battery_data, 3);
        assert_eq!(stats.ac_powered_sessions, 1);
        assert_eq!(stats.included_sessions, 2);
        assert_eq!(stats.total_drain_mwh, 578);
        assert_eq!(stats.total_sleep_ms, 3 * 3_600_000);
        // Session ratios are 1%/h over 1 h and 0.5%/h over 2 h. The
        // duration-weighted result is therefore 2/3%/h while the unweighted
        // mean is 3/4%/h; keeping them distinct prevents short-session bias.
        let weighted = (1.00069 + 2.0 * 0.50034) / 3.0;
        let mean = (1.00069 + 0.50034) / 2.0;
        assert!((stats.weighted_percent_per_hour.unwrap() - weighted).abs() < 0.0001);
        assert!((stats.mean_percent_per_hour.unwrap() - mean).abs() < 0.0001);
    }

    #[test]
    fn rolling_window_uses_most_recent_by_wake_time() {
        let mut base = live_pair("old", 0, 1_000);
        base.extend(live_pair("new", 10_000, 20_000));
        let sessions = rebuild_sessions(&base);
        let stats = rolling_stats(&sessions, 1);
        assert_eq!(stats.total_sessions, 1);
        assert_eq!(stats.total_sleep_ms, 10_000);
        assert_eq!(rolling_stats(&sessions, 0).total_sessions, 0);
    }

    #[test]
    fn journal_append_load_and_event_dedupe_work() {
        let unique = format!(
            "minibook-toolkit-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        let path = dir.join("journal.jsonl");
        let mut journal = SleepJournal::load(&path).unwrap();
        let event = event_record(7, 1_000, 2_000);
        assert!(journal.append_event_session_once(event.clone()).unwrap());
        assert!(!journal.append_event_session_once(event).unwrap());
        drop(journal);

        let loaded = SleepJournal::load(&path).unwrap();
        assert_eq!(loaded.records().len(), 1);
        assert_eq!(loaded.malformed_lines(), 0);
        assert!(loaded.has_event_record(7));

        // Same EventRecordID after a log clear is not a duplicate when the
        // endpoint timestamps differ; composite dedupe preserves that session.
        let mut loaded = loaded;
        assert!(loaded
            .append_event_session_once(event_record(7, 10_000, 20_000))
            .unwrap());
        assert_eq!(loaded.records().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
