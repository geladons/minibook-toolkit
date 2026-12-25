//! Read-only embedded-controller charge-control reconnaissance data model.
//!
//! The capture-side hardware access lives in `examples/ec_charge_recon.rs`.
//! This module is deliberately pure and offline-testable: it validates the
//! JSON snapshot shape, decodes the 256-byte ACPI EC window maps and compares
//! repeated captures without ever touching a port. A changed byte is only an
//! observation candidate here; nothing in this module is evidence that writing
//! the byte would be safe or meaningful.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

pub const EC_SPACE_SIZE: usize = 256;
pub const EC_MAP_HEX_CHARS: usize = EC_SPACE_SIZE * 2;
pub const SNAPSHOT_SCHEMA: &str = "minibook-ec-recon-snapshot/v1";
pub const MAX_CAPTURE_ROUNDS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerContext {
    pub ac_line: Option<bool>,
    pub battery_present: Option<bool>,
    pub charging: Option<bool>,
    pub discharging: Option<bool>,
    pub percent: Option<u8>,
    pub rate_mw: Option<i32>,
    pub remaining_mwh: Option<u32>,
    pub max_mwh: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EcByteError {
    pub offset: u8,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EcRound {
    pub index: u32,
    pub started_unix_ms: u64,
    pub duration_ms: u64,
    pub inter_byte_delay_ms: u64,
    /// Canonical map encoding: exactly 256 byte pairs, uppercase hex, with
    /// `??` at offsets whose bounded read transaction failed in this round.
    pub bytes_hex: String,
    pub error_count: u32,
    pub errors: Vec<EcByteError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotFile {
    pub schema: String,
    pub label: String,
    pub tool: String,
    pub captured_unix_ms: u64,
    pub power: Option<PowerContext>,
    pub rounds: Vec<EcRound>,
}

pub fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

pub fn encode_ec_map(values: &[Option<u8>; EC_SPACE_SIZE]) -> String {
    let mut out = String::with_capacity(EC_MAP_HEX_CHARS);
    for value in values {
        match value {
            Some(byte) => {
                let _ = write!(out, "{byte:02X}");
            }
            None => out.push_str("??"),
        }
    }
    out
}

pub fn decode_ec_map(text: &str) -> Result<[Option<u8>; EC_SPACE_SIZE], String> {
    if text.len() != EC_MAP_HEX_CHARS {
        return Err(format!(
            "EC map must be exactly {EC_MAP_HEX_CHARS} hex/?? characters, got {}",
            text.len()
        ));
    }
    let bytes = text.as_bytes();
    let mut out = [None; EC_SPACE_SIZE];
    for (offset, slot) in out.iter_mut().enumerate() {
        let pair = &bytes[offset * 2..offset * 2 + 2];
        if pair == b"??" {
            continue;
        }
        let pair_text = std::str::from_utf8(pair).expect("input is valid UTF-8");
        let value = u8::from_str_radix(pair_text, 16)
            .map_err(|_| format!("EC map offset 0x{offset:02X} is neither a hex byte nor ??"))?;
        *slot = Some(value);
    }
    Ok(out)
}

pub fn validate_snapshot(snapshot: &SnapshotFile) -> Result<(), String> {
    if snapshot.schema != SNAPSHOT_SCHEMA {
        return Err(format!(
            "unsupported snapshot schema {:?}; expected {SNAPSHOT_SCHEMA:?}",
            snapshot.schema
        ));
    }
    if snapshot.label.trim().is_empty() {
        return Err("snapshot label is empty".to_owned());
    }
    if snapshot.rounds.is_empty() {
        return Err("snapshot contains no EC scan rounds".to_owned());
    }
    if snapshot.rounds.len() > MAX_CAPTURE_ROUNDS {
        return Err(format!(
            "snapshot contains {} rounds; the bounded format allows at most {MAX_CAPTURE_ROUNDS}",
            snapshot.rounds.len()
        ));
    }
    let mut indexes = BTreeSet::new();
    for round in &snapshot.rounds {
        if !indexes.insert(round.index) {
            return Err(format!("duplicate EC scan round index {}", round.index));
        }
        decode_ec_map(&round.bytes_hex)?;
        if round.error_count as usize != round.errors.len() {
            return Err(format!(
                "round {} declares error_count {} but carries {} error records",
                round.index,
                round.error_count,
                round.errors.len()
            ));
        }
        for error in &round.errors {
            if decode_ec_map(&round.bytes_hex)?[usize::from(error.offset)].is_some() {
                return Err(format!(
                    "round {} records an error for offset 0x{:02X} but also carries a value there",
                    round.index, error.offset
                ));
            }
        }
    }
    Ok(())
}

pub fn read_snapshot(path: &Path) -> Result<SnapshotFile, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    let snapshot: SnapshotFile = serde_json::from_str(&text)
        .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
    validate_snapshot(&snapshot).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(snapshot)
}

pub fn write_snapshot(path: &Path, snapshot: &SnapshotFile) -> Result<(), String> {
    validate_snapshot(snapshot)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(snapshot)
        .map_err(|error| format!("failed to encode snapshot JSON: {error}"))?;
    std::fs::write(path, text)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteState {
    StableComplete(u8),
    StablePartial(u8),
    Unstable,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetSummary {
    pub offset: u8,
    pub observations: Vec<Option<u8>>,
    pub distinct_values: Vec<u8>,
    pub state: ByteState,
}

pub fn summarize_offset(snapshot: &SnapshotFile, offset: u8) -> OffsetSummary {
    let mut observations = Vec::with_capacity(snapshot.rounds.len());
    let mut distinct = BTreeSet::new();
    for round in &snapshot.rounds {
        // Validation happens before analysis; malformed fixtures in unit tests
        // still get a conservative unknown rather than a panic.
        let value = decode_ec_map(&round.bytes_hex)
            .ok()
            .and_then(|map| map[usize::from(offset)]);
        observations.push(value);
        if let Some(byte) = value {
            distinct.insert(byte);
        }
    }
    let successful = distinct.len();
    let all_present = observations.iter().all(Option::is_some);
    let any_present = observations.iter().any(Option::is_some);
    let state = match (successful, all_present, any_present) {
        (0, _, _) => ByteState::Unknown,
        (1, true, _) => ByteState::StableComplete(distinct.iter().next().copied().unwrap_or(0)),
        (1, false, true) => ByteState::StablePartial(distinct.iter().next().copied().unwrap_or(0)),
        _ => ByteState::Unstable,
    };
    OffsetSummary {
        offset,
        observations,
        distinct_values: distinct.into_iter().collect(),
        state,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangePattern {
    TwoCapture,
    ReversibleAba,
    EndpointDrift,
    MixedMultiCapture,
}

impl ChangePattern {
    pub fn label(self) -> &'static str {
        match self {
            Self::TwoCapture => "two-state",
            Self::ReversibleAba => "reversible A-B-A",
            Self::EndpointDrift => "endpoint drift",
            Self::MixedMultiCapture => "mixed multi-capture",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StableByteChange {
    pub offset: u8,
    pub values: Vec<u8>,
    pub xor_all: u8,
    pub pattern: ChangePattern,
    pub family_hint: Option<&'static str>,
    pub meaning: Option<&'static str>,
    pub tags: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncompleteByte {
    pub offset: u8,
    pub states: Vec<ByteState>,
    pub distinct_union: Vec<u8>,
    pub meaning: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffAnalysis {
    pub labels: Vec<String>,
    pub power: Vec<Option<PowerContext>>,
    pub warnings: Vec<String>,
    pub stable_changes: Vec<StableByteChange>,
    pub incomplete_bytes: Vec<IncompleteByte>,
    pub unknown_offsets: Vec<u8>,
    /// The most relevant IT5570-family hypothesis bytes are reported even when
    /// they do not change: configuration/threshold bytes are often static
    /// across an AC transition, so a diff-only view would hide the very values
    /// the experiment was designed to inspect.
    pub family_watch: Vec<FamilyWatchByte>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyWatchByte {
    pub offset: u8,
    pub states: Vec<ByteState>,
    pub family_hint: &'static str,
    pub tags: Vec<&'static str>,
}

pub fn known_offset_meaning(offset: u8) -> Option<&'static str> {
    match offset {
        0x00 => Some("EC major version (sibling MiniBook map)"),
        0x01 => Some("EC minor version (sibling MiniBook map)"),
        0x02 => Some("keyboard firmware version (sibling MiniBook map)"),
        0x03 => Some("touchpad firmware version (sibling MiniBook map)"),
        0x04 => Some("OS awake flag (sibling MiniBook map)"),
        0x08 => Some("modern-standby flag (sibling MiniBook map)"),
        0x0C => Some("touchpad toggle (sibling MiniBook map)"),
        0x0D => Some("keyboard/tablet mode (sibling MiniBook map)"),
        0x15 => Some("ambient thermistor (sibling MiniBook map)"),
        0x4A => Some("U300 fan PWM period; qualified production read"),
        0x4B => Some("U300 fan duty feedback/request; production-qualified, firmware-updated"),
        0x4F => Some("U300 fan manual-control flags; production-qualified"),
        0x70 => Some("U300 CPU temperature byte, PECI-derived and quantized"),
        0x76 => Some("U300 fan speed high byte"),
        0x77 => Some("U300 fan speed low byte"),
        0x7F => Some("lid state (sibling MiniBook map)"),
        0x80 => Some("power status, bit0 AC / bit1 battery present (sibling MiniBook map)"),
        0x81 => Some("battery manufacturer code (probable shared battery block)"),
        0x82..=0x83 => Some("battery serial number bytes (probable shared battery block)"),
        0x84..=0x85 => Some("battery design capacity bytes (probable shared battery block)"),
        0x86..=0x87 => Some("battery design voltage bytes (probable shared battery block)"),
        0x88..=0x89 => Some("battery full-charge capacity bytes (probable shared battery block)"),
        0x8A..=0x8B => Some("battery type/chemistry bytes (probable shared battery block)"),
        0x8C => Some("battery status bits (probable shared battery block)"),
        0x8D..=0x8E => Some("battery present-rate bytes (probable shared battery block)"),
        0x8F..=0x90 => Some("battery remaining-capacity bytes (probable shared battery block)"),
        0x91..=0x92 => Some("battery present-voltage bytes (probable shared battery block)"),
        0x93 => Some("battery remaining percentage telemetry; not a threshold"),
        0xC0 | 0xC1 => Some("EC version bytes in the existing U300 qualification whitelist"),
        0xF0 => Some("BIOS-unlock control byte on sibling firmware; read-only observation only"),
        0xF3 => {
            Some("BIOS-password-clear control byte on sibling firmware; read-only observation only")
        }
        _ => None,
    }
}

pub fn charge_family_hint(offset: u8) -> Option<&'static str> {
    match offset {
        0x14 => Some(
            "IT5570-family watch: N161A firmware uses internal XDATA 0x0414 as a charge-policy byte; on a 0x0400+offset host map this would coincide with host 0x14, unverified on U300",
        ),
        0xBB => Some(
            "IT5570-family watch: Emdoor N155A FlexiCharger maximum threshold at RAM offset 0xBB, unverified and nonfunctional on some other firmware",
        ),
        0xBC => Some(
            "IT5570-family watch: Emdoor N155A FlexiCharger minimum threshold at RAM offset 0xBC, unverified and nonfunctional on some other firmware",
        ),
        0xD7 => Some(
            "cross-vendor pattern only: several MSI ECs use 0xD7 for bit7-plus-percent charge control",
        ),
        0xEF => Some(
            "cross-vendor pattern only: several MSI ECs use 0xEF for bit7-plus-percent charge control",
        ),
        0xA3 => Some(
            "cross-vendor pattern only: OneXPlayer X1 charge-limit percentage register",
        ),
        0xA4 => Some(
            "cross-vendor pattern only: OneXPlayer X1 charge-inhibit register",
        ),
        0xB0 => Some(
            "cross-vendor pattern only: legacy ThinkPad start-threshold experiments used EC 0xB0",
        ),
        0xB1 => Some(
            "cross-vendor pattern only: legacy ThinkPad stop-threshold experiments used EC 0xB1",
        ),
        _ => None,
    }
}

fn is_expected_dynamic_or_battery_telemetry(offset: u8) -> bool {
    matches!(offset, 0x4B | 0x4F | 0x70 | 0x76 | 0x77 | 0x80..=0x93)
}

fn changed_bit_count(xor: u8) -> u32 {
    xor.count_ones()
}

fn change_tags(
    offset: u8,
    values: &[u8],
    xor_all: u8,
    pattern: ChangePattern,
    family_hint: Option<&'static str>,
) -> Vec<&'static str> {
    let mut tags = Vec::new();
    if is_expected_dynamic_or_battery_telemetry(offset) {
        tags.push("expected telemetry");
    }
    if family_hint.is_some() {
        tags.push("charge-family pattern");
    }
    if !values.is_empty()
        && values.iter().all(|value| *value <= 100)
        && values.iter().any(|value| (20..=100).contains(value))
    {
        tags.push("plain percent-range value");
    }
    if !values.is_empty()
        && values
            .iter()
            .all(|value| (*value & 0x80) != 0 && (*value & 0x7F) <= 100)
        && values
            .iter()
            .any(|value| (20..=100).contains(&(*value & 0x7F)))
    {
        tags.push("bit7-plus-percent shape");
    }
    if changed_bit_count(xor_all) == 1 {
        tags.push("single-bit delta");
    } else if changed_bit_count(xor_all) == 2 {
        tags.push("two-bit delta");
    }
    if pattern == ChangePattern::ReversibleAba {
        tags.push("returns on second battery capture");
    }
    if !is_expected_dynamic_or_battery_telemetry(offset) && known_offset_meaning(offset).is_none() {
        tags.push("uncharacterized host-window byte");
    }
    tags
}

pub fn analyze_snapshots(snapshots: &[SnapshotFile]) -> Result<DiffAnalysis, String> {
    if snapshots.len() < 2 {
        return Err("diff requires at least two capture files".to_owned());
    }
    for snapshot in snapshots {
        validate_snapshot(snapshot)?;
    }

    let labels: Vec<String> = snapshots
        .iter()
        .map(|snapshot| snapshot.label.clone())
        .collect();
    let power: Vec<Option<PowerContext>> =
        snapshots.iter().map(|snapshot| snapshot.power).collect();
    let mut warnings = Vec::new();

    let round_counts: BTreeSet<usize> = snapshots
        .iter()
        .map(|snapshot| snapshot.rounds.len())
        .collect();
    if round_counts.len() != 1 {
        warnings.push(format!(
            "captures have different round counts {:?}; unstable-byte classification is less directly comparable",
            snapshots
                .iter()
                .map(|snapshot| snapshot.rounds.len())
                .collect::<Vec<_>>()
        ));
    }

    let ac_states: BTreeSet<Option<bool>> = power
        .iter()
        .map(|context| context.and_then(|context| context.ac_line))
        .collect();
    if ac_states.len() < 2 {
        warnings.push(
            "all captures report the same or unknown AC-line state; verify that the physical charger state actually changed before trusting state correlation"
                .to_owned(),
        );
    }
    if snapshots.len() == 2 {
        warnings.push(
            "only two captures supplied; A-B-A (battery → charging → battery) is stronger because it separates reversible state bytes from drift"
                .to_owned(),
        );
    }

    let total_errors: usize = snapshots
        .iter()
        .flat_map(|snapshot| snapshot.rounds.iter())
        .map(|round| round.errors.len())
        .sum();
    if total_errors != 0 {
        warnings.push(format!(
            "{total_errors} byte-read failures are recorded across all rounds; incomplete bytes are excluded from stable-change classification"
        ));
    }

    let mut stable_changes = Vec::new();
    let mut incomplete_bytes = Vec::new();
    let mut unknown_offsets = Vec::new();

    for offset in 0..=u8::MAX {
        let summaries: Vec<OffsetSummary> = snapshots
            .iter()
            .map(|snapshot| summarize_offset(snapshot, offset))
            .collect();
        if summaries
            .iter()
            .all(|summary| matches!(summary.state, ByteState::StableComplete(_)))
        {
            let values: Vec<u8> = summaries
                .iter()
                .map(|summary| match summary.state {
                    ByteState::StableComplete(value) => value,
                    _ => unreachable!("all states checked above"),
                })
                .collect();
            if values.iter().all(|value| *value == values[0]) {
                continue;
            }
            let xor_all = values.iter().fold(0_u8, |xor, value| xor ^ value);
            let pattern = if values.len() == 2 {
                ChangePattern::TwoCapture
            } else if values.first() == values.last() {
                let interior = &values[1..values.len() - 1];
                if !interior.is_empty()
                    && interior.iter().all(|value| *value == interior[0])
                    && interior[0] != values[0]
                {
                    ChangePattern::ReversibleAba
                } else {
                    ChangePattern::MixedMultiCapture
                }
            } else {
                ChangePattern::EndpointDrift
            };
            let family_hint = charge_family_hint(offset);
            let meaning = known_offset_meaning(offset);
            let tags = change_tags(offset, &values, xor_all, pattern, family_hint);
            stable_changes.push(StableByteChange {
                offset,
                values,
                xor_all,
                pattern,
                family_hint,
                meaning,
                tags,
            });
            continue;
        }

        if summaries
            .iter()
            .all(|summary| summary.state == ByteState::Unknown)
        {
            unknown_offsets.push(offset);
            continue;
        }

        let mut union = BTreeSet::new();
        for summary in &summaries {
            union.extend(summary.distinct_values.iter().copied());
        }
        incomplete_bytes.push(IncompleteByte {
            offset,
            states: summaries.iter().map(|summary| summary.state).collect(),
            distinct_union: union.into_iter().collect(),
            meaning: known_offset_meaning(offset),
        });
    }

    let family_watch = [0x14_u8, 0xBB, 0xBC]
        .into_iter()
        .map(|offset| family_watch_byte(snapshots, offset))
        .collect();

    Ok(DiffAnalysis {
        labels,
        power,
        warnings,
        stable_changes,
        incomplete_bytes,
        unknown_offsets,
        family_watch,
    })
}

fn family_watch_byte(snapshots: &[SnapshotFile], offset: u8) -> FamilyWatchByte {
    let states: Vec<ByteState> = snapshots
        .iter()
        .map(|snapshot| summarize_offset(snapshot, offset).state)
        .collect();
    let mut tags = Vec::new();
    let stable_values: Vec<u8> = states
        .iter()
        .filter_map(|state| match state {
            ByteState::StableComplete(value) => Some(*value),
            _ => None,
        })
        .collect();

    if stable_values.len() == states.len() {
        if stable_values.iter().all(|value| *value == stable_values[0]) {
            tags.push("unchanged across charger states");
            let value = stable_values[0];
            if value == 0 {
                tags.push("zero");
            }
            if (20..=100).contains(&value) {
                tags.push("plain percent-range value");
            }
            if (value & 0x80) != 0 && (20..=100).contains(&(value & 0x7F)) {
                tags.push("bit7-plus-percent shape");
            }
        } else {
            tags.push("changes across charger states");
        }
    } else {
        tags.push("unstable, partial or unreadable in at least one capture");
    }

    FamilyWatchByte {
        offset,
        states,
        family_hint: charge_family_hint(offset).unwrap_or("IT5570-family watch offset"),
        tags,
    }
}

fn bool_text(value: Option<bool>) -> String {
    match value {
        Some(true) => "yes".to_owned(),
        Some(false) => "no".to_owned(),
        None => "?".to_owned(),
    }
}

fn value_text<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map_or_else(|| "?".to_owned(), |value| value.to_string())
}

fn hex_values(values: &[u8]) -> String {
    values
        .iter()
        .map(|value| format!("0x{value:02X}"))
        .collect::<Vec<_>>()
        .join(" → ")
}

fn byte_state_text(state: ByteState) -> String {
    match state {
        ByteState::StableComplete(value) => format!("stable 0x{value:02X}"),
        ByteState::StablePartial(value) => format!("partial stable 0x{value:02X}"),
        ByteState::Unstable => "unstable".to_owned(),
        ByteState::Unknown => "unread".to_owned(),
    }
}

fn priority_score(change: &StableByteChange) -> u32 {
    let mut score: u32 = 0;
    if change.family_hint.is_some() {
        score += 40;
    }
    if change.pattern == ChangePattern::ReversibleAba {
        score += 30;
    }
    if change.tags.contains(&"plain percent-range value") {
        score += 12;
    }
    if change.tags.contains(&"bit7-plus-percent shape") {
        score += 16;
    }
    if change.tags.contains(&"single-bit delta") {
        score += 8;
    }
    if change.tags.contains(&"expected telemetry") {
        score = score.saturating_sub(50);
    }
    score
}

pub fn render_diff_markdown(analysis: &DiffAnalysis) -> String {
    let mut out = String::new();
    out.push_str("# EC charge-control reconnaissance diff\n\n");
    out.push_str("This is an offline read-only observation report. A changing byte is not a proven control register, and no byte here was written.\n\n");

    out.push_str("## Captures\n\n");
    out.push_str(
        "| # | label | AC | charging | discharging | percent | rate mW | remaining/full mWh |\n",
    );
    out.push_str("|---:|---|---|---|---|---:|---:|---|\n");
    for (index, label) in analysis.labels.iter().enumerate() {
        let power = analysis.power.get(index).copied().flatten();
        let (ac, charging, discharging, percent, rate, capacity) = if let Some(power) = power {
            (
                bool_text(power.ac_line),
                bool_text(power.charging),
                bool_text(power.discharging),
                value_text(power.percent),
                value_text(power.rate_mw),
                format!(
                    "{}/{}",
                    value_text(power.remaining_mwh),
                    value_text(power.max_mwh)
                ),
            )
        } else {
            (
                "?".to_owned(),
                "?".to_owned(),
                "?".to_owned(),
                "?".to_owned(),
                "?".to_owned(),
                "?".to_owned(),
            )
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            index + 1,
            label,
            ac,
            charging,
            discharging,
            percent,
            rate,
            capacity
        ));
    }
    out.push('\n');

    if !analysis.warnings.is_empty() {
        out.push_str("## Warnings\n\n");
        for warning in &analysis.warnings {
            out.push_str(&format!("- {warning}\n"));
        }
        out.push('\n');
    }

    out.push_str("## IT5570-family watch bytes, including unchanged values\n\n");
    out.push_str("Threshold/configuration bytes can remain constant across an AC transition, so these family-hypothesis offsets are shown even when they do not diff. A plausible static value is still only a hypothesis, not proof of semantics.\n\n");
    out.push_str("| offset | per-capture state | shape tags | family hint |\n");
    out.push_str("|---|---|---|---|\n");
    for byte in &analysis.family_watch {
        let states = byte
            .states
            .iter()
            .map(|state| byte_state_text(*state))
            .collect::<Vec<_>>()
            .join(" → ");
        out.push_str(&format!(
            "| 0x{:02X} | {} | {} | {} |\n",
            byte.offset,
            states,
            byte.tags.join(", "),
            byte.family_hint
        ));
    }
    out.push('\n');

    let mut priority: Vec<&StableByteChange> = analysis
        .stable_changes
        .iter()
        .filter(|change| priority_score(change) >= 20)
        .collect();
    priority.sort_by_key(|change| (std::cmp::Reverse(priority_score(change)), change.offset));

    out.push_str("## Priority watchlist (observation candidates only)\n\n");
    if priority.is_empty() {
        out.push_str("No stable byte earned a heuristic watchlist score. This neither proves nor disproves a mailbox/SMBus charge-control path.\n\n");
    } else {
        out.push_str("| offset | values | XOR | pattern | why flagged | family hint |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for change in priority {
            out.push_str(&format!(
                "| 0x{:02X} | {} | 0x{:02X} | {} | {} | {} |\n",
                change.offset,
                hex_values(&change.values),
                change.xor_all,
                change.pattern.label(),
                change.tags.join(", "),
                change.family_hint.unwrap_or("")
            ));
        }
        out.push('\n');
    }

    out.push_str("## All complete-stable changed bytes\n\n");
    if analysis.stable_changes.is_empty() {
        out.push_str("No byte was both completely stable inside every capture and different between captures.\n\n");
    } else {
        out.push_str("| offset | values in capture order | XOR | pattern | tags | known/probable meaning |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for change in &analysis.stable_changes {
            out.push_str(&format!(
                "| 0x{:02X} | {} | 0x{:02X} | {} | {} | {} |\n",
                change.offset,
                hex_values(&change.values),
                change.xor_all,
                change.pattern.label(),
                change.tags.join(", "),
                change.meaning.unwrap_or("")
            ));
        }
        out.push('\n');
    }

    out.push_str("## Incomplete or volatile bytes\n\n");
    if analysis.incomplete_bytes.is_empty() {
        out.push_str(
            "Every byte was either completely stable in all rounds or completely unreadable.\n\n",
        );
    } else {
        out.push_str(
            "| offset | per-capture state | union of observed values | known/probable meaning |\n",
        );
        out.push_str("|---|---|---|---|\n");
        for byte in &analysis.incomplete_bytes {
            let states = byte
                .states
                .iter()
                .map(|state| byte_state_text(*state))
                .collect::<Vec<_>>()
                .join(" → ");
            let values = if byte.distinct_union.is_empty() {
                "none".to_owned()
            } else {
                byte.distinct_union
                    .iter()
                    .map(|value| format!("0x{value:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            out.push_str(&format!(
                "| 0x{:02X} | {} | {} | {} |\n",
                byte.offset,
                states,
                values,
                byte.meaning.unwrap_or("")
            ));
        }
        out.push('\n');
    }

    if !analysis.unknown_offsets.is_empty() {
        out.push_str("## Completely unreadable offsets\n\n");
        out.push_str(
            &analysis
                .unknown_offsets
                .iter()
                .map(|offset| format!("0x{offset:02X}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
        out.push_str("\n\n");
    }

    out.push_str("## Reading the result\n\n");
    out.push_str("- `reversible A-B-A` is the strongest *observational* pattern: it returns when the charger is removed again. It still does not prove writability or control semantics.\n");
    out.push_str("- Bytes in 0x80..=0x93 are expected battery telemetry on the sibling MiniBook/Emdoor maps; rate, capacity, voltage and status naturally change with charger state.\n");
    out.push_str("- Fan bytes 0x4B/0x4F/0x76/0x77 and temperature 0x70 are firmware-controlled dynamic telemetry/control feedback on the validated U300 map.\n");
    out.push_str("- A charge ceiling can also live behind a mailbox command or an internal XDATA/SMBus policy outside the 256-byte host window. A negative diff therefore cannot rule the feature out; a positive diff never justifies a blind write.\n");
    out.push_str("- The only defensible next experiment after this report is a hypothesis-led, one-byte-at-a-time, reversible write plan with restoration and electrical readback. That is outside this phase.\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map_with(entries: &[(u8, u8)]) -> [Option<u8>; EC_SPACE_SIZE] {
        let mut map = [Some(0_u8); EC_SPACE_SIZE];
        for (offset, value) in entries {
            map[usize::from(*offset)] = Some(*value);
        }
        map
    }

    fn round(index: u32, map: [Option<u8>; EC_SPACE_SIZE]) -> EcRound {
        EcRound {
            index,
            started_unix_ms: 0,
            duration_ms: 0,
            inter_byte_delay_ms: 0,
            bytes_hex: encode_ec_map(&map),
            error_count: 0,
            errors: Vec::new(),
        }
    }

    fn snapshot(label: &str, maps: Vec<[Option<u8>; EC_SPACE_SIZE]>, ac: bool) -> SnapshotFile {
        SnapshotFile {
            schema: SNAPSHOT_SCHEMA.to_owned(),
            label: label.to_owned(),
            tool: "test".to_owned(),
            captured_unix_ms: 0,
            power: Some(PowerContext {
                ac_line: Some(ac),
                battery_present: Some(true),
                charging: Some(ac),
                discharging: Some(!ac),
                percent: Some(80),
                rate_mw: Some(1000),
                remaining_mwh: Some(20_000),
                max_mwh: Some(29_000),
            }),
            rounds: maps
                .into_iter()
                .enumerate()
                .map(|(index, map)| round(index as u32, map))
                .collect(),
        }
    }

    #[test]
    fn map_encoding_roundtrips_values_and_unknowns() {
        let mut map = [Some(0_u8); EC_SPACE_SIZE];
        map[0] = Some(0xAB);
        map[1] = None;
        map[255] = Some(0x5A);
        let encoded = encode_ec_map(&map);
        assert_eq!(encoded.len(), EC_MAP_HEX_CHARS);
        assert_eq!(&encoded[..4], "AB??");
        assert_eq!(&encoded[510..512], "5A");
        assert_eq!(decode_ec_map(&encoded).unwrap(), map);
    }

    #[test]
    fn map_decoder_rejects_bad_length_and_bad_pair() {
        assert!(decode_ec_map("00").is_err());
        let mut bad = "00".repeat(EC_SPACE_SIZE);
        bad.replace_range(4..6, "XX");
        assert!(decode_ec_map(&bad).is_err());
    }

    #[test]
    fn analysis_classifies_reversible_aba_change() {
        let battery1 = map_with(&[(0x14, 0x00), (0xBB, 0x00)]);
        let charging = map_with(&[(0x14, 0x03), (0xBB, 0x50)]);
        let battery2 = map_with(&[(0x14, 0x00), (0xBB, 0x00)]);
        let snapshots = vec![
            snapshot("battery-before", vec![battery1, battery1], false),
            snapshot("charging", vec![charging, charging], true),
            snapshot("battery-after", vec![battery2, battery2], false),
        ];
        let analysis = analyze_snapshots(&snapshots).unwrap();
        let byte14 = analysis
            .stable_changes
            .iter()
            .find(|change| change.offset == 0x14)
            .unwrap();
        assert_eq!(byte14.pattern, ChangePattern::ReversibleAba);
        assert!(byte14.tags.contains(&"charge-family pattern"));
        assert!(byte14.tags.contains(&"returns on second battery capture"));
    }

    #[test]
    fn unstable_bytes_are_not_reported_as_stable_changes() {
        let battery_a = map_with(&[(0x20, 1)]);
        let battery_b = map_with(&[(0x20, 2)]);
        let charging = map_with(&[(0x20, 9)]);
        let snapshots = vec![
            snapshot("battery", vec![battery_a, battery_b], false),
            snapshot("charging", vec![charging, charging], true),
        ];
        let analysis = analyze_snapshots(&snapshots).unwrap();
        assert!(!analysis
            .stable_changes
            .iter()
            .any(|change| change.offset == 0x20));
        assert!(analysis
            .incomplete_bytes
            .iter()
            .any(|byte| byte.offset == 0x20));
    }

    #[test]
    fn snapshot_validation_rejects_error_value_contradiction() {
        let mut map = [Some(0_u8); EC_SPACE_SIZE];
        map[7] = Some(1);
        let mut bad_round = round(0, map);
        bad_round.error_count = 1;
        bad_round.errors.push(EcByteError {
            offset: 7,
            error: "synthetic".to_owned(),
        });
        let mut snap = snapshot("bad", vec![], false);
        snap.rounds = vec![bad_round];
        assert!(validate_snapshot(&snap).is_err());
    }

    #[test]
    fn family_watch_reports_static_threshold_shaped_values() {
        let battery = map_with(&[(0xBB, 80), (0xBC, 70), (0x14, 3)]);
        let charging = map_with(&[(0xBB, 80), (0xBC, 70), (0x14, 3)]);
        let snapshots = vec![
            snapshot("battery", vec![battery, battery], false),
            snapshot("charging", vec![charging, charging], true),
        ];
        let analysis = analyze_snapshots(&snapshots).unwrap();
        assert!(analysis.stable_changes.is_empty());
        let bb = analysis
            .family_watch
            .iter()
            .find(|byte| byte.offset == 0xBB)
            .unwrap();
        assert!(bb.tags.contains(&"unchanged across charger states"));
        assert!(bb.tags.contains(&"plain percent-range value"));
        let markdown = render_diff_markdown(&analysis);
        assert!(markdown.contains("including unchanged values"));
    }

    #[test]
    fn markdown_contains_safety_interpretation() {
        let battery = map_with(&[]);
        let charging = map_with(&[(0xBB, 80)]);
        let snapshots = vec![
            snapshot("battery", vec![battery, battery], false),
            snapshot("charging", vec![charging, charging], true),
        ];
        let analysis = analyze_snapshots(&snapshots).unwrap();
        let markdown = render_diff_markdown(&analysis);
        assert!(markdown.contains("never justifies a blind write"));
        assert!(markdown.contains("0xBB"));
    }
}
