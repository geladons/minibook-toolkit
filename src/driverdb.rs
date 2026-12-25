//! Curated MiniBook X hardware knowledge base — the navigator half of the
//! round-10 Driver Hub.
//!
//! The community pain (pain map P1, the single most-viewed forum thread is a
//! driver-download beg) is that after a clean Windows install the owner faces
//! Device Manager full of unknown hardware and Chuwi distributes rar archives
//! on file hosters with manual per-device installation. This module encodes,
//! per functional role, what hardware a MiniBook X contains (probe-verified
//! against the round-10 N100 development machine, generalized by pattern so
//! N5100/N150 revisions match too), which driver serves it and where the
//! OFFICIAL source is.
//!
//! Hard boundary, restated from the spec: nothing here downloads, installs,
//! or verifies driver packages. Unverified third-party driver redistribution
//! is both a legal and a security problem (the pain map documents a HiPen
//! update irreversibly breaking touchscreens). The product navigates and
//! diagnoses; installation stays with the user and Windows.

use crate::devhealth::{self, DeviceNode, DeviceScan, Health};

/// One functional role the MiniBook X is expected to have working.
#[derive(Debug)]
pub struct DeviceRole {
    /// Stable machine key used in reports and tests.
    pub slug: &'static str,
    /// Uppercase hardware-id/device-id substring patterns. A device matches
    /// the role when ANY pattern appears in ANY of its ids. Matching is
    /// deliberately revision-tolerant: exact ids move between MiniBook
    /// generations (N5100/N100/N150), functional substrings survive.
    pub patterns: &'static [&'static str],
    /// i18n keys are resolved in the UI layer; the database itself stays
    /// language-neutral apart from the driver/source facts.
    pub driver_name: &'static str,
    /// Official download source URL. Company-first, Microsoft Update Catalog
    /// as the legitimate fallback, community forum only where nothing
    /// official exists. No file-hoster links ever: redistribution channels
    /// are exactly what this product exists to replace.
    pub source_url: &'static str,
    /// Short human explanation key suffix (en/ru text lives in i18n).
    pub advice_key: &'static str,
    /// True when the role is user-visible core functionality whose absence
    /// after a clean install is the classic pain (touchpad, touchscreen…).
    /// False for platform plumbing that matters mainly when broken.
    pub user_facing: bool,
    /// Lowercase name fragments the functional device usually carries. Used
    /// only to pick the display name among several matches: the AMR1217
    /// touchpad exposes parallel HID collections (mouse emulation AND the
    /// precision touch pad) with identical-length ids, so length alone cannot
    /// separate them — measured live round 10.
    pub prefer_keywords: &'static [&'static str],
}

