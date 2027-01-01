//! Append-only active-battery runtime journal and discharge mathematics.
//!
//! The sleep journal answers "what happened while the machine was asleep?".
//! This journal answers the complementary question: "what happened after the
//! charger was unplugged while the machine was actually in use?".
//!
//! The format is deliberately event-sourced:
//!
//! * power-supply observations are appended as soon as the monitor sees an
//!   AC/battery transition (and once at process startup);
//! * high-frequency telemetry is reduced in memory into one-minute aggregate
//!   records, so a year of use does not become a second-resolution JSONL swamp;
//! * reconstruction never rewrites history. Missing application coverage is
//!   measured and shown as uncertainty instead of silently treating the app as
//!   omniscient.
//!
//! Power-impact attribution is deliberately honest: foreground executable,
//! brightness, CPU utilisation, product mode and whole-system discharge watts
//! are recorded as simultaneous observations. They support correlation — "the
//! machine averaged 11 W while this app was in front" — not fake per-app
//! watt measurements, which Windows hardware does not expose.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const BATTERY_JOURNAL_VERSION: u32 = 1;
pub const BATTERY_JOURNAL_FILE_NAME: &str = "battery-journal.jsonl";
pub const MINUTE_MS: i64 = 60_000;
/// Nominal context-sample spacing represented by one journal minute. Coverage
/// is estimated from sample count, not from the whole minute bucket: one sample
/// at minute edge must not become sixty seconds of fake observation.
pub const SAMPLE_INTERVAL_MS: i64 = 10_000;
/// Very short sessions are shown as activity but excluded from the weighted
/// discharge-rate baseline: firmware capacity quantization dominates them.
pub const MIN_MEASURED_ACTIVE_MS: i64 = 10 * 60_000;

/// Process-local serializer for complete JSONL lines. The battery monitor is
/// normally the only writer, but tests and future repair tooling must not be
/// able to interleave partial lines with it.
static JOURNAL_APPEND_LOCK: Mutex<()> = Mutex::new(());

pub fn default_journal_path() -> PathBuf {
    crate::config::default_config_dir().join(BATTERY_JOURNAL_FILE_NAME)
}

/// Battery facts at one observation instant. Unlike the sleep journal's
/// endpoint type this carries the integer percent as well: active-runtime UX
/// thinks in percent, while capacity registers provide the finer measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_mwh: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_mwh: Option<u32>,
    pub on_ac: bool,
    pub charging: bool,
    pub discharging: bool,
}

impl BatteryState {
    pub fn from_status(status: &crate::sysmon::BatteryStatus) -> Option<Self> {
        if !status.present {
            return None;
        }
        Some(Self {
            percent: status.percent,
            remaining_mwh: status.remaining_mwh,
            max_mwh: status.max_mwh,
            on_ac: status.on_ac,
            charging: status.charging,
            discharging: status.discharging,
        })
    }
}

/// Why a power-state line exists. `startup` means the machine may already have
/// been on battery before the application started, so the session start is an
/// observation boundary rather than the physical unplug instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerObservationSource {
    Startup,
    Monitor,
}

/// One-minute reduction of live context while the machine was on battery.
/// `dominant_foreground` is the executable seen most often during that minute,
/// never a path and never a claim that the process consumed the measured watts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MinuteFacts {
    pub start_unix_ms: i64,
    pub end_unix_ms: i64,
    pub samples: u32,
    /// Wall-clock timestamp of the newest sample reduced into this minute.
    /// `end_unix_ms` remains the bucket boundary used for coverage/coverage
    /// gaps; this optional additive field is the honest endpoint timestamp for
    /// capacity-drop chains, especially when the charger returns mid-minute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sample_unix_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<BatteryState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_discharge_mw: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_discharge_mw: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_cpu_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_brightness_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dominant_foreground: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

impl MinuteFacts {
    pub fn duration_ms(&self) -> i64 {
        (self.end_unix_ms - self.start_unix_ms).max(0)
    }

    /// Estimated awake-observation span represented by this aggregate. The
    /// monitor samples approximately every ten seconds; the cap prevents a
    /// corrupt or hand-written record with excess samples from covering more
    /// than its minute bucket.
    pub fn observed_coverage_ms(&self) -> i64 {
        self.duration_ms()
            .min(i64::from(self.samples) * SAMPLE_INTERVAL_MS)
            .max(0)
    }
}

/// One append-only battery-journal record. `kind` and `v` are explicit in
/// every line so schema evolution remains additive and mixed-version files are
/// diagnosable. Timestamps are Unix milliseconds UTC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BatteryJournalRecord {
    PowerState {
        v: u32,
        observed_unix_ms: i64,
        on_ac: bool,
        source: PowerObservationSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        battery: Option<BatteryState>,
    },
    Minute {
        v: u32,
        start_unix_ms: i64,
        end_unix_ms: i64,
        samples: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_sample_unix_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        battery: Option<BatteryState>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avg_discharge_mw: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_discharge_mw: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avg_cpu_percent: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avg_brightness_percent: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dominant_foreground: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
}

impl BatteryJournalRecord {
    pub fn power_state(
        observed_unix_ms: i64,
        on_ac: bool,
        source: PowerObservationSource,
        battery: Option<BatteryState>,
    ) -> Self {
        Self::PowerState {
            v: BATTERY_JOURNAL_VERSION,
            observed_unix_ms,
            on_ac,
            source,
            battery,
        }
    }

    pub fn minute(facts: MinuteFacts) -> Self {
        Self::Minute {
            v: BATTERY_JOURNAL_VERSION,
            start_unix_ms: facts.start_unix_ms,
            end_unix_ms: facts.end_unix_ms,
            samples: facts.samples,
            last_sample_unix_ms: facts.last_sample_unix_ms,
            battery: facts.battery,
            avg_discharge_mw: facts.avg_discharge_mw,
            max_discharge_mw: facts.max_discharge_mw,
            avg_cpu_percent: facts.avg_cpu_percent,
            avg_brightness_percent: facts.avg_brightness_percent,
            dominant_foreground: facts.dominant_foreground,
            mode: facts.mode,
        }
    }

    pub fn as_minute(&self) -> Option<MinuteFacts> {
        match self {
            Self::Minute {
                start_unix_ms,
                end_unix_ms,
                samples,
                last_sample_unix_ms,
                battery,
                avg_discharge_mw,
                max_discharge_mw,
                avg_cpu_percent,
                avg_brightness_percent,
                dominant_foreground,
                mode,
                ..
            } => Some(MinuteFacts {
                start_unix_ms: *start_unix_ms,
                end_unix_ms: *end_unix_ms,
                samples: *samples,
                last_sample_unix_ms: *last_sample_unix_ms,
                battery: *battery,
                avg_discharge_mw: *avg_discharge_mw,
                max_discharge_mw: *max_discharge_mw,
                avg_cpu_percent: *avg_cpu_percent,
                avg_brightness_percent: *avg_brightness_percent,
                dominant_foreground: dominant_foreground.clone(),
                mode: mode.clone(),
            }),
            _ => None,
        }
    }
}

