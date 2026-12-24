//! Device health scanning — the read-only half of the round-10 Driver Hub.
//!
//! Community pain map P1: after a clean Windows install MiniBook owners face
//! a swarm of unknown/broken devices (touchpad, touchscreen, G-sensor, audio)
//! with no vendor utility to make sense of it. This module scans the PnP
//! tree through WMI (`Win32_PnPEntity` for presence/problem state,
//! `Win32_PnPSignedDriver` for driver metadata), classifies every node into
//! an honest health verdict and hands the curated knowledge base
//! (`driverdb.rs`) enough structure to explain what each device is and where
//! its driver officially comes from.
//!
//! The scan is strictly read-only: no device is ever enabled, disabled,
//! updated or uninstalled from here. Redistribution of driver packages is
//! deliberately out of scope (legal/security boundary documented in the
//! round-10 spec); the product is a navigator and diagnostician.
//!
//! Measured machine facts that shape the design (probe 2026-12-24, MiniBook
//! X N100, live results in AGENT_LOG round 10):
//!
//! * `Win32_PnPEntity` enumeration completes in ~0.8 s (220 nodes); the
//!   `PNPClass` property is populated while `Class` is consistently empty —
//!   using `Class` would produce a device list with no categories at all.
//! * `Win32_PnPSignedDriver` has no usable keyed lookup (`WHERE DeviceID=…`
//!   fails with "Invalid query" in the CIM provider), so driver metadata is
//!   a full-table scan of ~4.4 s joined in memory. That cost is why the scan
//!   is two-stage: fast health first, driver enrichment trailing.
//! * Roughly a third of all nodes are `CM_PROB_PHANTOM` (45) — unplugged USB
//!   peripherals, disconnected Bluetooth devices, old volume snapshots.
//!   Treating those as problems would cry wolf on every machine; they are
//!   classified as not-present and hidden from the problem list by default.

#[cfg(windows)]
use std::collections::HashMap;

/// One PnP node as scanned. Everything is a string/bool/integer copy so the
/// snapshot is immutable, `Send`-safe across the worker boundary and trivially
/// renderable without re-querying anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceNode {
    /// Display name from the device instance (`Name`), never empty in
    /// practice but treated as untrusted text anyway.
    pub name: String,
    /// Instance id (`PNPDeviceID`), the join key for driver metadata.
    pub device_id: String,
    /// Device setup class string from `PNPClass`; may be empty on odd nodes.
    pub pnp_class: String,
    /// `Status` string as reported (OK/Error/Degraded/Unknown…).
    pub status: String,
    /// `ConfigManagerErrorCode` — the CM_PROB_* number. 0 means no problem.
    pub problem_code: u32,
    /// Hardware ids (`HardwareID` array), most specific first.
    pub hardware_ids: Vec<String>,
    pub manufacturer: String,
    /// Name of the service/driver binary binding (`Service`), empty when the
    /// node has no driver stack attached — a key missing-driver signal.
    pub service: String,
    /// Driver metadata from the enrichment stage; `None` until that stage
    /// completes (or forever when the device has no signed-driver row).
    pub driver: Option<DriverMeta>,
}

/// Driver facts for one device, best-effort. Every field independently
/// optional in practice but kept as strings because WMI delivers them
/// reliably when a row exists at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverMeta {
    pub version: String,
    pub date: String,
    pub provider: String,
    pub inf: String,
    pub signed: Option<bool>,
}

/// Health classification of one node. The phantom/not-present split is the
/// load-bearing honesty decision documented in the module header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Driver stack working, no problem code.
    Working,
    /// Real problem demanding user attention; payload is the CM_PROB code.
    Problem(u32),
    /// CM_PROB_PHANTOM — device is recorded but not physically present.
    /// Normal for unplugged peripherals; never a defect.
    NotPresent,
    /// Device is explicitly disabled (CM_PROB_DISABLED 22). Not a driver
    /// defect — usually user intent — but worth surfacing for devices the
    /// curated base expects to be working.
    Disabled,
}

/// CM_PROB_PHANTOM — device not currently present.
pub const CM_PROB_PHANTOM: u32 = 45;
/// CM_PROB_DISABLED — device disabled by user/system.
pub const CM_PROB_DISABLED: u32 = 22;

/// Classify one node into its health verdict. Pure function.
pub fn classify(problem_code: u32) -> Health {
    match problem_code {
        0 => Health::Working,
        CM_PROB_PHANTOM => Health::NotPresent,
        CM_PROB_DISABLED => Health::Disabled,
        other => Health::Problem(other),
    }
}

