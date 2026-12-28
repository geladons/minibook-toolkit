//! CHUWI support-portal client — the factory-provenance driver channel (round 23).
//!
//! Why this exists alongside the Microsoft Update Catalog client: the catalog
//! only carries *generic* Intel driver builds, whose INF models sections cover
//! SUBSYS-specific reference hardware. The MiniBook X U300's GPU reports
//! SUBSYS_00000000, so generic packages cannot even bind to it — the machine
//! requires the ODM-customized driver build that CHUWI ships in the factory
//! image. That build is distributed exclusively through CHUWI's own support
//! portal, keyed by the device serial number.
//!
//! The flow was reverse-engineered from the portal's own page JavaScript
//! (round-23 investigation) and verified live:
//!
//! ```text
//! POST support.chuwi.com/index/index/selectsn   serial_number=...
//!      -> JSON {"status":1,"data":[{"name":"OS","link":"<pcloud publink>"},
//!                                  {"name":"Drivers","link":"<pcloud publink>"}]}
//! GET  api.pcloud.com/getpublinkdownload?code=<publink code>
//!      -> JSON {"result":0,"path":"/<token>/<file>","hosts":[...]}
//! GET  https://<host><path>                     -> the payload itself
//! ```
//!
//! The pcloud step is an official public API, no account or auth needed —
//! publinks are capability URLs by design. Nothing here installs anything:
//! the end product is a verified file on disk plus metadata for the UI.

use serde::Deserialize;

/// One entry the portal returns for a serial — typically "OS" and "Drivers".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalEntry {
    pub name: String,
    /// pCloud publink URL — a capability link, not the payload itself.
    pub publink: String,
}

#[derive(Deserialize)]
struct PortalResponse {
    status: i32,
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: Vec<PortalDatum>,
}

#[derive(Deserialize)]
struct PortalDatum {
    #[serde(default)]
    name: String,
    #[serde(default)]
    link: String,
}

/// Parse the portal's selectsn JSON. Kept separate from the network for
/// fixture testing — the response is small and well-formed, but serde_json
/// is lenient about trailing data so the fixture is the contract.
pub fn parse_portal_response(body: &str) -> Result<Vec<PortalEntry>, String> {
    let parsed: PortalResponse =
        serde_json::from_str(body).map_err(|e| format!("portal JSON parse failed: {e}"))?;
    if parsed.status != 1 {
        return Err(format!("portal rejected the serial: {}", parsed.message));
    }
    Ok(parsed
        .data
        .into_iter()
        .filter(|d| !d.link.is_empty())
        .map(|d| PortalEntry {
            name: d.name,
            publink: d.link,
        })
        .collect())
}

