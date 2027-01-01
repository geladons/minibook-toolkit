//! Active-battery runtime monitor.
//!
//! Power-supply state is cheap to read and transitions matter, so the thread
//! checks it at 0.5 Hz. Context that costs more — WMI brightness, foreground
//! process resolution and CPU delta sampling — is collected only while the
//! machine is actually on battery and reduced in memory into one-minute
//! journal records. The monitor never writes raw 10-second samples to disk:
//! the journal is a measurement system, not a growth accident.
//!
//! There is intentionally no UI repaint per minute. A hidden tray application
//! must stay hidden; the settings page loads the durable journal when opened
//! and can render the open-session timer from its start timestamp without
//! waking the whole app once per minute.

use crate::batteryjournal::{
    append_record_to_path, BatteryJournalRecord, BatteryState, MinuteFacts,
    PowerObservationSource, MINUTE_MS, SAMPLE_INTERVAL_MS,
};
use crate::mode::Mode;
use crate::syscontrol;
use crate::sysmon::{self, CpuSampler, WattsDirection};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const POWER_POLL: Duration = Duration::from_millis(2_000);
const CONTEXT_SAMPLE: Duration = Duration::from_millis(SAMPLE_INTERVAL_MS as u64);

fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn minute_bucket(unix_ms: i64) -> i64 {
    unix_ms - unix_ms.rem_euclid(MINUTE_MS)
}

#[derive(Debug, Clone)]
struct ContextSample {
    observed_unix_ms: i64,
    battery: Option<BatteryState>,
    discharge_mw: Option<u32>,
    cpu_percent: Option<f32>,
    brightness_percent: Option<u32>,
    foreground_process: Option<String>,
    mode: Option<String>,
}

/// In-memory reducer for one wall-clock minute. The JSONL record is produced
/// only when the bucket changes or the charger returns; losing at most one
/// unfinished minute in a crash is a deliberate tradeoff against writing every
/// ten seconds forever.
#[derive(Debug)]
struct MinuteAggregate {
    bucket_start_unix_ms: i64,
    samples: u32,
    last_sample_unix_ms: Option<i64>,
    battery: Option<BatteryState>,
    discharge_sum_mw: f64,
    discharge_count: u32,
    discharge_max_mw: Option<u32>,
    cpu_sum_percent: f64,
    cpu_count: u32,
    brightness_sum_percent: f64,
    brightness_count: u32,
    foreground_counts: BTreeMap<String, u32>,
    mode_counts: BTreeMap<String, u32>,
}

impl MinuteAggregate {
    fn new(bucket_start_unix_ms: i64) -> Self {
        Self {
            bucket_start_unix_ms,
            samples: 0,
            last_sample_unix_ms: None,
            battery: None,
            discharge_sum_mw: 0.0,
            discharge_count: 0,
            discharge_max_mw: None,
            cpu_sum_percent: 0.0,
            cpu_count: 0,
            brightness_sum_percent: 0.0,
            brightness_count: 0,
            foreground_counts: BTreeMap::new(),
            mode_counts: BTreeMap::new(),
        }
    }

    fn add(&mut self, sample: &ContextSample) {
        self.samples += 1;
        self.last_sample_unix_ms = Some(
            self.last_sample_unix_ms
                .map_or(sample.observed_unix_ms, |old| old.max(sample.observed_unix_ms)),
        );
        if let Some(state) = sample.battery {
            self.battery = Some(state);
        }
        if let Some(mw) = sample.discharge_mw {
            self.discharge_sum_mw += f64::from(mw);
            self.discharge_count += 1;
            self.discharge_max_mw = Some(
                self.discharge_max_mw.map_or(mw, |old| old.max(mw)),
            );
        }
        if let Some(cpu) = sample.cpu_percent {
            if cpu.is_finite() {
                self.cpu_sum_percent += f64::from(cpu);
                self.cpu_count += 1;
            }
        }
        if let Some(brightness) = sample.brightness_percent {
            self.brightness_sum_percent += f64::from(brightness);
            self.brightness_count += 1;
        }
        if let Some(process) = sample.foreground_process.as_deref() {
            *self.foreground_counts.entry(process.to_owned()).or_insert(0) += 1;
        }
        if let Some(mode) = sample.mode.as_deref() {
            *self.mode_counts.entry(mode.to_owned()).or_insert(0) += 1;
        }
    }