/// Stable machine key for a problem code explanation, or `None` for codes
/// the table does not know. Unknown codes are still rendered honestly with
/// the raw number — the table exists to humanize the frequent ones, not to
/// gate honesty.
pub fn problem_code_key(code: u32) -> Option<&'static str> {
    Some(match code {
        1 => "cm1",
        3 => "cm3",
        9 => "cm9",
        10 => "cm10",
        12 => "cm12",
        14 => "cm14",
        18 => "cm18",
        19 => "cm19",
        21 => "cm21",
        22 => "cm22",
        24 => "cm24",
        28 => "cm28",
        29 => "cm29",
        31 => "cm31",
        32 => "cm32",
        33 => "cm33",
        34 => "cm34",
        37 => "cm37",
        39 => "cm39",
        41 => "cm41",
        43 => "cm43",
        44 => "cm44",
        45 => "cm45",
        47 => "cm47",
        48 => "cm48",
        49 => "cm49",
        50 => "cm50",
        51 => "cm51",
        52 => "cm52",
        54 => "cm54",
        _ => return None,
    })
}

/// Machine identity facts for report headers. Read once per scan; empty
/// strings mean the WMI class did not answer and the report says so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineFacts {
    pub model: String,
    pub manufacturer: String,
    pub os_caption: String,
    pub os_build: String,
    pub bios_version: String,
}

/// Complete scan result: the immutable snapshot the UI renders. `devices`
/// keeps every node including phantoms — filtering is a rendering decision,
/// hiding data at scan time would make diagnostics dishonest.
#[derive(Debug, Clone)]
pub struct DeviceScan {
    pub devices: Vec<DeviceNode>,
    /// True when the driver-metadata enrichment stage completed and `driver`
    /// fields are final; false means they may still fill in.
    pub drivers_enriched: bool,
    /// Number of rows the driver stage returned, kept as diagnostics because
    /// a broken WMI driver class must be distinguishable from a lean one.
    pub driver_rows: usize,
    /// Non-fatal scan notes: partial failures are data, not exceptions.
    pub notes: Vec<String>,
    /// Machine identity for the export report header.
    pub machine: MachineFacts,
}

impl DeviceScan {
    /// Nodes with real problems, excluding phantoms — the headline list.
    pub fn problem_devices(&self) -> impl Iterator<Item = &DeviceNode> {
        self.devices
            .iter()
            .filter(|d| matches!(classify(d.problem_code), Health::Problem(_)))
    }

    /// Nodes explicitly disabled.
    pub fn disabled_devices(&self) -> impl Iterator<Item = &DeviceNode> {
        self.devices
            .iter()
            .filter(|d| matches!(classify(d.problem_code), Health::Disabled))
    }

    /// Count of present, working nodes.
    pub fn working_count(&self) -> usize {
        self.devices
            .iter()
            .filter(|d| matches!(classify(d.problem_code), Health::Working))
            .count()
    }

    /// Count of phantom (not present) nodes — reported in the summary so the
    /// filtering decision is visible rather than silent.
    pub fn phantom_count(&self) -> usize {
        self.devices
            .iter()
            .filter(|d| matches!(classify(d.problem_code), Health::NotPresent))
            .count()
    }
}

/// Does any hardware id (or the device id itself) of this node contain the
/// pattern, case-insensitively? Curated matching is substring-based because
/// hardware revisions move subsys/instance fragments around.
pub fn node_matches_pattern(node: &DeviceNode, pattern_upper: &str) -> bool {
    let upper = |s: &str| s.to_ascii_uppercase();
    if upper(&node.device_id).contains(pattern_upper) {
        return true;
    }
    node.hardware_ids
        .iter()
        .any(|id| upper(id).contains(pattern_upper))
}

/// Uppercase a pattern once for repeated use; the curated table stores
/// pre-uppercased literals so matching never allocates per-comparison in
/// the common path.
pub fn pattern_upper(pattern: &str) -> String {
    pattern.to_ascii_uppercase()
}

// ---------------------------------------------------------------------------
// Windows implementation
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn variant_string(value: &wmi::Variant) -> String {
    match value {
        wmi::Variant::String(s) => s.clone(),
        _ => String::new(),
    }
}