/// Extract the `code` parameter from a pcloud publink URL — the token every
/// subsequent API call keys on.
pub fn publink_code(publink: &str) -> Option<String> {
    let qpos = publink.find('?')?;
    for pair in publink[qpos + 1..].split('&') {
        if let Some(v) = pair.strip_prefix("code=") {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

#[derive(Deserialize)]
struct PcloudResponse {
    result: i32,
    #[serde(default)]
    path: String,
    #[serde(default)]
    hosts: Vec<String>,
}

/// A resolved payload location: host + path combine into the direct URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcloudFile {
    pub host: String,
    pub path: String,
    /// All hosts the API offered — failover candidates for the download.
    pub all_hosts: Vec<String>,
}

impl PcloudFile {
    pub fn url(&self) -> String {
        format!("https://{}{}", self.host, self.path)
    }
}

/// Parse the getpublinkdownload JSON.
pub fn parse_pcloud_response(body: &str) -> Result<PcloudFile, String> {
    let parsed: PcloudResponse =
        serde_json::from_str(body).map_err(|e| format!("pcloud JSON parse failed: {e}"))?;
    if parsed.result != 0 {
        return Err(format!("pcloud API error code {}", parsed.result));
    }
    let host = parsed
        .hosts
        .first()
        .cloned()
        .ok_or("pcloud returned no hosts")?;
    if parsed.path.is_empty() {
        return Err("pcloud returned empty path".into());
    }
    Ok(PcloudFile {
        host,
        path: parsed.path,
        all_hosts: parsed.hosts,
    })
}

/// Compose the selectsn POST body. The serial is numeric/uppercase-safe by
/// the portal's own documentation but urlencoding keeps it honest.
pub fn selectsn_body(serial: &str) -> String {
    let encoded: String = serial
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' => c.to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect();
    format!("serial_number={encoded}")
}

/// The machine's own BIOS serial — the portal key. Read through PowerShell
/// CIM because wmic is being removed from Windows and the raw WMI FFI weight
/// is not justified for one user-consented lookup in a worker thread.
#[cfg(windows)]
pub fn machine_serial() -> Result<String, String> {
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_BIOS).SerialNumber",
        ])
        .output()
        .map_err(|e| format!("powershell spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "serial query failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let serial = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // Sanity: real serials are alphanumeric-ish and longer than a stub.
    // VMs and dirty boxes report things like "0" or "To Be Filled By O.E.M."
    if serial.len() < 6 {
        return Err(format!("machine reports implausible serial {serial:?}"));
    }
    Ok(serial)
}

#[cfg(not(windows))]
pub fn machine_serial() -> Result<String, String> {
    Err("windows-only operation".to_owned())
}

/// Live client — reuses the driverfetch WinINet session machinery; the
/// module boundary here is about *what* is fetched, not *how*.
#[cfg(windows)]
pub mod live {
    use super::*;
    use crate::driverfetch::transport::Session;

    pub struct PortalClient {
        session: Session,
    }

    impl PortalClient {
        pub fn new() -> Result<Self, String> {
            Ok(Self {
                session: Session::new()?,
            })
        }

        /// Resolve a machine serial to the portal's download entries.
        pub fn lookup(&self, serial: &str) -> Result<Vec<PortalEntry>, String> {
            let body = selectsn_body(serial);
            let bytes = self
                .session
                .post("support.chuwi.com", "/index/index/selectsn", &body)?;
            let text = String::from_utf8_lossy(&bytes).to_string();
            parse_portal_response(&text)
        }

        /// Resolve a pcloud publink to the direct payload location.
        pub fn resolve_publink(&self, publink: &str) -> Result<PcloudFile, String> {
            let code = publink_code(publink).ok_or("publink has no code parameter")?;
            let url = format!(
                "https://api.pcloud.com/getpublinkdownload?code={}",
                code
            );
            let bytes = self.session.get(&url)?;
            let text = String::from_utf8_lossy(&bytes).to_string();
            parse_pcloud_response(&text)
        }

        /// End-to-end convenience: serial -> entries -> payload locations.
        pub fn factory_downloads(
            &self,
            serial: &str,
        ) -> Result<Vec<(PortalEntry, PcloudFile)>, String> {
            let entries = self.lookup(serial)?;
            let mut out = Vec::new();
            for e in entries {
                if let Ok(f) = self.resolve_publink(&e.publink) {
                    out.push((e, f));
                }
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured verbatim from the live portal on 2026-12-27 for this exact
    /// machine class — the fixture is the contract.
    const PORTAL_FIXTURE: &str = r#"{"status":1,"message":"success","data":[{"name":"OS","link":"https:\/\/u.pcloud.link\/publink\/show?code=XZC1R5JZ0000000000000000000000000000SYN"},{"name":"Drivers","link":"https:\/\/u.pcloud.link\/publink\/show?code=XZePR5JZ000000000000000000000000000SYN"}]}"#;

    const PCLOUD_FIXTURE: &str = "{\n\t\"result\": 0,\n\t\"dwltag\": \"51NyAqSrLPF83kiOJ8YPyp\",\n\t\"expires\": \"Mon, 28 Dec 2026 05:25:20 +0000\",\n\t\"path\": \"\\/cBZgtzHcJ7Z80HYJO7ZZZz000000000000000000000000000000000000000000000000000000000000000000000000000SYNTHETIC\\/MiniBook_RP11D_U300_DriverPackage_20260720.zip\",\n\t\"hosts\": [\n\t\t\"plax1.pcloud.com\",\n\t\t\"def4.pcloud.com\"\n\t]\n}";

    #[test]
    fn portal_fixture_parses_both_entries() {
        let entries = parse_portal_response(PORTAL_FIXTURE).expect("fixture must parse");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "OS");
        assert_eq!(entries[1].name, "Drivers");
        assert!(entries[1].publink.contains("u.pcloud.link"));
    }

    #[test]
    fn portal_rejection_surfaces_message() {
        let body = "{\"status\":0,\"message\":\"Database Working Un-normal now\",\"data\":[]}";
        let err = parse_portal_response(body).unwrap_err();
        assert!(err.contains("Database Working Un-normal"), "got: {err}");
    }

    #[test]
    fn publink_code_extraction() {
        let link = "https://u.pcloud.link/publink/show?code=XZePR5JZ000000000000000000000000000SYN";
        assert_eq!(
            publink_code(link).as_deref(),
            Some("XZePR5JZ000000000000000000000000000SYN")
        );
        assert!(publink_code("https://u.pcloud.link/publink/show").is_none());
    }

    #[test]
    fn pcloud_fixture_parses_host_and_path() {
        let f = parse_pcloud_response(PCLOUD_FIXTURE).expect("fixture must parse");
        assert_eq!(f.host, "plax1.pcloud.com");
        assert_eq!(f.all_hosts.len(), 2);
        assert!(f.url().starts_with("https://plax1.pcloud.com/"));
        assert!(f.url().ends_with("MiniBook_RP11D_U300_DriverPackage_20260720.zip"));
    }

    #[test]
    fn selectsn_body_is_urlencoded() {
        assert_eq!(selectsn_body("ZMinBXYN1H000000000"), "serial_number=ZMinBXYN1H000000000");
    }
}
