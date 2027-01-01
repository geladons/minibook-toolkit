//! Read-only aggregation boundary for the active-battery runtime UI.
//!
//! The settings window renders immutable snapshots. Journal parsing and the
//! cross-product with the sleep journal happen on a short-lived worker; this
//! module performs no system mutation and never imports new event-log data.
//! Sleep intervals come from the durable sleep journal as already recorded —
//! including hibernate-classified sessions, because the machine is not active
//! battery runtime in either low-power state.

use crate::batteryjournal::{
    foreground_power_stats, mode_power_stats, rebuild_sessions, rolling_stats, BatteryJournal,
    BatterySession, ContextPowerStat, RollingBatteryStats,
};
use crate::sleepjournal::SleepJournal;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const RECENT_UI_BATTERY_SESSIONS: usize = 6;

fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Immutable active-battery snapshot rendered by settings.
#[derive(Debug, Clone)]
pub struct BatteryForensicsSnapshot {
    pub journal_path: PathBuf,
    pub malformed_lines: usize,
    pub sessions_total: usize,
    /// Newest first, bounded for UI memory/rendering cost. Includes the open
    /// session when one exists.
    pub recent_sessions: Vec<BatterySession>,
    pub current_session: Option<BatterySession>,
    pub last_completed_session: Option<BatterySession>,
    pub rolling: RollingBatteryStats,
    /// Observational foreground/power correlations across the reconstructed
    /// journal. The UI labels these as context, not per-app watt measurements.
    pub foreground: Vec<ContextPowerStat>,
    /// Same observational weighting grouped by product power mode. This makes
    /// Eco/Normal/Max comparisons possible without claiming causal isolation.
    pub modes: Vec<ContextPowerStat>,
    pub loaded_unix_ms: i64,
}

pub fn load_snapshot(
    battery_journal_path: impl AsRef<Path>,
    sleep_journal_path: impl AsRef<Path>,
) -> Result<BatteryForensicsSnapshot, String> {
    let now = unix_time_ms();
    let battery_journal = BatteryJournal::load(battery_journal_path)?;
    let sleep_journal = SleepJournal::load(sleep_journal_path)?;
    let sleep_intervals: Vec<(i64, i64)> = sleep_journal
        .sessions()
        .into_iter()
        .map(|session| (session.sleep_unix_ms, session.wake_unix_ms))
        .collect();
    let sessions = rebuild_sessions(battery_journal.records(), &sleep_intervals, now);
    let rolling = rolling_stats(&sessions);
    let foreground = foreground_power_stats(&sessions);
    let modes = mode_power_stats(&sessions);
    let current_session = sessions.iter().rev().find(|session| session.open).cloned();
    let last_completed_session = sessions.iter().rev().find(|session| !session.open).cloned();
    let sessions_total = sessions.len();
    let mut recent: Vec<BatterySession> = sessions.into_iter().rev().collect();
    recent.truncate(RECENT_UI_BATTERY_SESSIONS);
    Ok(BatteryForensicsSnapshot {
        journal_path: battery_journal.path().to_path_buf(),
        malformed_lines: battery_journal.malformed_lines(),
        sessions_total,
        recent_sessions: recent,
        current_session,
        last_completed_session,
        rolling,
        foreground,
        modes,
        loaded_unix_ms: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batteryjournal::{BatteryJournalRecord, PowerObservationSource};

    #[test]
    fn snapshot_is_newest_first_and_separates_open_session() {
        let unique = format!(
            "minibook-toolkit-batteryforensics-test-{}-{}",
            std::process::id(),
            unix_time_ms()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let battery_path = dir.join("battery.jsonl");
        let sleep_path = dir.join("sleep.jsonl");
        let battery = crate::batteryjournal::BatteryState {
            percent: Some(90),
            remaining_mwh: Some(26_000),
            max_mwh: Some(28_900),
            on_ac: false,
            charging: false,
            discharging: true,
        };
        crate::batteryjournal::append_record_to_path(
            &battery_path,
            &BatteryJournalRecord::power_state(1_000, false, PowerObservationSource::Monitor, Some(battery)),
        )
        .unwrap();
        let snapshot = load_snapshot(&battery_path, &sleep_path).unwrap();
        assert_eq!(snapshot.sessions_total, 1);
        assert!(snapshot.current_session.is_some());
        assert!(snapshot.last_completed_session.is_none());
        assert_eq!(snapshot.recent_sessions.len(), 1);
        let _ = std::fs::remove_file(&battery_path);
        let _ = std::fs::remove_dir(&dir);
    }
}