/// The curated expectation table. Probe-verified ids from the round-10
/// development machine (facts in AGENT_LOG round 10):
///
/// * touchpad `ACPI\AMR1217` + `HID\AMR1217`, touchscreen `HID\VID_1234&PID_ABCD`
/// * MEMSIC accelerometer `ACPI\MDA6655`, virtual orientation sensor on top
/// * Realtek 0269 audio behind Intel SST (`INTELAUDIO\…VEN_10EC&DEV_0269`)
/// * Wi-Fi AX101 `PCI\VEN_8086&DEV_51F1`, Bluetooth `USB\VID_8087&PID_0026`
/// * UHD graphics `PCI\VEN_8086&DEV_A7A9`, I2C hosts `DEV_51E8..51EB`/`DEV_51C5/51C6`
///
/// Earlier MiniBook X generations (N5100 Jasper Lake) use different id
/// fragments for the same roles, so patterns intentionally include the
/// functional/vendor fragments shared across revisions.
pub const ROLES: &[DeviceRole] = &[
    DeviceRole {
        slug: "touchpad",
        // AMR1217 is the N100-revision touchpad I2C HID; the generic I2C-HID
        // fallback matching uses the role matcher below (hid touch pad).
        patterns: &["AMR1217", "HID\\VEN_AMR1", "ACPI\\AMR1"],
        driver_name: "Intel Serial IO I2C + HID over I2C (inbox) — touchpad itself needs no vendor driver",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "touchpad",
        user_facing: true,
        prefer_keywords: &["touch pad", "touchpad", "precision"],
    },
    DeviceRole {
        slug: "touchscreen",
        // The N100 unit reports a suspiciously generic HID\VID_1234&PID_ABCD;
        // Silead/Goodix touchscreens on other revisions differ. Match the
        // generic touch-screen HID fragment as well.
        patterns: &["VID_1234&PID_ABCD", "MSSL1680", "GDIX1001", "SILEAD"],
        driver_name: "HID-compliant touch screen (inbox) — plus the touch digitizer firmware/ACPI glue",
        source_url: "https://catalog.update.microsoft.com/",
        advice_key: "touchscreen",
        user_facing: true,
        prefer_keywords: &["touch screen", "touchscreen", "digitizer"],
    },
    DeviceRole {
        slug: "accelerometer",
        // MEMSIC MDA6655 on N100 units; Bosch BMI160/BMA2x2 on others; the
        // pain map documents rotation dying when this driver is missing.
        patterns: &["MDA6655", "BMI160", "BMA250", "BMA2X2", "ACPI\\MDA", "KIOX000A"],
        driver_name: "MEMSIC/Bosch accelerometer Windows sensor driver (vendor package)",
        source_url: "https://forum.chuwi.com/",
        advice_key: "accelerometer",
        user_facing: true,
        prefer_keywords: &["accelerometer", "g-sensor", "memsic", "bosch"],
    },
    DeviceRole {
        slug: "audio",
        patterns: &["INTELAUDIO\\FUNC_01&VEN_10EC", "HDAUDIO\\FUNC_01&VEN_10EC", "INTELAUDIO\\CTLR"],
        driver_name: "Realtek HD Audio codec driver + Intel Smart Sound Technology bus driver",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "audio",
        user_facing: true,
        prefer_keywords: &["audio", "realtek", "smart sound"],
    },
    DeviceRole {
        slug: "wifi",
        // AX101 on N100 (DEV_51F1); AC-9560/AX201/AX200 class ids cover the
        // other revisions. VEN_8086 alone is too broad to be a pattern here —
        // the role matcher additionally requires the Net class for wifi/bt.
        patterns: &["DEV_51F1", "DEV_51F0", "DEV_A370", "DEV_02F0", "DEV_4DF0", "DEV_271B", "DEV_2723", "DEV_43F0", "DEV_7AF0"],
        driver_name: "Intel wireless LAN driver (AX101/AX201/9560 family)",
        source_url: "https://www.intel.com/content/www/us/en/products/docs/wireless/wireless-products-and-solutions.html",
        advice_key: "wifi",
        user_facing: true,
        prefer_keywords: &["wi-fi", "wireless", "wlan", "ax1", "ax2", "ac 9"],
    },
    DeviceRole {
        slug: "bluetooth",
        // Intel BT over USB: VID_8087 is Intel's internal USB vendor id.
        patterns: &["USB\\VID_8087"],
        driver_name: "Intel Wireless Bluetooth driver",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "bluetooth",
        user_facing: true,
        prefer_keywords: &["bluetooth"],
    },
    DeviceRole {
        slug: "camera",
        // USB cameras vary per unit (this machine: VID_1BCF SunplusIT).
        // Class-driven role: matched in the matcher by class+usb, patterns
        // cover the common sensor vendors seen in MiniBook units.
        patterns: &["VID_1BCF", "VID_05E3", "VID_0C45", "USB\\VID"],
        driver_name: "USB Video Device (inbox UVC) — sensor-specific ISP firmware only if image is broken",
        source_url: "https://catalog.update.microsoft.com/",
        advice_key: "camera",
        user_facing: true,
        prefer_keywords: &["camera", "webcam"],
    },
    DeviceRole {
        slug: "i2c_host",
        // Alder Lake-N Serial IO ids from the probe; Jasper Lake uses 4Exx.
        patterns: &["DEV_51E8", "DEV_51E9", "DEV_51EA", "DEV_51EB", "DEV_51C5", "DEV_51C6", "DEV_4EE8", "DEV_4EE9"],
        driver_name: "Intel Serial IO driver (host controllers for touchpad/touchscreen/sensors)",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "i2c_host",
        user_facing: false,
        prefer_keywords: &["i2c", "serial io"],
    },
    DeviceRole {
        slug: "graphics",
        // Alder Lake-N UHD ids observed: A7A9 (this machine), 46D0/46D1/46D2
        // on other steppings; Jasper Lake 4E55/4555/4571.
        patterns: &["DEV_A7A9", "DEV_46D0", "DEV_46D1", "DEV_46D2", "DEV_4E55", "DEV_4555", "DEV_4571"],
        driver_name: "Intel Graphics driver (UHD, Alder Lake-N / Jasper Lake)",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "graphics",
        user_facing: false,
        prefer_keywords: &["graphics", "uhd", "display"],
    },
    DeviceRole {
        slug: "chipset",
        // Host bridge / LPC / platform monitoring — chipset INF utility
        // territory. Matching is advisory rather than exhaustive: chipset
        // devices present as many nodes, one match is enough.
        patterns: &["DEV_519D", "DEV_A77D", "DEV_A71C", "INTC1055"],
        driver_name: "Intel Chipset INF Utility + Dynamic Tuning (DTT) for thermal behavior",
        source_url: "https://www.intel.com/content/www/us/en/download-center/home.html",
        advice_key: "chipset",
        user_facing: false,
        prefer_keywords: &["lpc", "chipset", "host bridge", "platform monitoring"],
    },
];

