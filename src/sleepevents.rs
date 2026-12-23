//! Windows Power-Troubleshooter event-log ingestion for sleep forensics.
//!
//! Empirical source choice (round 8): on the validation machine the separate
//! `Microsoft-Windows-Power-Troubleshooter/Operational` channel does not
//! exist; event ID 1 is written to the **System** channel under that provider
//! and is readable without elevation. One event carries both sleep and wake
//! UTC endpoints plus wake-source metadata, making it a better primary source
//! than pairing Kernel-Power 42/107 across reboots.
//!
//! `wevtutil` is used as a read-only, hidden subprocess. Its redirected XML
//! is UTF-16LE on Windows; decoding is explicit and tested. The XML reader is
//! intentionally narrow but strict about required fields: malformed events are
//! counted and skipped instead of guessed.

use crate::sleepjournal::{SleepJournal, SleepJournalRecord};

/// One parsed Power-Troubleshooter event 1 session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerSleepEvent {
    pub event_record_id: u64,
    pub sleep_unix_ms: i64,
    pub wake_unix_ms: i64,
    pub target_state: Option<u32>,
    pub effective_state: Option<u32>,
    pub wake_source_type: Option<u32>,
    pub wake_source_text: Option<String>,
    pub wake_timer_owner: Option<String>,
    pub wake_timer_context: Option<String>,
}