    /// Add one sample. Returns a completed record when the sample belongs to a
    /// new minute bucket; the caller owns flushing that record before mutating
    /// any other state.
    fn add_bucketed(
        aggregate: &mut Option<Self>,
        sample: &ContextSample,
    ) -> Option<MinuteFacts> {
        let bucket = minute_bucket(sample.observed_unix_ms);
        let mut finished = None;
        if aggregate.as_ref().is_none_or(|old| old.bucket_start_unix_ms != bucket) {
            if let Some(old) = aggregate.replace(Self::new(bucket)) {
                finished = Some(old.finish());
            }
        }
        if let Some(current) = aggregate.as_mut() {
            current.add(sample);
        }
        finished
    }

    fn dominant(counts: &BTreeMap<String, u32>) -> Option<String> {
        counts
            .iter()
            .max_by(|(process_a, count_a), (process_b, count_b)| {
                count_a
                    .cmp(count_b)
                    .then_with(|| process_b.cmp(process_a))
            })
            .map(|(process, _)| process.clone())
    }

    fn finish(self) -> MinuteFacts {
        MinuteFacts {
            start_unix_ms: self.bucket_start_unix_ms,
            end_unix_ms: self.bucket_start_unix_ms + MINUTE_MS,
            samples: self.samples,
            last_sample_unix_ms: self.last_sample_unix_ms,
            battery: self.battery,
            avg_discharge_mw: (self.discharge_count > 0).then_some(
                (self.discharge_sum_mw / f64::from(self.discharge_count)) as f32,
            ),
            max_discharge_mw: self.discharge_max_mw,
            avg_cpu_percent: (self.cpu_count > 0)
                .then_some((self.cpu_sum_percent / f64::from(self.cpu_count)) as f32),
            avg_brightness_percent: (self.brightness_count > 0).then_some(
                (self.brightness_sum_percent / f64::from(self.brightness_count)) as f32,
            ),
            dominant_foreground: Self::dominant(&self.foreground_counts),
            mode: Self::dominant(&self.mode_counts),
        }
    }
}

fn append_and_log(path: &std::path::Path, record: BatteryJournalRecord, context: &'static str) {
    if let Err(err) = append_record_to_path(path, &record) {
        crate::logging::log_line(&format!("battery monitor {context} journal append failed: {err}"));
    }
}

fn flush_minute(path: &std::path::Path, aggregate: &mut Option<MinuteAggregate>) {
    if let Some(finished) = aggregate.take() {
        append_and_log(
            path,
            BatteryJournalRecord::minute(finished.finish()),
            "minute",
        );
    }
}

#[cfg(windows)]
fn foreground_process() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        None
    } else {
        crate::appautomate::process_name_for_window(hwnd)
    }
}

#[cfg(not(windows))]
fn foreground_process() -> Option<String> {
    None
}

fn current_mode_label(mode_state: &Arc<Mutex<Option<Mode>>>) -> Option<String> {
    let guard = mode_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // None is meaningful too: the machine is on a foreign/custom scheme rather
    // than one of the three product modes. Store that fact explicitly; unknown
    // startup ordering resolves within the first minute and is noise, not a lie.
    Some(match *guard {
        Some(mode) => mode.slug().to_owned(),
        None => "custom".to_owned(),
    })
}

fn collect_sample(
    status: &sysmon::BatteryStatus,
    cpu: &mut CpuSampler,
    mode_state: &Arc<Mutex<Option<Mode>>>,
) -> ContextSample {
    let discharge_mw = sysmon::watts_display(status).and_then(|(watts, direction)| {
        (direction == WattsDirection::Discharging).then_some((watts * 1000.0).round() as u32)
    });
    ContextSample {
        observed_unix_ms: unix_time_ms(),
        battery: BatteryState::from_status(status),
        discharge_mw,
        cpu_percent: cpu.sample().map(|fraction| fraction * 100.0),
        brightness_percent: syscontrol::read_brightness(),
        foreground_process: foreground_process(),
        mode: current_mode_label(mode_state),
    }
}