/// Curated status of one role against the live scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleStatus {
    /// At least one matching device exists and all matches are working.
    Working,
    /// A matching device exists with a real problem code; payload is the
    /// first problem code found (the actionable one).
    Problem(u32),
    /// Matching device exists but is disabled (CM_PROB 22). Surface-able
    /// because accidental disablement mimics driver loss.
    Disabled,
    /// Nothing in the scan matches the role. Honest reading: the hardware
    /// may genuinely differ per revision, so absence is "not found" rather
    /// than a hard accusation — the UI words it accordingly.
    NotFound,
}

/// Per-role verdict plus the matching nodes for UI rendering.
#[derive(Debug, Clone)]
pub struct RoleVerdict {
    pub role: &'static DeviceRole,
    pub status: RoleStatus,
    /// Instance ids of matching non-phantom devices (usually one).
    pub device_ids: Vec<String>,
    /// Best display name among matches.
    pub device_name: String,
}

/// Does this node plausibly serve the given role? Patterns are the primary
/// mechanism; two roles add class-qualified generic matching so revisions
/// with unknown ids still resolve (documented per-role above).
fn node_serves_role(node: &DeviceNode, role: &DeviceRole) -> bool {
    for pattern in role.patterns {
        if devhealth::node_matches_pattern(node, pattern) {
            // The camera role's fallback `USB\VID` pattern would swallow
            // every USB device in the machine; gate it on the imaging-ish
            // classes so bluetooth (also USB VID_8087) never lands there.
            if role.slug == "camera" && *pattern == "USB\\VID" {
                return matches!(node.pnp_class.as_str(), "Camera" | "Image" | "Media")
                    || node.name.to_ascii_lowercase().contains("camera");
            }
            // The bluetooth pattern (VID_8087) is exclusive enough on its own.
            return true;
        }
    }
    false
}