#[cfg(windows)]
fn variant_string_array(value: &wmi::Variant) -> Vec<String> {
    match value {
        wmi::Variant::Array(items) => items.iter().map(variant_string).filter(|s| !s.is_empty()).collect(),
        wmi::Variant::String(s) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

#[cfg(windows)]
fn variant_u32(value: &wmi::Variant) -> Option<u32> {
    match value {
        wmi::Variant::UI1(v) => Some((*v).into()),
        wmi::Variant::UI2(v) => Some((*v).into()),
        wmi::Variant::UI4(v) => Some(*v),
        wmi::Variant::UI8(v) => u32::try_from(*v).ok(),
        wmi::Variant::I4(v) => u32::try_from(*v).ok(),
        _ => None,
    }
}

/// Stage A: presence and problem state for every node. ~0.8 s measured.
#[cfg(windows)]
fn scan_entities(connection: &wmi::WMIConnection) -> Result<Vec<DeviceNode>, String> {
    let rows = connection
        .raw_query::<HashMap<String, wmi::Variant>>(
            "SELECT Name,PNPDeviceID,PNPClass,Status,ConfigManagerErrorCode,HardwareID,Manufacturer,Service FROM Win32_PnPEntity",
        )
        .map_err(|error| format!("Win32_PnPEntity query failed: {error}"))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let device_id = row.get("PNPDeviceID").map(variant_string).unwrap_or_default();
        if device_id.is_empty() {
            continue;
        }
        out.push(DeviceNode {
            name: row.get("Name").map(variant_string).unwrap_or_default(),
            device_id,
            pnp_class: row.get("PNPClass").map(variant_string).unwrap_or_default(),
            status: row.get("Status").map(variant_string).unwrap_or_default(),
            problem_code: row
                .get("ConfigManagerErrorCode")
                .and_then(variant_u32)
                .unwrap_or(0),
            hardware_ids: row
                .get("HardwareID")
                .map(variant_string_array)
                .unwrap_or_default(),
            manufacturer: row.get("Manufacturer").map(variant_string).unwrap_or_default(),
            service: row.get("Service").map(variant_string).unwrap_or_default(),
            driver: None,
        });
    }
    Ok(out)
}

/// Stage B: driver metadata full-table scan joined by instance id. The CIM
/// provider rejects keyed lookups on this class (measured: "Invalid query"),
/// so the join is in-memory; ~4.4 s measured for 222 rows unelevated, which
/// is why this stage trails the fast scan instead of gating it.
#[cfg(windows)]
fn scan_driver_meta(connection: &wmi::WMIConnection) -> Result<HashMap<String, DriverMeta>, String> {
    let rows = connection
        .raw_query::<HashMap<String, wmi::Variant>>(
            "SELECT DeviceID,DriverVersion,DriverDate,DriverProviderName,InfName,IsSigned FROM Win32_PnPSignedDriver",
        )
        .map_err(|error| format!("Win32_PnPSignedDriver query failed: {error}"))?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        let key = row.get("DeviceID").map(variant_string).unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        // WMI DriverDate is a uint32 yyyymmdd in this class (not a datetime),
        // but tolerate the datetime string form too — both render honestly.
        let date = match row.get("DriverDate") {
            Some(wmi::Variant::UI4(v)) => format_yyyymmdd(*v),
            Some(wmi::Variant::UI8(v)) => format_yyyymmdd(u32::try_from(*v).unwrap_or(0)),
            Some(wmi::Variant::String(s)) => s.chars().take(8).collect(),
            _ => String::new(),
        };
        out.entry(key).or_insert(DriverMeta {
            version: row.get("DriverVersion").map(variant_string).unwrap_or_default(),
            date,
            provider: row.get("DriverProviderName").map(variant_string).unwrap_or_default(),
            inf: row.get("InfName").map(variant_string).unwrap_or_default(),
            signed: match row.get("IsSigned") {
                Some(wmi::Variant::Bool(v)) => Some(*v),
                _ => None,
            },
        });
    }
    Ok(out)
}

/// Render a WMI yyyymmdd integer as yyyy-mm-dd; passthrough zeros honestly.
#[cfg(windows)]
fn format_yyyymmdd(value: u32) -> String {
    if value == 0 {
        return String::new();
    }
    let year = value / 10000;
    let month = (value / 100) % 100;
    let day = value % 100;
    if month == 0 || month > 12 || day == 0 || day > 31 {
        return value.to_string();
    }
    format!("{year:04}-{month:02}-{day:02}")
}

/// Machine identity facts, best-effort: three tiny point queries that never
/// fail the scan as a whole.
#[cfg(windows)]
fn scan_machine_facts(connection: &wmi::WMIConnection) -> MachineFacts {
    let mut facts = MachineFacts::default();
    let first = |query: &str| -> Option<HashMap<String, wmi::Variant>> {
        connection
            .raw_query::<HashMap<String, wmi::Variant>>(query)
            .ok()
            .and_then(|rows| rows.into_iter().next())
    };
    if let Some(row) = first("SELECT Model,Manufacturer FROM Win32_ComputerSystem") {
        facts.model = row.get("Model").map(variant_string).unwrap_or_default();
        facts.manufacturer = row.get("Manufacturer").map(variant_string).unwrap_or_default();
    }
    if let Some(row) = first("SELECT Caption,BuildNumber FROM Win32_OperatingSystem") {
        facts.os_caption = row.get("Caption").map(variant_string).unwrap_or_default();
        facts.os_build = row.get("BuildNumber").map(variant_string).unwrap_or_default();
    }
    if let Some(row) = first("SELECT SMBIOSBIOSVersion FROM Win32_BIOS") {
        facts.bios_version = row.get("SMBIOSBIOSVersion").map(variant_string).unwrap_or_else(String::new);
    }
    facts
}