impl PowerSleepEvent {
    pub fn to_journal_record(&self) -> SleepJournalRecord {
        SleepJournalRecord::event_log_session(
            self.event_record_id,
            self.sleep_unix_ms,
            self.wake_unix_ms,
            self.target_state,
            self.effective_state,
            self.wake_source_type,
            self.wake_source_text.clone(),
            self.wake_timer_owner.clone(),
            self.wake_timer_context.clone(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EventParseReport {
    pub events: usize,
    pub malformed_events: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPowerEvents {
    pub events: Vec<PowerSleepEvent>,
    pub malformed_events: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EventImportReport {
    pub parsed_events: usize,
    pub malformed_events: usize,
    pub appended: usize,
    pub duplicates: usize,
}

/// Decode wevtutil stdout. Redirected XML is UTF-16LE with BOM on Windows;
/// UTF-8 is accepted for tests and for future wevtutil behavior rather than
/// failing hard on a transport detail.
pub fn decode_wevtutil_output(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) {
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes[2..].chunks_exact(2) {
            units.push(u16::from_le_bytes([pair[0], pair[1]]));
        }
        return String::from_utf16_lossy(&units);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes[2..].chunks_exact(2) {
            units.push(u16::from_be_bytes([pair[0], pair[1]]));
        }
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parse an ISO-8601 UTC timestamp of the form emitted in event XML:
/// `YYYY-MM-DDTHH:MM:SS[.fraction]Z`. Returns Unix milliseconds. Time-zone
/// offsets are deliberately rejected because the source contract is UTC (`Z`).
pub fn parse_iso8601_utc_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.len() < 20 {
        return None;
    }
    if !text.ends_with('Z') && !text.ends_with('z') {
        return None;
    }
    let core = &text[..text.len() - 1];
    let date = core.get(..10)?;
    let time = core.get(11..)?;
    if core.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let year: i64 = date.get(..4)?.parse().ok()?;
    if date.as_bytes().get(4) != Some(&b'-') || date.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let month: u32 = date.get(5..7)?.parse().ok()?;
    let day: u32 = date.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }

    let hour: u32 = time.get(..2)?.parse().ok()?;
    if time.as_bytes().get(2) != Some(&b':') || time.as_bytes().get(5) != Some(&b':') {
        return None;
    }
    let minute: u32 = time.get(3..5)?.parse().ok()?;
    let second: u32 = time.get(6..8)?.parse().ok()?;
    if hour > 23 || minute > 59 || second > 60 {
        // 60 is accepted for a positive leap second and normalized into the
        // same second value rather than pretending support that does not exist.
        return None;
    }
    let mut millis = 0i64;
    if let Some(fraction) = time.get(8..) {
        if !fraction.is_empty() {
            if !fraction.starts_with('.') || fraction.len() == 1 {
                return None;
            }
            let digits = &fraction[1..];
            if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let mut first3 = digits.bytes().take(3).collect::<Vec<_>>();
            while first3.len() < 3 {
                first3.push(b'0');
            }
            millis = std::str::from_utf8(&first3).ok()?.parse().ok()?;
        }
    }

    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour as i64 * 3_600 + minute as i64 * 60 + second as i64;
    Some(seconds * 1_000 + millis)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Howard Hinnant's days-from-civil algorithm, returning days since
/// 1970-01-01. Small, branch-light, and exactly testable against known epoch
/// timestamps; no datetime dependency is needed for this narrow contract.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let adjusted_year = if month <= 2 { year - 1 } else { year };
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let month_prime = (month as i64 + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Decode the five predefined XML entities plus numeric character references.
/// Invalid or unknown entities remain literal; XML event payloads must never
/// be silently dropped merely because a device name contains unusual text.
pub fn xml_unescape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn event_start_positions(xml: &str) -> Vec<usize> {
    xml.match_indices("<Event")
        .filter_map(|(pos, _)| {
            let after = xml.as_bytes().get(pos + "<Event".len()).copied();
            if matches!(
                after,
                Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') | Some(b'>')
            ) {
                Some(pos)
            } else {
                None
            }
        })
        .collect()
}

fn extract_simple_element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml_unescape(xml[start..end].trim()))
}

fn extract_attribute(tag_text: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let start = tag_text.find(&needle)? + needle.len();
    let quote = tag_text.as_bytes().get(start).copied()?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let content_start = start + 1;
    let end = tag_text[content_start..].find(quote as char)? + content_start;
    Some(xml_unescape(&tag_text[content_start..end]))
}

fn extract_data_field(event_xml: &str, wanted_name: &str) -> Option<String> {
    let mut cursor = 0usize;
    while let Some(relative) = event_xml.get(cursor..)?.find("<Data") {
        let start = cursor + relative;
        let tag_end = event_xml[start..].find('>')? + start;
        let tag_text = &event_xml[start..=tag_end];
        let name = extract_attribute(tag_text, "Name");
        if name.as_deref() != Some(wanted_name) {
            cursor = tag_end + 1;
            continue;
        }
        if tag_text.trim_end().ends_with("/>") {
            return Some(String::new());
        }
        let content_start = tag_end + 1;
        let close = event_xml[content_start..].find("</Data>")? + content_start;
        return Some(xml_unescape(&event_xml[content_start..close]));
    }
    None
}

fn parse_u32_field(event_xml: &str, name: &str) -> Option<u32> {
    extract_data_field(event_xml, name)?.trim().parse().ok()
}

fn nonempty_field(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn parse_one_event(event_xml: &str) -> Option<PowerSleepEvent> {
    if !event_xml.contains("Name='Microsoft-Windows-Power-Troubleshooter'")
        && !event_xml.contains("Name=\"Microsoft-Windows-Power-Troubleshooter\"")
    {
        return None;
    }
    if extract_simple_element(event_xml, "EventID").as_deref() != Some("1") {
        return None;
    }
    let event_record_id = extract_simple_element(event_xml, "EventRecordID")?
        .trim()
        .parse()
        .ok()?;
    let sleep_unix_ms = parse_iso8601_utc_ms(&extract_data_field(event_xml, "SleepTime")?)?;
    let wake_unix_ms = parse_iso8601_utc_ms(&extract_data_field(event_xml, "WakeTime")?)?;
    Some(PowerSleepEvent {
        event_record_id,
        sleep_unix_ms,
        wake_unix_ms,
        target_state: parse_u32_field(event_xml, "TargetState"),
        effective_state: parse_u32_field(event_xml, "EffectiveState"),
        wake_source_type: parse_u32_field(event_xml, "WakeSourceType"),
        wake_source_text: nonempty_field(extract_data_field(event_xml, "WakeSourceText")),
        wake_timer_owner: nonempty_field(extract_data_field(event_xml, "WakeTimerOwner")),
        wake_timer_context: nonempty_field(extract_data_field(event_xml, "WakeTimerContext")),
    })
}

/// Parse one or more adjacent `<Event>` documents as produced by wevtutil.
/// Events missing required identity/endpoints or belonging to another
/// provider are counted as malformed and skipped.
pub fn parse_power_troubleshooter_xml(xml: &str) -> ParsedPowerEvents {
    let starts = event_start_positions(xml);
    let mut events = Vec::new();
    let mut malformed_events = 0;
    for (index, start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(xml.len());
        let event_xml = &xml[*start..end];
        match parse_one_event(event_xml) {
            Some(event) => events.push(event),
            None => malformed_events += 1,
        }
    }
    ParsedPowerEvents {
        events,
        malformed_events,
    }
}

#[cfg(windows)]
fn run_wevtutil(count: u32) -> Result<String, String> {
    let count = count.clamp(1, 200);
    let xpath =
        "*[System[Provider[@Name='Microsoft-Windows-Power-Troubleshooter'] and (EventID=1)]]";
    let mut command = std::process::Command::new("wevtutil.exe");
    command
        .arg("qe")
        .arg("System")
        .arg(format!("/q:{xpath}"))
        .arg("/f:xml")
        .arg(format!("/c:{count}"))
        .arg("/rd:true");
    crate::process::hide_console_window(&mut command);
    let output = command
        .output()
        .map_err(|err| format!("spawn wevtutil: {err}"))?;
    let stdout = decode_wevtutil_output(&output.stdout);
    let stderr = decode_wevtutil_output(&output.stderr);
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "wevtutil exited with {}: {}{}",
            output.status,
            stdout.trim(),
            stderr.trim()
        ))
    }
}

/// Read and parse the newest Power-Troubleshooter sleep events without
/// writing anything to the journal. The guardian decision worker uses this
/// read-only path after resume; malformed foreign fragments are ignored there
/// because one bad event must not erase evidence from the valid newest event.
#[cfg(windows)]
pub fn read_recent_sessions(count: u32) -> Result<Vec<PowerSleepEvent>, String> {
    let xml = run_wevtutil(count)?;
    Ok(parse_power_troubleshooter_xml(&xml).events)
}

#[cfg(not(windows))]
pub fn read_recent_sessions(_count: u32) -> Result<Vec<PowerSleepEvent>, String> {
    Err("Power-Troubleshooter event reading is implemented only on Windows".to_owned())
}

/// Import the newest Power-Troubleshooter sessions into the append-only
/// journal. Composite dedupe (record id + endpoints) makes repeated invocations
/// idempotent without losing same-id events after a manual log clear.
#[cfg(windows)]
pub fn import_recent_sessions(
    journal: &mut SleepJournal,
    count: u32,
) -> Result<EventImportReport, String> {
    let xml = run_wevtutil(count)?;
    let parsed = parse_power_troubleshooter_xml(&xml);
    let mut report = EventImportReport {
        parsed_events: parsed.events.len(),
        malformed_events: parsed.malformed_events,
        appended: 0,
        duplicates: 0,
    };
    for event in parsed.events {
        if journal.append_event_session_once(event.to_journal_record())? {
            report.appended += 1;
        } else {
            report.duplicates += 1;
        }
    }
    Ok(report)
}

#[cfg(not(windows))]
pub fn import_recent_sessions(
    _journal: &mut SleepJournal,
    _count: u32,
) -> Result<EventImportReport, String> {
    Err("Power-Troubleshooter event import is implemented only on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16le_wevtutil_output_decodes() {
        let text = "<Event>test</Event>";
        let mut bytes = vec![0xff, 0xfe];
        for unit in text.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        assert_eq!(decode_wevtutil_output(&bytes), text);
    }

    #[test]
    fn iso8601_epoch_and_event_timestamp_are_exact() {
        assert_eq!(parse_iso8601_utc_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso8601_utc_ms("2026-12-22T22:55:16.7920123Z"),
            Some(1_797_980_116_792)
        );
        assert_eq!(
            parse_iso8601_utc_ms("2026-12-22T22:55:16.7Z"),
            Some(1_797_980_116_700)
        );
    }

    #[test]
    fn iso8601_rejects_invalid_and_non_z_input() {
        assert_eq!(parse_iso8601_utc_ms("2026-02-30T00:00:00Z"), None);
        assert_eq!(parse_iso8601_utc_ms("2026-01-01T24:00:00Z"), None);
        assert_eq!(parse_iso8601_utc_ms("2026-01-01T00:00:00+01:00"), None);
        assert_eq!(parse_iso8601_utc_ms("2026-01-01T00:00:00."), None);
    }

    #[test]
    fn xml_unescape_handles_predefined_and_numeric_entities() {
        assert_eq!(
            xml_unescape("A &amp; B &lt;x&gt; &quot;q&quot; &apos;p&apos; &#65;&#x42;"),
            "A & B <x> \"q\" 'p' AB"
        );
        assert_eq!(
            xml_unescape("unknown &bogus; remains"),
            "unknown &bogus; remains"
        );
    }

    #[test]
    fn real_fixture_parses_two_power_sessions() {
        let parsed = parse_power_troubleshooter_xml(include_str!(
            "../tests/fixtures/power-troubleshooter-events.xml"
        ));
        assert_eq!(parsed.malformed_events, 0);
        assert_eq!(parsed.events.len(), 2);

        let usb = &parsed.events[0];
        assert_eq!(usb.event_record_id, 11717);
        assert_eq!(usb.target_state, Some(4));
        assert_eq!(usb.effective_state, Some(4));
        assert_eq!(usb.wake_source_type, Some(5));
        assert!(usb
            .wake_source_text
            .as_deref()
            .is_some_and(|text| text.contains("USB 3.10")));
        assert_eq!(usb.wake_timer_owner, None);

        let timer = &parsed.events[1];
        assert_eq!(timer.event_record_id, 11689);
        assert_eq!(timer.wake_source_type, Some(6));
        assert_eq!(
            timer.wake_source_text.as_deref(),
            Some("waketimer_probe.exe")
        );
        assert_eq!(
            timer.wake_timer_owner.as_deref(),
            Some("\\Device\\HarddiskVolume4\\test\\waketimer_probe.exe")
        );
        assert_eq!(timer.wake_unix_ms - timer.sleep_unix_ms, 77_024);
    }

    #[test]
    fn xml_entities_in_wake_source_are_decoded() {
        let xml = "<Event><System><Provider Name='Microsoft-Windows-Power-Troubleshooter'/><EventID>1</EventID><EventRecordID>9</EventRecordID></System><EventData><Data Name='SleepTime'>2026-01-01T00:00:00Z</Data><Data Name='WakeTime'>2026-01-01T01:00:00Z</Data><Data Name='WakeSourceText'>A &amp; B</Data></EventData></Event>";
        let parsed = parse_power_troubleshooter_xml(xml);
        assert_eq!(parsed.events.len(), 1);
        assert_eq!(parsed.events[0].wake_source_text.as_deref(), Some("A & B"));
    }

    #[test]
    fn foreign_or_incomplete_events_are_counted_malformed() {
        let foreign = "<Event><System><Provider Name='Other'/><EventID>1</EventID><EventRecordID>1</EventRecordID></System></Event>";
        let incomplete = "<Event><System><Provider Name='Microsoft-Windows-Power-Troubleshooter'/><EventID>1</EventID></System></Event>";
        let parsed = parse_power_troubleshooter_xml(&format!("{foreign}{incomplete}"));
        assert_eq!(parsed.events.len(), 0);
        assert_eq!(parsed.malformed_events, 2);
    }
}