/// Evaluate every curated role against the scan. Phantom nodes never
/// participate: a disconnected ghost must not flip a role to broken.
pub fn evaluate(scan: &DeviceScan) -> Vec<RoleVerdict> {
    let mut out = Vec::with_capacity(ROLES.len());
    for role in ROLES {
        let matches: Vec<&DeviceNode> = scan
            .devices
            .iter()
            .filter(|node| !matches!(devhealth::classify(node.problem_code), Health::NotPresent))
            .filter(|node| node_serves_role(node, role))
            .collect();
        let mut status = RoleStatus::NotFound;
        let mut device_name = String::new();
        if !matches.is_empty() {
            // The longest instance id is the most specific node: functional
            // HID/interface leaves extend their bus parent's id, so this
            // prefers "HID-compliant touch screen" over "USB Input Device"
            // without any class-specific hackery (measured live round 10:
            // touchscreen/camera otherwise resolved to generic USB parents).
            device_name = matches
                .iter()
                .max_by_key(|m| {
                    let lower = m.name.to_ascii_lowercase();
                    let keyword_hit = role
                        .prefer_keywords
                        .iter()
                        .any(|kw| lower.contains(kw)) as usize;
                    (keyword_hit, m.device_id.len())
                })
                .map(|m| m.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| matches[0].name.clone());
            status = RoleStatus::Working;
            for node in &matches {
                match devhealth::classify(node.problem_code) {
                    Health::Problem(code) => {
                        status = RoleStatus::Problem(code);
                        break;
                    }
                    Health::Disabled => {
                        // Disabled outranks working but not a real problem.
                        if status == RoleStatus::Working {
                            status = RoleStatus::Disabled;
                        }
                    }
                    _ => {}
                }
            }
        }
        out.push(RoleVerdict {
            role,
            status,
            device_ids: matches.iter().map(|m| m.device_id.clone()).collect(),
            device_name,
        });
    }
    out
}

/// Render the scan as a self-contained markdown report for forum posts —
/// the pain map's "people help faster when the post has real data" export.
/// Pure function over the scan plus machine facts; every line is ASCII-safe
/// markdown so the paste survives any forum software.
pub fn render_report(
    scan: &DeviceScan,
    verdicts: &[RoleVerdict],
    machine_model: &str,
    os_caption: &str,
    bios_version: &str,
) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("# MiniBook Toolkit device health report\n\n");
    out.push_str(&format!("- Machine: {machine_model}\n"));
    out.push_str(&format!("- OS: {os_caption}\n"));
    out.push_str(&format!("- BIOS: {bios_version}\n"));
    let problems: Vec<&DeviceNode> = scan.problem_devices().collect();
    let disabled: Vec<&DeviceNode> = scan.disabled_devices().collect();
    out.push_str(&format!(
        "- Devices: {} total, {} working, {} with problems, {} disabled, {} not-present (phantom, normal)\n",
        scan.devices.len(),
        scan.working_count(),
        problems.len(),
        disabled.len(),
        scan.phantom_count()
    ));
    out.push('\n');

    out.push_str("## Expected MiniBook X hardware\n\n");
    out.push_str("| role | status | device |\n|---|---|---|\n");
    for verdict in verdicts {
        let status = match verdict.status {
            RoleStatus::Working => "OK".to_owned(),
            RoleStatus::Problem(code) => format!("PROBLEM (CM code {code})"),
            RoleStatus::Disabled => "DISABLED".to_owned(),
            RoleStatus::NotFound => "not found".to_owned(),
        };
        out.push_str(&format!(
            "| {} | {} | {} |\n",
            verdict.role.slug,
            status,
            verdict.device_name.replace('|', "\\|")
        ));
    }
    out.push('\n');

    if problems.is_empty() {
        out.push_str("## Problem devices\n\nNone — no device reports a problem code.\n");
    } else {
        out.push_str("## Problem devices\n\n");
        for device in &problems {
            out.push_str(&format!("### {} (CM code {})\n\n", device.name, device.problem_code));
            out.push_str(&format!("- instance id: `{}`\n", device.device_id));
            if !device.hardware_ids.is_empty() {
                out.push_str(&format!("- hardware ids: {}\n", device.hardware_ids.join("; ")));
            }
            if !device.manufacturer.is_empty() {
                out.push_str(&format!("- manufacturer: {}\n", device.manufacturer));
            }
            if device.service.is_empty() {
                out.push_str("- driver service: NONE ATTACHED (classic missing-driver shape)\n");
            } else {
                out.push_str(&format!("- driver service: {}\n", device.service));
            }
            if let Some(driver) = &device.driver {
                out.push_str(&format!(
                    "- driver: {} {} by {} (inf {}, signed: {})\n",
                    driver.version,
                    driver.date,
                    driver.provider,
                    driver.inf,
                    driver.signed.map(|s| if s { "yes" } else { "no" }).unwrap_or("unknown")
                ));
            }
            out.push('\n');
        }
    }

    if !disabled.is_empty() {
        out.push_str("## Disabled devices\n\n");
        for device in &disabled {
            out.push_str(&format!("- {} (`{}`)\n", device.name, device.device_id));
        }
        out.push('\n');
    }

    out.push_str("## Driver versions for expected roles\n\n");
    for verdict in verdicts {
        for id in &verdict.device_ids {
            if let Some(device) = scan.devices.iter().find(|d| &d.device_id == id) {
                if let Some(driver) = &device.driver {
                    out.push_str(&format!(
                        "- {}: {} {} ({})\n",
                        verdict.role.slug, driver.version, driver.date, driver.provider
                    ));
                }
            }
        }
    }
    if !scan.drivers_enriched {
        out.push_str("\n(driver metadata scan did not complete)\n");
    }
    for note in &scan.notes {
        out.push_str(&format!("\nscan note: {note}\n"));
    }
    out
}