/// Reconstructed charger-unplugged interval. `open` means the newest durable
/// power state is still battery. `unobserved_awake_ms` is the crucial honesty
/// field: time for which the application has no telemetry and no sleep-session
/// explanation. It is excluded from rate denominators rather than pretending
/// the machine was active or asleep.
#[derive(Debug, Clone, PartialEq)]
pub struct BatterySession {
    pub start_unix_ms: i64,
    pub end_unix_ms: Option<i64>,
    pub open: bool,
    pub start_approximate: bool,
    /// True when the charger return itself was not observed live and the first
    /// later AC observation is only an upper bound for the physical end.
    pub end_approximate: bool,
    pub start_battery: Option<BatteryState>,
    pub last_battery: Option<BatteryState>,
    pub minutes: Vec<MinuteFacts>,
    pub wall_ms: i64,
    pub sleep_ms: i64,
    pub unobserved_awake_ms: i64,
    pub active_observed_ms: i64,
    pub coverage_ratio: Option<f64>,
    pub drained_mwh: Option<u32>,
    pub drained_percent_points: Option<f64>,
    pub capacity_percent_points: Option<f64>,
    /// Capacity drop measured only across contiguous observed minute chains.
    /// These fields deliberately exclude app-coverage gaps: unlike endpoint
    /// drain, they cannot charge energy used while the app was absent against
    /// the observed active-time denominator.
    pub measured_drop_ms: i64,
    pub measured_drained_mwh: Option<u32>,
    pub measured_drained_percent_points: Option<f64>,
    pub measured_capacity_percent_points: Option<f64>,
    pub avg_discharge_w: Option<f64>,
    pub max_discharge_w: Option<f64>,
    pub observed_energy_wh: Option<f64>,
    pub avg_cpu_percent: Option<f64>,
    pub avg_brightness_percent: Option<f64>,
    pub active_percent_per_hour: Option<f64>,
}

impl BatterySession {
    pub fn end_bound_unix_ms(&self, now_unix_ms: i64) -> i64 {
        self.end_unix_ms.unwrap_or(now_unix_ms).max(self.start_unix_ms)
    }

    pub fn is_measured_rate_candidate(&self) -> bool {
        self.measured_drop_ms >= MIN_MEASURED_ACTIVE_MS
            && self
                .measured_capacity_percent_points
                .or(self.measured_drained_percent_points)
                .is_some_and(|drop| drop > 0.0)
    }
}

#[derive(Debug)]
struct SessionBuilder {
    start_unix_ms: i64,
    start_approximate: bool,
    start_battery: Option<BatteryState>,
    last_battery: Option<BatteryState>,
    minutes: Vec<MinuteFacts>,
}

fn overlap_ms(a_start: i64, a_end: i64, b_start: i64, b_end: i64) -> i64 {
    (a_end.min(b_end) - a_start.max(b_start)).max(0)
}