fn run(journal_path: PathBuf, mode_state: Arc<Mutex<Option<Mode>>>) {
    let mut cpu = CpuSampler::default();
    let mut last_on_ac: Option<bool> = None;
    let mut aggregate: Option<MinuteAggregate> = None;
    let mut next_context_sample_ms = 0_i64;

    loop {
        let now = unix_time_ms();
        let status = sysmon::read_battery().filter(|status| status.present);
        if let Some(status) = status {
            if last_on_ac != Some(status.on_ac) {
                let source = if last_on_ac.is_none() {
                    PowerObservationSource::Startup
                } else {
                    PowerObservationSource::Monitor
                };
                // A minute that belongs to the battery episode must be durable
                // before the AC close line; ordering is the reconstruction contract.
                if status.on_ac {
                    flush_minute(&journal_path, &mut aggregate);
                }
                append_and_log(
                    &journal_path,
                    BatteryJournalRecord::power_state(
                        now,
                        status.on_ac,
                        source,
                        BatteryState::from_status(&status),
                    ),
                    "power-state",
                );
                last_on_ac = Some(status.on_ac);
                if !status.on_ac {
                    next_context_sample_ms = now;
                }
            }

            if !status.on_ac && now >= next_context_sample_ms {
                let sample = collect_sample(&status, &mut cpu, &mode_state);
                if let Some(finished) = MinuteAggregate::add_bucketed(&mut aggregate, &sample) {
                    append_and_log(
                        &journal_path,
                        BatteryJournalRecord::minute(finished),
                        "minute",
                    );
                }
                next_context_sample_ms = now + CONTEXT_SAMPLE.as_millis() as i64;
            }
        }
        thread::sleep(POWER_POLL);
    }
}

/// Spawn the detached lifetime monitor. The thread has no stop flag because it
/// owns no resources requiring shutdown finalization; process exit terminates
/// it, while every transition/minute record is already durable when written.
pub fn spawn(journal_path: PathBuf, mode_state: Arc<Mutex<Option<Mode>>>) {
    let spawn_result = thread::Builder::new()
        .name("minibook-toolkit-battery-monitor".to_owned())
        .spawn(move || run(journal_path, mode_state));
    if let Err(err) = spawn_result {
        crate::logging::log_line(&format!("battery monitor spawn failed: {err}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(ts: i64, process: &str, watts: u32) -> ContextSample {
        ContextSample {
            observed_unix_ms: ts,
            battery: None,
            discharge_mw: Some(watts),
            cpu_percent: Some(10.0),
            brightness_percent: Some(50),
            foreground_process: Some(process.to_owned()),
            mode: Some("normal".to_owned()),
        }
    }

    #[test]
    fn bucket_boundary_returns_completed_minute() {
        let mut aggregate = None;
        assert!(MinuteAggregate::add_bucketed(&mut aggregate, &sample(1_000, "a.exe", 8_000)).is_none());
        let finished = MinuteAggregate::add_bucketed(&mut aggregate, &sample(MINUTE_MS + 1_000, "b.exe", 10_000));
        let finished = finished.expect("crossing the bucket must finish the first minute");
        assert_eq!(finished.start_unix_ms, 0);
        assert_eq!(finished.end_unix_ms, MINUTE_MS);
        assert_eq!(finished.samples, 1);
        assert_eq!(finished.dominant_foreground.as_deref(), Some("a.exe"));
        assert!((finished.avg_discharge_mw.unwrap() - 8_000.0).abs() < 0.1);
    }

    #[test]
    fn dominant_foreground_is_sample_counted_with_deterministic_ties() {
        let mut minute = MinuteAggregate::new(0);
        minute.add(&sample(1_000, "z.exe", 8_000));
        minute.add(&sample(2_000, "a.exe", 8_000));
        minute.add(&sample(3_000, "z.exe", 8_000));
        let finished = minute.finish();
        assert_eq!(finished.dominant_foreground.as_deref(), Some("z.exe"));
    }

    #[test]
    fn absent_context_stays_absent_not_zero() {
        let mut minute = MinuteAggregate::new(0);
        minute.add(&ContextSample {
            observed_unix_ms: 1_000,
            battery: None,
            discharge_mw: None,
            cpu_percent: None,
            brightness_percent: None,
            foreground_process: None,
            mode: None,
        });
        let finished = minute.finish();
        assert_eq!(finished.avg_discharge_mw, None);
        assert_eq!(finished.avg_cpu_percent, None);
        assert_eq!(finished.avg_brightness_percent, None);
        assert_eq!(finished.dominant_foreground, None);
    }
    #[test]
    fn dominant_foreground_tie_is_deterministic_lexicographic_minimum() {
        let mut minute = MinuteAggregate::new(0);
        minute.add(&sample(1_000, "z.exe", 8_000));
        minute.add(&sample(2_000, "a.exe", 8_000));
        let finished = minute.finish();
        assert_eq!(finished.dominant_foreground.as_deref(), Some("a.exe"));
    }

}