/// Stage A only: fast presence/problem scan without driver metadata.
/// Runs on a worker thread; WMI connection is created locally because COM
/// is per-thread.
#[cfg(windows)]
pub fn scan_fast() -> Result<DeviceScan, String> {
    let connection = wmi::WMIConnection::new().map_err(|error| format!("WMI connect failed: {error}"))?;
    let devices = scan_entities(&connection)?;
    let machine = scan_machine_facts(&connection);
    Ok(DeviceScan {
        devices,
        drivers_enriched: false,
        driver_rows: 0,
        notes: Vec::new(),
        machine,
    })
}

/// Stage B: enrich an existing scan with driver metadata in place. The scan
/// is consumed and returned so ownership never duplicates the device list.
#[cfg(windows)]
pub fn enrich_drivers(mut scan: DeviceScan) -> DeviceScan {
    let connection = match wmi::WMIConnection::new() {
        Ok(connection) => connection,
        Err(error) => {
            scan.notes.push(format!("driver metadata unavailable: {error}"));
            scan.drivers_enriched = true;
            return scan;
        }
    };
    match scan_driver_meta(&connection) {
        Ok(meta) => {
            scan.driver_rows = meta.len();
            let upper_index: HashMap<String, DriverMeta> = meta
                .into_iter()
                .map(|(key, value)| (key.to_ascii_uppercase(), value))
                .collect();
            for device in &mut scan.devices {
                if let Some(found) = upper_index.get(&device.device_id.to_ascii_uppercase()) {
                    device.driver = Some(found.clone());
                }
            }
        }
        Err(error) => scan.notes.push(error),
    }
    scan.drivers_enriched = true;
    scan
}

/// Non-Windows honest negative: the Driver Hub answers a Windows-specific
/// community pain (post-clean-install driver chaos). Linux has its own
/// mature tooling and — per the pain map's explicit guidance — duplication
/// of the Linux niche is not the product's value.
#[cfg(not(windows))]
pub fn scan_fast() -> Result<DeviceScan, String> {
    Err("device health scanning is Windows-specific: WMI/PnP does not exist on this platform".to_owned())
}

#[cfg(not(windows))]
pub fn enrich_drivers(mut scan: DeviceScan) -> DeviceScan {
    scan.drivers_enriched = true;
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(problem_code: u32) -> DeviceNode {
        DeviceNode {
            name: "Test".to_owned(),
            device_id: "ACPI\\TEST\\1".to_owned(),
            pnp_class: "System".to_owned(),
            status: if problem_code == 0 { "OK" } else { "Error" }.to_owned(),
            problem_code,
            hardware_ids: vec!["ACPI\\TEST".to_owned()],
            manufacturer: String::new(),
            service: String::new(),
            driver: None,
        }
    }

    #[test]
    fn phantom_is_not_a_problem() {
        assert_eq!(classify(45), Health::NotPresent);
        assert_eq!(classify(0), Health::Working);
        assert_eq!(classify(22), Health::Disabled);
        assert_eq!(classify(28), Health::Problem(28));
        assert_eq!(classify(10), Health::Problem(10));
    }

    #[test]
    fn scan_partitioning_excludes_phantoms_from_problems() {
        let scan = DeviceScan {
            devices: vec![node(0), node(45), node(28), node(22), node(10)],
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        assert_eq!(scan.problem_devices().count(), 2);
        assert_eq!(scan.disabled_devices().count(), 1);
        assert_eq!(scan.working_count(), 1);
        assert_eq!(scan.phantom_count(), 1);
    }

    #[test]
    fn problem_code_table_covers_the_clean_install_big_three() {
        // Pain-map reality: 28 (no driver), 10 (cannot start — the I2C HID
        // touchpad signature failure), 43 (device reported failure).
        assert_eq!(problem_code_key(28), Some("cm28"));
        assert_eq!(problem_code_key(10), Some("cm10"));
        assert_eq!(problem_code_key(43), Some("cm43"));
        assert!(problem_code_key(65535).is_none());
    }

    #[test]
    fn pattern_matching_is_case_insensitive_and_checks_hardware_ids() {
        let mut device = node(0);
        device.device_id = "acpi\\amr1217\\4&1e08d77e&0".to_owned();
        device.hardware_ids = vec!["acpi\\amr1217".to_owned()];
        assert!(node_matches_pattern(&device, "AMR1217"));
        assert!(!node_matches_pattern(&device, "MDA6655"));
    }
}