fn merge_intervals(mut intervals: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    intervals.retain(|(start, end)| end > start);
    intervals.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (start, end) in intervals {
        if let Some((_, last_end)) = merged.last_mut() {
            if start <= *last_end {
                *last_end = (*last_end).max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

fn total_overlap_with_intervals(start: i64, end: i64, intervals: &[(i64, i64)]) -> i64 {
    intervals
        .iter()
        .map(|(other_start, other_end)| overlap_ms(start, end, *other_start, *other_end))
        .sum()
}

#[derive(Debug, Clone, Copy)]
struct OrderedBatteryObservation {
    minute_start: Option<i64>,
    observation_unix_ms: i64,
    state: BatteryState,
}

fn positive_u32_delta(before: Option<u32>, after: Option<u32>) -> Option<u32> {
    match (before, after) {
        (Some(before), Some(after)) if before > after => Some(before - after),
        _ => None,
    }
}

fn positive_percent_delta(before: Option<u8>, after: Option<u8>) -> Option<f64> {
    match (before, after) {
        (Some(before), Some(after)) if before > after => Some(f64::from(before - after)),
        _ => None,
    }
}

/// Measure capacity drop only where both neighboring endpoints were actually
/// observed. A restart/sleep gap breaks the chain: the unknown drop inside the
/// gap remains in total session drain but is never attributed to observed
/// active runtime. Minutes that merely overlap a durable sleep interval are
/// excluded as endpoints too, because one aggregate battery value cannot
/// separate pre-sleep active drain from sleep drain. This conservative gap is
/// the core anti-fake-precision invariant of the active-battery journal.
fn measured_drop_facts(
    session_start: i64,
    start_battery: Option<BatteryState>,
    minutes: &[MinuteFacts],
    sleep_intervals: &[(i64, i64)],
) -> (i64, Option<u32>, Option<f64>, Option<f64>) {
    let mut ordered: Vec<OrderedBatteryObservation> = Vec::new();
    if let Some(state) = start_battery {
        if !state.on_ac {
            ordered.push(OrderedBatteryObservation {
                minute_start: None,
                observation_unix_ms: session_start,
                state,
            });
        }
    }
    let mut sorted_minutes: Vec<&MinuteFacts> = minutes.iter().collect();
    sorted_minutes.sort_by_key(|minute| minute.start_unix_ms);
    for minute in sorted_minutes {
        if let Some(state) = minute.battery {
            let overlaps_sleep = sleep_intervals.iter().any(|(sleep_start, sleep_end)| {
                overlap_ms(
                    minute.start_unix_ms,
                    minute.end_unix_ms,
                    *sleep_start,
                    *sleep_end,
                ) > 0
            });
            if !state.on_ac && !overlaps_sleep {
                // v1 files written before the additive field existed use the
                // minute boundary as their quantized endpoint. New records carry
                // the real final sample instant; out-of-bucket manual/corrupt
                // values are rejected back to that conservative fallback.
                let observation_unix_ms = minute
                    .last_sample_unix_ms
                    .filter(|timestamp| {
                        *timestamp >= minute.start_unix_ms && *timestamp <= minute.end_unix_ms
                    })
                    .unwrap_or(minute.end_unix_ms);
                ordered.push(OrderedBatteryObservation {
                    minute_start: Some(minute.start_unix_ms),
                    observation_unix_ms,
                    state,
                });
            }
        }
    }
    if ordered.len() < 2 {
        return (0, None, None, None);
    }

    fn contiguous(chain_start: i64, before: OrderedBatteryObservation, after: OrderedBatteryObservation) -> bool {
        match (before.minute_start, after.minute_start) {
            (Some(before_start), Some(after_start)) => after_start == before_start + MINUTE_MS,
            // The unplug/startup observation can join the first minute chain only
            // when that minute is the bucket containing the observation boundary.
            (None, Some(after_start)) => after_start < chain_start + MINUTE_MS,
            _ => false,
        }
    }

    let mut measured_ms = 0_i64;
    let mut drop_mwh_total = 0_u32;
    let mut drop_mwh_any = false;
    let mut drop_percent_total = 0.0_f64;
    let mut drop_percent_any = false;
    let mut max_mwh: Option<u32> = None;
    let mut segment_start: Option<OrderedBatteryObservation> = None;
    let mut previous: Option<OrderedBatteryObservation> = None;
    let mut segment_ms = 0_i64;

    fn close_segment(
        segment_start: Option<OrderedBatteryObservation>,
        previous: Option<OrderedBatteryObservation>,
        segment_ms: i64,
        measured_ms: &mut i64,
        drop_mwh_total: &mut u32,
        drop_mwh_any: &mut bool,
        drop_percent_total: &mut f64,
        drop_percent_any: &mut bool,
        max_mwh: &mut Option<u32>,
    ) {
        let (Some(start), Some(end)) = (segment_start, previous) else {
            return;
        };
        if segment_ms <= 0 {
            return;
        }
        *measured_ms += segment_ms;
        if let Some(drop) = positive_u32_delta(start.state.remaining_mwh, end.state.remaining_mwh) {
            *drop_mwh_total = drop_mwh_total.saturating_add(drop);
            *drop_mwh_any = true;
        }
        if let Some(drop) = positive_percent_delta(start.state.percent, end.state.percent) {
            *drop_percent_total += drop;
            *drop_percent_any = true;
        }
        *max_mwh = max_mwh.or(start.state.max_mwh).or(end.state.max_mwh);
    }

    for observation in ordered {
        if let Some(before) = previous {
            if contiguous(session_start, before, observation) {
                let span = observation.observation_unix_ms - before.observation_unix_ms;
                if span > 0 && span <= 2 * MINUTE_MS {
                    segment_ms += span;
                } else {
                    close_segment(
                        segment_start,
                        previous,
                        segment_ms,
                        &mut measured_ms,
                        &mut drop_mwh_total,
                        &mut drop_mwh_any,
                        &mut drop_percent_total,
                        &mut drop_percent_any,
                        &mut max_mwh,
                    );
                    segment_start = Some(observation);
                    segment_ms = 0;
                }
            } else {
                close_segment(
                    segment_start,
                    previous,
                    segment_ms,
                    &mut measured_ms,
                    &mut drop_mwh_total,
                    &mut drop_mwh_any,
                    &mut drop_percent_total,
                    &mut drop_percent_any,
                    &mut max_mwh,
                );
                segment_start = Some(observation);
                segment_ms = 0;
            }
        } else {
            segment_start = Some(observation);
            segment_ms = 0;
        }
        previous = Some(observation);
    }
    close_segment(
        segment_start,
        previous,
        segment_ms,
        &mut measured_ms,
        &mut drop_mwh_total,
        &mut drop_mwh_any,
        &mut drop_percent_total,
        &mut drop_percent_any,
        &mut max_mwh,
    );

    let measured_drained_mwh = drop_mwh_any.then_some(drop_mwh_total);
    let measured_drained_percent_points = drop_percent_any.then_some(drop_percent_total);
    let measured_capacity_percent_points = measured_drained_mwh.and_then(|drop| {
        max_mwh.and_then(|max| (max > 0).then_some(drop as f64 * 100.0 / f64::from(max)))
    });
    (
        measured_ms,
        measured_drained_mwh,
        measured_drained_percent_points,
        measured_capacity_percent_points,
    )
}

fn finish_session(
    builder: SessionBuilder,
    end_unix_ms: Option<i64>,
    end_approximate: bool,
    now_unix_ms: i64,
    sleep_intervals: &[(i64, i64)],
) -> BatterySession {
    let end_bound = end_unix_ms.unwrap_or(now_unix_ms).max(builder.start_unix_ms);
    let wall_ms = (end_bound - builder.start_unix_ms).max(0);
    let merged_sleep = merge_intervals(sleep_intervals.to_vec());
    let sleep_ms = total_overlap_with_intervals(builder.start_unix_ms, end_bound, &merged_sleep);
    let awake_ms = (wall_ms - sleep_ms).max(0);

    // Minute buckets are aggregation containers, not proof that the whole
    // minute was observed. A minute with one edge sample contributes roughly
    // one sample interval; a full minute contributes at most its bucket length.
    // Sleep is subtracted once at session level, while missing samples inside a
    // sleep-crossing minute naturally reduce that minute's coverage.
    let observed_minute_ms: i64 = builder
        .minutes
        .iter()
        .map(|minute| minute.observed_coverage_ms())
        .sum();
    let active_observed_ms = observed_minute_ms.min(awake_ms);
    let unobserved_awake_ms = (awake_ms - active_observed_ms).max(0);
    let coverage_ratio = if awake_ms > 0 {
        Some((active_observed_ms as f64 / awake_ms as f64).clamp(0.0, 1.0))
    } else {
        None
    };

    let last_battery = builder.last_battery.or(builder.start_battery);
    let drained_mwh = match (builder.start_battery, last_battery) {
        (Some(start), Some(end)) => match (start.remaining_mwh, end.remaining_mwh) {
            (Some(start_mwh), Some(end_mwh)) if start_mwh > end_mwh => Some(start_mwh - end_mwh),
            _ => None,
        },
        _ => None,
    };
    let drained_percent_points = match (builder.start_battery, last_battery) {
        (Some(start), Some(end)) => match (start.percent, end.percent) {
            (Some(start_percent), Some(end_percent)) if start_percent > end_percent => {
                Some(f64::from(start_percent - end_percent))
            }
            _ => None,
        },
        _ => None,
    };
    let capacity_percent_points = match (builder.start_battery, drained_mwh) {
        (Some(start), Some(drop_mwh)) => start.max_mwh.and_then(|max_mwh| {
            (max_mwh > 0).then_some(drop_mwh as f64 * 100.0 / f64::from(max_mwh))
        }),
        _ => None,
    };

    let mut watt_weighted = 0.0_f64;
    let mut watt_weight = 0.0_f64;
    let mut max_watts: Option<f64> = None;
    let mut energy_wh = 0.0_f64;
    let mut energy_any = false;
    let mut cpu_weighted = 0.0_f64;
    let mut cpu_weight = 0.0_f64;
    let mut brightness_weighted = 0.0_f64;
    let mut brightness_weight = 0.0_f64;
    for minute in &builder.minutes {
        let samples = f64::from(minute.samples.max(1));
        if let Some(avg_mw) = minute.avg_discharge_mw {
            if avg_mw.is_finite() && avg_mw >= 0.0 {
                let avg_w = f64::from(avg_mw) / 1000.0;
                watt_weighted += avg_w * samples;
                watt_weight += samples;
                let observed_ms = minute.observed_coverage_ms() as f64;
                if observed_ms > 0.0 {
                    energy_wh += avg_w * observed_ms / 3_600_000.0;
                    energy_any = true;
                }
            }
        }
        if let Some(max_mw) = minute.max_discharge_mw {
            let watts = f64::from(max_mw) / 1000.0;
            max_watts = Some(max_watts.map_or(watts, |old: f64| old.max(watts)));
        }
        if let Some(cpu) = minute.avg_cpu_percent {
            if cpu.is_finite() {
                cpu_weighted += f64::from(cpu) * samples;
                cpu_weight += samples;
            }
        }
        if let Some(brightness) = minute.avg_brightness_percent {
            if brightness.is_finite() {
                brightness_weighted += f64::from(brightness) * samples;
                brightness_weight += samples;
            }
        }
    }

    let (
        measured_drop_ms,
        measured_drained_mwh,
        measured_drained_percent_points,
        measured_capacity_percent_points,
    ) = measured_drop_facts(
        builder.start_unix_ms,
        builder.start_battery,
        &builder.minutes,
        &merged_sleep,
    );
    let measured_hours = measured_drop_ms as f64 / 3_600_000.0;
    let active_percent_per_hour = if measured_drop_ms >= MIN_MEASURED_ACTIVE_MS && measured_hours > 0.0 {
        measured_capacity_percent_points
            .or(measured_drained_percent_points)
            .filter(|drop| *drop > 0.0)
            .map(|drop| drop / measured_hours)
    } else {
        None
    };

    BatterySession {
        start_unix_ms: builder.start_unix_ms,
        end_unix_ms,
        open: end_unix_ms.is_none(),
        start_approximate: builder.start_approximate,
        end_approximate,
        start_battery: builder.start_battery,
        last_battery,
        minutes: builder.minutes,
        wall_ms,
        sleep_ms,
        unobserved_awake_ms,
        active_observed_ms,
        coverage_ratio,
        drained_mwh,
        drained_percent_points,
        capacity_percent_points,
        measured_drop_ms,
        measured_drained_mwh,
        measured_drained_percent_points,
        measured_capacity_percent_points,
        avg_discharge_w: (watt_weight > 0.0).then_some(watt_weighted / watt_weight),
        max_discharge_w: max_watts,
        observed_energy_wh: energy_any.then_some(energy_wh),
        avg_cpu_percent: (cpu_weight > 0.0).then_some(cpu_weighted / cpu_weight),
        avg_brightness_percent: (brightness_weight > 0.0).then_some(brightness_weighted / brightness_weight),
        active_percent_per_hour,
    }
}

/// Reconstruct battery sessions from append-only records. Consecutive battery
/// observations are ONE session even across application restarts; that is the
/// only defensible interpretation of the durable facts. If the user plugged in
/// and unplugged again while the application was not running, the missing
/// coverage remains visible as unobserved time rather than becoming fake
/// precision.
pub fn rebuild_sessions(
    records: &[BatteryJournalRecord],
    sleep_intervals: &[(i64, i64)],
    now_unix_ms: i64,
) -> Vec<BatterySession> {
    let mut sessions = Vec::new();
    let mut open: Option<SessionBuilder> = None;

    for record in records {
        match record {
            BatteryJournalRecord::PowerState {
                observed_unix_ms,
                on_ac,
                source,
                battery,
                ..
            } => {
                if *on_ac {
                    if let Some(builder) = open.take() {
                        sessions.push(finish_session(
                            builder,
                            Some(*observed_unix_ms),
                            *source == PowerObservationSource::Startup,
                            now_unix_ms,
                            sleep_intervals,
                        ));
                    }
                } else if let Some(builder) = open.as_mut() {
                    if let Some(state) = battery {
                        builder.last_battery = Some(*state);
                    }
                } else {
                    open = Some(SessionBuilder {
                        start_unix_ms: *observed_unix_ms,
                        start_approximate: *source == PowerObservationSource::Startup,
                        start_battery: *battery,
                        last_battery: *battery,
                        minutes: Vec::new(),
                    });
                }
            }
            BatteryJournalRecord::Minute {
                start_unix_ms, ..
            } => {
                if let Some(builder) = open.as_mut() {
                    if let Some(minute) = record.as_minute() {
                        // Manual/corrupt files can contain out-of-order minutes. Keep
                        // only lines that belong after this session start; boundary
                        // overlap is clamped during coverage computation.
                        if minute.end_unix_ms > builder.start_unix_ms && *start_unix_ms >= builder.start_unix_ms - MINUTE_MS {
                            if let Some(state) = minute.battery {
                                builder.last_battery = Some(state);
                            }
                            builder.minutes.push(minute);
                        }
                    }
                }
            }
        }
    }

    if let Some(builder) = open.take() {
        sessions.push(finish_session(builder, None, false, now_unix_ms, sleep_intervals));
    }
    sessions.sort_by_key(|session| session.start_unix_ms);
    sessions
}

/// Rolling active-discharge statistics. The weighted rate is total measured
/// capacity points divided by total measured ACTIVE hours across qualifying
/// sessions; averaging per-session rates would overweight short noisy runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RollingBatteryStats {
    pub sessions_total: usize,
    pub measured_sessions: usize,
    pub total_active_ms: i64,
    pub total_sleep_ms: i64,
    pub total_unobserved_awake_ms: i64,
    pub weighted_active_percent_per_hour: Option<f64>,
    pub avg_discharge_w: Option<f64>,
    pub total_observed_energy_wh: Option<f64>,
}

pub fn rolling_stats(sessions: &[BatterySession]) -> RollingBatteryStats {
    let mut stats = RollingBatteryStats {
        sessions_total: sessions.len(),
        ..RollingBatteryStats::default()
    };
    let mut drop_total = 0.0_f64;
    let mut measured_drop_ms = 0_i64;
    let mut watt_weighted = 0.0_f64;
    let mut watt_weight = 0.0_f64;
    let mut energy_total = 0.0_f64;
    let mut energy_any = false;

    for session in sessions {
        stats.total_active_ms += session.active_observed_ms;
        stats.total_sleep_ms += session.sleep_ms;
        stats.total_unobserved_awake_ms += session.unobserved_awake_ms;
        if let Some(watts) = session.avg_discharge_w {
            let weight = (session.active_observed_ms.max(1)) as f64;
            watt_weighted += watts * weight;
            watt_weight += weight;
        }
        if let Some(energy) = session.observed_energy_wh {
            energy_total += energy;
            energy_any = true;
        }
        if session.is_measured_rate_candidate() {
            if let Some(drop) = session
                .measured_capacity_percent_points
                .or(session.measured_drained_percent_points)
            {
                stats.measured_sessions += 1;
                drop_total += drop;
                measured_drop_ms += session.measured_drop_ms;
            }
        }
    }

    if measured_drop_ms > 0 && drop_total > 0.0 {
        stats.weighted_active_percent_per_hour =
            Some(drop_total / (measured_drop_ms as f64 / 3_600_000.0));
    }
    stats.avg_discharge_w = (watt_weight > 0.0).then_some(watt_weighted / watt_weight);
    stats.total_observed_energy_wh = energy_any.then_some(energy_total);
    stats
}

/// Observational context summary. These are NOT per-app/per-mode watt
/// measurements: a minute's whole-system power is associated with the context
/// dominant in the same minute. The UI must label it as correlation/context,
/// never as attribution truth.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextPowerStat {
    pub label: String,
    pub observed_ms: i64,
    pub minutes: usize,
    pub avg_discharge_w: Option<f64>,
    pub avg_cpu_percent: Option<f64>,
    pub avg_brightness_percent: Option<f64>,
}

fn context_power_stats(
    sessions: &[BatterySession],
    key: impl Fn(&MinuteFacts) -> Option<&str>,
) -> Vec<ContextPowerStat> {
    #[derive(Default)]
    struct Acc {
        observed_ms: i64,
        minutes: usize,
        watt_weighted: f64,
        watt_weight: f64,
        cpu_weighted: f64,
        cpu_weight: f64,
        brightness_weighted: f64,
        brightness_weight: f64,
    }

    let mut by_label: BTreeMap<String, Acc> = BTreeMap::new();
    for session in sessions {
        for minute in &session.minutes {
            let Some(label) = key(minute) else {
                continue;
            };
            let observed_ms = minute.observed_coverage_ms();
            if observed_ms <= 0 {
                continue;
            }
            let duration = observed_ms as f64;
            let acc = by_label.entry(label.to_owned()).or_default();
            acc.observed_ms += observed_ms;
            acc.minutes += 1;
            if let Some(watts) = minute.avg_discharge_mw {
                if watts.is_finite() && watts >= 0.0 {
                    acc.watt_weighted += f64::from(watts) / 1000.0 * duration;
                    acc.watt_weight += duration;
                }
            }
            if let Some(cpu) = minute.avg_cpu_percent {
                if cpu.is_finite() {
                    acc.cpu_weighted += f64::from(cpu) * duration;
                    acc.cpu_weight += duration;
                }
            }
            if let Some(brightness) = minute.avg_brightness_percent {
                if brightness.is_finite() {
                    acc.brightness_weighted += f64::from(brightness) * duration;
                    acc.brightness_weight += duration;
                }
            }
        }
    }

    let mut out: Vec<ContextPowerStat> = by_label
        .into_iter()
        .map(|(label, acc)| ContextPowerStat {
            label,
            observed_ms: acc.observed_ms,
            minutes: acc.minutes,
            avg_discharge_w: (acc.watt_weight > 0.0).then_some(acc.watt_weighted / acc.watt_weight),
            avg_cpu_percent: (acc.cpu_weight > 0.0).then_some(acc.cpu_weighted / acc.cpu_weight),
            avg_brightness_percent: (acc.brightness_weight > 0.0)
                .then_some(acc.brightness_weighted / acc.brightness_weight),
        })
        .collect();
    out.sort_by(|a, b| b.observed_ms.cmp(&a.observed_ms).then_with(|| a.label.cmp(&b.label)));
    out
}

pub fn foreground_power_stats(sessions: &[BatterySession]) -> Vec<ContextPowerStat> {
    context_power_stats(sessions, |minute| minute.dominant_foreground.as_deref())
}

pub fn mode_power_stats(sessions: &[BatterySession]) -> Vec<ContextPowerStat> {
    context_power_stats(sessions, |minute| minute.mode.as_deref())
}

/// Loaded journal plus non-fatal structural diagnostics. Malformed lines never
/// invalidate the rest of an append-only file.
#[derive(Debug)]
pub struct BatteryJournal {
    path: PathBuf,
    records: Vec<BatteryJournalRecord>,
    malformed_lines: usize,
}

/// Append one complete JSONL record and flush it. Transition records are rare;
/// minute records are bounded at one per minute, so `sync_data` is deliberate
/// durability rather than a hot-loop fsync.
pub fn append_record_to_path(
    path: impl AsRef<Path>,
    record: &BatteryJournalRecord,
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
        .map_err(|err| format!("serialize battery journal record: {err}"))?;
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

impl BatteryJournal {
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

    pub fn records(&self) -> &[BatteryJournalRecord] {
        &self.records
    }

    pub fn malformed_lines(&self) -> usize {
        self.malformed_lines
    }
}

pub fn parse_journal_text(text: &str) -> (Vec<BatteryJournalRecord>, usize) {
    let mut records = Vec::new();
    let mut malformed = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<BatteryJournalRecord>(line) {
            Ok(record) => records.push(record),
            Err(_) => malformed += 1,
        }
    }
    (records, malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(percent: u8, remaining_mwh: u32) -> BatteryState {
        BatteryState {
            percent: Some(percent),
            remaining_mwh: Some(remaining_mwh),
            max_mwh: Some(28_900),
            on_ac: false,
            charging: false,
            discharging: true,
        }
    }

    fn ac_state(percent: u8, remaining_mwh: u32) -> BatteryState {
        BatteryState {
            percent: Some(percent),
            remaining_mwh: Some(remaining_mwh),
            max_mwh: Some(28_900),
            on_ac: true,
            charging: true,
            discharging: false,
        }
    }

    fn power(ms: i64, on_ac: bool, source: PowerObservationSource, battery: Option<BatteryState>) -> BatteryJournalRecord {
        BatteryJournalRecord::power_state(ms, on_ac, source, battery)
    }

    fn minute(start: i64, mw: f32, process: &str) -> BatteryJournalRecord {
        BatteryJournalRecord::minute(MinuteFacts {
            start_unix_ms: start,
            end_unix_ms: start + MINUTE_MS,
            samples: 6,
            last_sample_unix_ms: None,
            battery: Some(state(80, 23_000)),
            avg_discharge_mw: Some(mw),
            max_discharge_mw: Some((mw * 1.2) as u32),
            avg_cpu_percent: Some(20.0),
            avg_brightness_percent: Some(60.0),
            dominant_foreground: Some(process.to_owned()),
            mode: Some("normal".to_owned()),
        })
    }

    #[test]
    fn jsonl_roundtrip_and_malformed_tail() {
        let a = power(1_000, false, PowerObservationSource::Monitor, Some(state(90, 26_000)));
        let b = minute(60_000, 8_000.0, "browser.exe");
        let text = format!(
            "{}\n{}\n{{not json\n",
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        let (records, malformed) = parse_journal_text(&text);
        assert_eq!(records.len(), 2);
        assert_eq!(malformed, 1);
        assert_eq!(records[0], a);
        assert_eq!(records[1], b);
    }

    #[test]
    fn consecutive_battery_observations_continue_one_session_across_restart() {
        let records = vec![
            power(10_000, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            power(20_000, false, PowerObservationSource::Startup, Some(state(89, 25_700))),
        ];
        let sessions = rebuild_sessions(&records, &[], 30_000);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].start_unix_ms, 10_000);
        assert!(!sessions[0].start_approximate);
        assert!(sessions[0].open);
        assert_eq!(sessions[0].last_battery.unwrap().percent, Some(89));
    }

    #[test]
    fn ac_transition_closes_session_and_next_unplug_opens_new_one() {
        let records = vec![
            power(10_000, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            power(70_000, true, PowerObservationSource::Monitor, Some(ac_state(90, 26_000))),
            power(100_000, false, PowerObservationSource::Monitor, Some(state(91, 26_300))),
        ];
        let sessions = rebuild_sessions(&records, &[], 120_000);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].end_unix_ms, Some(70_000));
        assert!(!sessions[0].open);
        assert_eq!(sessions[1].start_unix_ms, 100_000);
        assert!(sessions[1].open);
    }

    #[test]
    fn startup_battery_start_is_honestly_approximate() {
        let records = vec![power(10_000, false, PowerObservationSource::Startup, Some(state(90, 26_000)))];
        let sessions = rebuild_sessions(&records, &[], 20_000);
        assert!(sessions[0].start_approximate);
    }

    #[test]
    fn drain_uses_last_on_battery_state_not_charging_ac_endpoint() {
        let start_ms = 60_000;
        let records = vec![
            power(start_ms, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            minute(60_000, 8_000.0, "browser.exe"),
            power(20 * 60_000, true, PowerObservationSource::Monitor, Some(ac_state(91, 26_100))),
        ];
        let sessions = rebuild_sessions(&records, &[], 21 * 60_000);
        assert_eq!(sessions.len(), 1);
        // The AC endpoint must not overwrite the last discharging observation.
        assert_eq!(sessions[0].last_battery.unwrap().discharging, true);
    }

    #[test]
    fn active_time_excludes_known_sleep_and_unobserved_awake_gaps() {
        let start = 0;
        let end = 10 * MINUTE_MS;
        let mut records = vec![power(start, false, PowerObservationSource::Monitor, Some(state(90, 26_000)))];
        // Minutes 0-4 covered, then a five-minute hole, minute 9 partially covers the end.
        for n in 0..5 {
            records.push(minute(n * MINUTE_MS, 8_000.0, "browser.exe"));
        }
        records.push(minute(9 * MINUTE_MS, 8_000.0, "browser.exe"));
        records.push(power(end, true, PowerObservationSource::Monitor, Some(ac_state(85, 24_000))));
        // Two minutes of the hole are explained by sleep.
        let sessions = rebuild_sessions(&records, &[(5 * MINUTE_MS, 7 * MINUTE_MS)], end);
        let session = &sessions[0];
        assert_eq!(session.wall_ms, 10 * MINUTE_MS);
        assert_eq!(session.sleep_ms, 2 * MINUTE_MS);
        assert!(session.unobserved_awake_ms > 0);
        assert!(session.active_observed_ms < session.wall_ms - session.sleep_ms);
        assert!(session.coverage_ratio.unwrap() < 1.0);
    }

    #[test]
    fn rate_candidate_requires_ten_active_minutes_and_positive_drop() {
        let records = vec![
            power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            power(5 * MINUTE_MS, true, PowerObservationSource::Monitor, Some(ac_state(80, 23_000))),
        ];
        let sessions = rebuild_sessions(&records, &[], 6 * MINUTE_MS);
        assert!(!sessions[0].is_measured_rate_candidate());
        assert_eq!(sessions[0].active_percent_per_hour, None);
    }

    #[test]
    fn long_session_uses_capacity_percent_for_active_rate() {
        let mut records = vec![power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000)))];
        for n in 0..20 {
            let elapsed_minutes = n + 1;
            let remaining = 26_000 - (2_890 * elapsed_minutes / 20);
            let percent = 90 - (10 * elapsed_minutes / 20) as u8;
            records.push(BatteryJournalRecord::minute(MinuteFacts {
                start_unix_ms: n * MINUTE_MS,
                end_unix_ms: (n + 1) * MINUTE_MS,
                samples: 6,
                last_sample_unix_ms: None,
                battery: Some(state(percent, remaining as u32)),
                avg_discharge_mw: Some(8_000.0),
                max_discharge_mw: Some(9_600),
                avg_cpu_percent: Some(20.0),
                avg_brightness_percent: Some(60.0),
                dominant_foreground: Some("browser.exe".to_owned()),
                mode: Some("normal".to_owned()),
            }));
        }
        // 2890 mWh is exactly ten points on the 28.9 Wh test battery.
        let mut end_state = state(80, 23_110);
        end_state.percent = Some(80);
        records.push(power(20 * MINUTE_MS, false, PowerObservationSource::Monitor, Some(end_state)));
        records.push(power(20 * MINUTE_MS + 1, true, PowerObservationSource::Monitor, Some(ac_state(80, 23_110))));
        let sessions = rebuild_sessions(&records, &[], 21 * MINUTE_MS);
        let session = &sessions[0];
        assert_eq!(session.drained_mwh, Some(2_890));
        assert!((session.capacity_percent_points.unwrap() - 10.0).abs() < 0.01);
        assert_eq!(session.measured_drop_ms, 20 * MINUTE_MS);
        assert!((session.measured_capacity_percent_points.unwrap() - 10.0).abs() < 0.5);
        assert!(session.is_measured_rate_candidate());
        assert!((session.active_percent_per_hour.unwrap() - 30.0).abs() < 1.0);
    }

    #[test]
    fn rolling_weighted_rate_is_total_drop_over_total_active_time() {
        let long = BatterySession {
            start_unix_ms: 0,
            end_unix_ms: Some(20 * MINUTE_MS),
            open: false,
            start_approximate: false,
            end_approximate: false,
            start_battery: None,
            last_battery: None,
            minutes: Vec::new(),
            wall_ms: 20 * MINUTE_MS,
            sleep_ms: 0,
            unobserved_awake_ms: 0,
            active_observed_ms: 20 * MINUTE_MS,
            coverage_ratio: Some(1.0),
            drained_mwh: None,
            drained_percent_points: Some(10.0),
            capacity_percent_points: Some(10.0),
            measured_drop_ms: 20 * MINUTE_MS,
            measured_drained_mwh: None,
            measured_drained_percent_points: Some(10.0),
            measured_capacity_percent_points: Some(10.0),
            avg_discharge_w: Some(10.0),
            max_discharge_w: None,
            observed_energy_wh: Some(3.0),
            avg_cpu_percent: None,
            avg_brightness_percent: None,
            active_percent_per_hour: Some(30.0),
        };
        let short = BatterySession {
            active_observed_ms: 5 * MINUTE_MS,
            measured_drop_ms: 5 * MINUTE_MS,
            wall_ms: 5 * MINUTE_MS,
            end_unix_ms: Some(25 * MINUTE_MS),
            drained_percent_points: Some(10.0),
            capacity_percent_points: Some(10.0),
            ..long.clone()
        };
        let stats = rolling_stats(&[long, short]);
        assert_eq!(stats.sessions_total, 2);
        // The short noisy session is visible but excluded from the baseline.
        assert_eq!(stats.measured_sessions, 1);
        assert!((stats.weighted_active_percent_per_hour.unwrap() - 30.0).abs() < 0.01);
    }

    #[test]
    fn foreground_stats_are_weighted_observational_context() {
        let make_minute = |process: &str, ms: i64, watts: f32| MinuteFacts {
            start_unix_ms: ms,
            end_unix_ms: ms + MINUTE_MS,
            samples: 6,
            last_sample_unix_ms: None,
            battery: None,
            avg_discharge_mw: Some(watts),
            max_discharge_mw: None,
            avg_cpu_percent: Some(25.0),
            avg_brightness_percent: Some(70.0),
            dominant_foreground: Some(process.to_owned()),
            mode: None,
        };
        let session = BatterySession {
            start_unix_ms: 0,
            end_unix_ms: Some(3 * MINUTE_MS),
            open: false,
            start_approximate: false,
            end_approximate: false,
            start_battery: None,
            last_battery: None,
            minutes: vec![
                make_minute("browser.exe", 0, 8_000.0),
                make_minute("browser.exe", MINUTE_MS, 10_000.0),
                make_minute("game.exe", 2 * MINUTE_MS, 20_000.0),
            ],
            wall_ms: 3 * MINUTE_MS,
            sleep_ms: 0,
            unobserved_awake_ms: 0,
            active_observed_ms: 3 * MINUTE_MS,
            coverage_ratio: Some(1.0),
            drained_mwh: None,
            drained_percent_points: None,
            capacity_percent_points: None,
            measured_drop_ms: 0,
            measured_drained_mwh: None,
            measured_drained_percent_points: None,
            measured_capacity_percent_points: None,
            avg_discharge_w: None,
            max_discharge_w: None,
            observed_energy_wh: None,
            avg_cpu_percent: None,
            avg_brightness_percent: None,
            active_percent_per_hour: None,
        };
        let stats = foreground_power_stats(&[session]);
        assert_eq!(stats[0].label, "browser.exe");
        assert_eq!(stats[0].minutes, 2);
        assert!((stats[0].avg_discharge_w.unwrap() - 9.0).abs() < 0.01);
        assert_eq!(stats[1].label, "game.exe");
        assert!((stats[1].avg_discharge_w.unwrap() - 20.0).abs() < 0.01);
    }
    #[test]
    fn one_edge_sample_does_not_cover_a_whole_minute() {
        let mut records = vec![power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000)))];
        records.push(BatteryJournalRecord::minute(MinuteFacts {
            start_unix_ms: 0,
            end_unix_ms: MINUTE_MS,
            samples: 1,
            last_sample_unix_ms: None,
            battery: None,
            avg_discharge_mw: Some(10_000.0),
            max_discharge_mw: Some(10_000),
            avg_cpu_percent: None,
            avg_brightness_percent: None,
            dominant_foreground: None,
            mode: None,
        }));
        records.push(power(MINUTE_MS, true, PowerObservationSource::Monitor, Some(ac_state(89, 25_700))));
        let sessions = rebuild_sessions(&records, &[], MINUTE_MS);
        let session = &sessions[0];
        assert_eq!(session.wall_ms, MINUTE_MS);
        assert_eq!(session.active_observed_ms, SAMPLE_INTERVAL_MS);
        assert_eq!(session.unobserved_awake_ms, MINUTE_MS - SAMPLE_INTERVAL_MS);
        // 10 W for ten seconds is 0.0278 Wh, not 0.1667 Wh for a full minute.
        assert!((session.observed_energy_wh.unwrap() - 10.0 / 360.0).abs() < 0.001);
    }

    #[test]
    fn startup_ac_close_marks_end_as_upper_bound() {
        let records = vec![
            power(1_000, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            power(10_000, true, PowerObservationSource::Startup, Some(ac_state(89, 25_700))),
        ];
        let sessions = rebuild_sessions(&records, &[], 20_000);
        assert!(sessions[0].end_approximate);
        assert!(!sessions[0].open);
    }

    #[test]
    fn mode_stats_use_same_observational_weighting_without_attribution() {
        let make_minute = |mode: &str, ms: i64, watts: f32| MinuteFacts {
            start_unix_ms: ms,
            end_unix_ms: ms + MINUTE_MS,
            samples: 6,
            last_sample_unix_ms: None,
            battery: None,
            avg_discharge_mw: Some(watts),
            max_discharge_mw: None,
            avg_cpu_percent: Some(25.0),
            avg_brightness_percent: Some(70.0),
            dominant_foreground: None,
            mode: Some(mode.to_owned()),
        };
        let session = BatterySession {
            start_unix_ms: 0,
            end_unix_ms: Some(2 * MINUTE_MS),
            open: false,
            start_approximate: false,
            end_approximate: false,
            start_battery: None,
            last_battery: None,
            minutes: vec![
                make_minute("eco", 0, 7_000.0),
                make_minute("max", MINUTE_MS, 15_000.0),
            ],
            wall_ms: 2 * MINUTE_MS,
            sleep_ms: 0,
            unobserved_awake_ms: 0,
            active_observed_ms: 2 * MINUTE_MS,
            coverage_ratio: Some(1.0),
            drained_mwh: None,
            drained_percent_points: None,
            capacity_percent_points: None,
            measured_drop_ms: 0,
            measured_drained_mwh: None,
            measured_drained_percent_points: None,
            measured_capacity_percent_points: None,
            avg_discharge_w: None,
            max_discharge_w: None,
            observed_energy_wh: None,
            avg_cpu_percent: None,
            avg_brightness_percent: None,
            active_percent_per_hour: None,
        };
        let stats = mode_power_stats(std::slice::from_ref(&session));
        assert_eq!(stats.len(), 2);
        assert!(stats.iter().any(|stat| stat.label == "eco" && (stat.avg_discharge_w.unwrap() - 7.0).abs() < 0.01));
        assert!(stats.iter().any(|stat| stat.label == "max" && (stat.avg_discharge_w.unwrap() - 15.0).abs() < 0.01));
    }

    fn minute_with_battery(start: i64, percent: u8, remaining_mwh: u32) -> BatteryJournalRecord {
        BatteryJournalRecord::minute(MinuteFacts {
            start_unix_ms: start,
            end_unix_ms: start + MINUTE_MS,
            samples: 6,
            last_sample_unix_ms: None,
            battery: Some(state(percent, remaining_mwh)),
            avg_discharge_mw: Some(8_000.0),
            max_discharge_mw: Some(9_600),
            avg_cpu_percent: Some(20.0),
            avg_brightness_percent: Some(60.0),
            dominant_foreground: None,
            mode: None,
        })
    }

    #[test]
    fn capacity_drop_inside_coverage_gap_is_not_attributed_to_active_time() {
        let mut records = vec![power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000)))];
        // First observed chain: ten contiguous minutes, 1000 mWh net drop.
        for n in 0..10 {
            let remaining = 26_000 - 100 * (n + 1);
            records.push(minute_with_battery(n * MINUTE_MS, 90, remaining as u32));
        }
        // Minutes 10..20 are absent. The counter falls there too, but without
        // observed endpoints that drop must stay out of the active-rate numerator.
        // Second chain starts with the end of minute 20 and then loses 500 mWh.
        records.push(minute_with_battery(20 * MINUTE_MS, 82, 23_500));
        for n in 21..31 {
            let elapsed_after_restart_chain = n - 20;
            let remaining = 23_500 - 50 * elapsed_after_restart_chain;
            records.push(minute_with_battery(n * MINUTE_MS, 82, remaining as u32));
        }
        records.push(power(31 * MINUTE_MS, true, PowerObservationSource::Monitor, Some(ac_state(78, 23_000))));
        let sessions = rebuild_sessions(&records, &[], 32 * MINUTE_MS);
        let session = &sessions[0];
        assert_eq!(session.drained_mwh, Some(3_000));
        assert_eq!(session.measured_drained_mwh, Some(1_500));
        // Ten minutes in each observed chain; the first post-gap minute is only
        // the origin endpoint of the second chain.
        assert_eq!(session.measured_drop_ms, 20 * MINUTE_MS);
        assert!(session.measured_capacity_percent_points.unwrap() < session.capacity_percent_points.unwrap());
    }

    #[test]
    fn contiguous_counter_noise_cancels_across_the_segment() {
        let records = vec![
            power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000))),
            // Firmware estimate noise upward, then downward. Net endpoint drop is
            // only 100 mWh; positive per-hop accounting would double-count 200.
            minute_with_battery(0, 90, 26_100),
            minute_with_battery(MINUTE_MS, 89, 25_900),
            power(2 * MINUTE_MS, true, PowerObservationSource::Monitor, Some(ac_state(89, 25_900))),
        ];
        let sessions = rebuild_sessions(&records, &[], 3 * MINUTE_MS);
        assert_eq!(sessions[0].measured_drained_mwh, Some(100));
        assert_eq!(sessions[0].measured_drop_ms, 2 * MINUTE_MS);
    }

    #[test]
    fn sleep_crossing_minutes_break_the_measured_active_drop_chain() {
        let mut records = vec![power(0, false, PowerObservationSource::Monitor, Some(state(90, 26_000)))];
        for n in 0..20 {
            let remaining = 26_000 - 100 * (n + 1);
            records.push(minute_with_battery(n * MINUTE_MS, 90, remaining as u32));
        }
        records.push(power(
            20 * MINUTE_MS,
            true,
            PowerObservationSource::Monitor,
            Some(ac_state(86, 24_000)),
        ));
        let control = rebuild_sessions(&records, &[], 21 * MINUTE_MS);
        assert_eq!(control[0].measured_drop_ms, 20 * MINUTE_MS);

        // The one-minute sleep overlaps minute buckets 4 and 5. Those aggregate
        // endpoints cannot separate active drain from sleep drain, so both are
        // removed as measurement endpoints. What remains is a four-minute chain
        // before the gap plus thirteen minutes after it — not the full twenty.
        let sessions = rebuild_sessions(
            &records,
            &[(4 * MINUTE_MS + 30_000, 5 * MINUTE_MS + 30_000)],
            21 * MINUTE_MS,
        );
        assert_eq!(sessions[0].measured_drop_ms, 17 * MINUTE_MS);
        assert!(sessions[0].measured_drained_mwh.unwrap() < sessions[0].drained_mwh.unwrap());
    }

    #[test]
    fn measured_drop_uses_real_last_sample_time_inside_minute_buckets() {
        let mut records = vec![power(
            30_000,
            false,
            PowerObservationSource::Monitor,
            Some(state(90, 26_000)),
        )];
        for (start, last_sample, remaining) in [
            (0, 40_000, 25_900),
            (MINUTE_MS, 100_000, 25_800),
        ] {
            let mut facts = minute_with_battery(start, 90, remaining)
                .as_minute()
                .expect("helper must construct a minute record");
            facts.last_sample_unix_ms = Some(last_sample);
            records.push(BatteryJournalRecord::minute(facts));
        }
        records.push(power(
            105_000,
            true,
            PowerObservationSource::Monitor,
            Some(ac_state(89, 25_800)),
        ));
        let sessions = rebuild_sessions(&records, &[], 110_000);
        // Bucket-end quantization would claim ninety seconds (30→60→120).
        // The durable sample timestamps measure only the observed seventy:
        // unplug→40 s plus the contiguous 40 s→100 s hop.
        assert_eq!(sessions[0].measured_drop_ms, 70_000);
    }

}