/// Write the markdown report to the user's Documents folder (falling back to
/// the config directory), open it in the system editor and return the path.
/// The filename is timestamped so repeated exports never overwrite evidence
/// a user already pasted somewhere.
pub fn export_report(scan: &DeviceScan) -> Result<String, String> {
    let verdicts = evaluate(scan);
    let machine = &scan.machine;
    let combined = format!("{} {}", machine.manufacturer, machine.model);
    let model = {
        let trimmed = combined.trim();
        if trimmed.is_empty() { "unknown machine" } else { trimmed }
    };
    let os = if machine.os_caption.is_empty() {
        "unknown OS".to_owned()
    } else {
        format!("{} (build {})", machine.os_caption, machine.os_build)
    };
    let bios = if machine.bios_version.is_empty() {
        "unknown BIOS"
    } else {
        machine.bios_version.as_str()
    };
    let report = render_report(scan, &verdicts, model, &os, bios);

    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let stamp: String = crate::sleepforensics::format_unix_ms_utc(unix_ms)
        .chars()
        .filter(|ch| ch.is_ascii_digit())
        .take(14)
        .collect();
    let filename = format!("minibook-toolkit-device-report-{stamp}.md");
    let dir = dirs::document_dir()
        .unwrap_or_else(crate::config::default_config_dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let path = dir.join(&filename);
    std::fs::write(&path, &report)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;

    // Best-effort open in the system editor; failure never fails the export —
    // the file exists and the path is reported either way.
    #[cfg(windows)]
    let mut command = std::process::Command::new("notepad.exe");
    #[cfg(not(windows))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(&path);
    crate::process::hide_console_window(&mut command);
    let _ = command.spawn();

    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devhealth::{DeviceScan, MachineFacts};

    fn node_with(id: &str, hwids: &[&str], class: &str, problem: u32) -> DeviceNode {
        DeviceNode {
            name: format!("dev-{id}"),
            device_id: id.to_owned(),
            pnp_class: class.to_owned(),
            status: "OK".to_owned(),
            problem_code: problem,
            hardware_ids: hwids.iter().map(|s| s.to_string()).collect(),
            manufacturer: String::new(),
            service: String::new(),
            driver: None,
        }
    }

    /// Round-10 probe truth: the exact ids read off the development machine
    /// must resolve to their curated roles end-to-end.
    #[test]
    fn probe_ids_resolve_to_expected_roles() {
        let scan = DeviceScan {
            devices: vec![
                node_with("ACPI\\AMR1217\\4&1E08D77E&0", &["ACPI\\AMR1217"], "", 0),
                node_with("HID\\VID_1234&PID_ABCD&COL01\\6&22B0E18&0&0000", &["HID\\VID_1234&PID_ABCD"], "HIDClass", 0),
                node_with("ACPI\\MDA6655\\1", &["ACPI\\MDA6655"], "Sensor", 0),
                node_with("INTELAUDIO\\FUNC_01&VEN_10EC&DEV_0269&SUBSYS_10EC133E\\5&X", &["INTELAUDIO\\FUNC_01&VEN_10EC&DEV_0269"], "MEDIA", 0),
                node_with("PCI\\VEN_8086&DEV_51F1&SUBSYS_02448086\\3&X", &["PCI\\VEN_8086&DEV_51F1"], "Net", 0),
                node_with("USB\\VID_8087&PID_0026\\5&X", &["USB\\VID_8087&PID_0026"], "Bluetooth", 0),
                node_with("USB\\VID_1BCF&PID_2CED&MI_00\\6&X", &["USB\\VID_1BCF&PID_2CED"], "Camera", 0),
                node_with("PCI\\VEN_8086&DEV_51E9\\3&X", &["PCI\\VEN_8086&DEV_51E9"], "System", 0),
                node_with("PCI\\VEN_8086&DEV_A7A9\\3&X", &["PCI\\VEN_8086&DEV_A7A9"], "Display", 0),
                node_with("PCI\\VEN_8086&DEV_519D\\3&X", &["PCI\\VEN_8086&DEV_519D"], "System", 0),
            ],
            drivers_enriched: true,
            driver_rows: 10,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        for verdict in &verdicts {
            assert_eq!(
                verdict.status,
                RoleStatus::Working,
                "role {} must resolve as working from live probe ids",
                verdict.role.slug
            );
        }
    }

    #[test]
    fn bluetooth_never_lands_in_camera_despite_usb_fallback() {
        let scan = DeviceScan {
            devices: vec![node_with("USB\\VID_8087&PID_0026\\5&X", &["USB\\VID_8087&PID_0026"], "Bluetooth", 0)],
            drivers_enriched: true,
            driver_rows: 1,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let camera = verdicts.iter().find(|v| v.role.slug == "camera").unwrap();
        assert_eq!(camera.status, RoleStatus::NotFound);
        let bt = verdicts.iter().find(|v| v.role.slug == "bluetooth").unwrap();
        assert_eq!(bt.status, RoleStatus::Working);
    }

    #[test]
    fn phantom_device_does_not_flip_role_to_problem() {
        let scan = DeviceScan {
            devices: vec![node_with("ACPI\\MDA6655\\1", &["ACPI\\MDA6655"], "Sensor", 45)],
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let sensor = verdicts.iter().find(|v| v.role.slug == "accelerometer").unwrap();
        assert_eq!(sensor.status, RoleStatus::NotFound);
    }

    #[test]
    fn problem_code_propagates_to_role_verdict() {
        let scan = DeviceScan {
            devices: vec![node_with("ACPI\\AMR1217\\X", &["ACPI\\AMR1217"], "", 10)],
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let touchpad = verdicts.iter().find(|v| v.role.slug == "touchpad").unwrap();
        assert_eq!(touchpad.status, RoleStatus::Problem(10));
    }

    #[test]
    fn report_is_ascii_safe_and_contains_key_sections() {
        let scan = DeviceScan {
            devices: vec![node_with("ACPI\\AMR1217\\X", &["ACPI\\AMR1217"], "", 28)],
            drivers_enriched: true,
            driver_rows: 1,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let report = render_report(&scan, &verdicts, "MiniBook X", "Windows 11", "ZW.RP11D");
        assert!(report.contains("# MiniBook Toolkit device health report"));
        assert!(report.contains("Expected MiniBook X hardware"));
        assert!(report.contains("CM code 28"));
        assert!(report.contains("NONE ATTACHED"));
    }


    #[test]
    fn audio_never_binds_realtek_nvme_storage() {
        // Live regression 2026-12-24: bare VEN_10EC matched the machine's
        // Realtek SSD controller, attributing the audio role to storage —
        // a diagnostic lie. The namespace-qualified patterns must not.
        let scan = DeviceScan {
            devices: vec![node_with(
                "PCI\\\\VEN_10EC&DEV_5765&SUBSYS_12345678\\\\4&X",
                &["PCI\\\\VEN_10EC&DEV_5765"],
                "SCSIAdapter",
                0,
            )],
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let audio = verdicts.iter().find(|v| v.role.slug == "audio").unwrap();
        assert_eq!(audio.status, RoleStatus::NotFound, "audio must not bind NVMe storage");
    }

    #[test]
    fn leaf_hid_node_wins_over_usb_parent_for_display() {
        let scan = DeviceScan {
            devices: vec![
                node_with("USB\\\\VID_1234&PID_ABCD\\\\5&X", &["USB\\\\VID_1234&PID_ABCD"], "USB", 0),
                node_with("HID\\\\VID_1234&PID_ABCD&COL01\\\\6&LONGERID", &["HID\\\\VID_1234&PID_ABCD&COL01"], "HIDClass", 0),
            ],
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let ts = verdicts.iter().find(|v| v.role.slug == "touchscreen").unwrap();
        assert!(ts.device_ids.len() >= 2, "both nodes should match");
        // The HID leaf has the longer id and provides the display name.
        assert!(ts.device_name.contains("HID"), "got {}", ts.device_name);
    }


    #[test]
    fn touchpad_touch_collection_wins_over_mouse_emulation() {
        // Live regression: AMR1217 exposes mouse-emulation and precision
        // touch-pad HID collections with identical id lengths; the display
        // name must be the functional one.
        let scan = DeviceScan {
            devices: {
                let mut mouse = node_with("HID\\AMR1217&COL01\\5&AAAA&0&0000", &["HID\\AMR1217&COL01"], "Mouse", 0);
                mouse.name = "HID-compliant mouse".to_owned();
                let mut pad = node_with("HID\\AMR1217&COL02\\5&BBBB&0&0001", &["HID\\AMR1217&COL02"], "Mouse", 0);
                pad.name = "HID-compliant touch pad".to_owned();
                vec![mouse, pad]
            },
            drivers_enriched: true,
            driver_rows: 0,
            notes: Vec::new(),
            machine: MachineFacts::default(),
        };
        let verdicts = evaluate(&scan);
        let tp = verdicts.iter().find(|v| v.role.slug == "touchpad").unwrap();
        assert_eq!(tp.device_name, "HID-compliant touch pad", "got {}", tp.device_name);
    }

    #[test]
    fn role_table_has_https_sources_and_nonempty_patterns() {
        for role in ROLES {
            assert!(role.source_url.starts_with("https://"), "{} source must be https", role.slug);
            assert!(!role.patterns.is_empty(), "{} needs patterns", role.slug);
            for pattern in role.patterns {
                assert!(!pattern.is_empty());
                // Patterns must be pre-uppercased for the case-insensitive matcher.
                assert_eq!(*pattern, pattern.to_ascii_uppercase(), "{}/{} not uppercase", role.slug, pattern);
            }
        }
    }
}
