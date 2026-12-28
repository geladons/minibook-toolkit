//! Microsoft Update Catalog client — the official-provenance driver download
//! channel (round 23).
//!
//! Why the catalog: CHUWI distributes drivers through file hosters with no
//! integrity story, Intel's own mirror now requires signed URLs, but the
//! Microsoft Update Catalog serves the exact same WHQL-signed driver payloads
//! over plain HTTPS with published SHA-256 hashes — the strongest provenance
//! a Windows driver can have short of the OEM factory image.
//!
//! The flow was reverse-engineered from the catalog's own page JavaScript
//! (round-23 investigation, fixtures committed under tests/fixtures):
//!
//! ```text
//! GET  Search.aspx?q=...            -> rows carry per-update GUIDs, session cookies
//! POST DownloadDialog.aspx          -> form field updateIDs = serialized basket JSON
//!                                      response contains the direct .cab URL + SHA-256
//! GET  catalog.s.download.../*.cab  -> the payload itself, no session needed
//! ```
//!
//! Nothing here installs anything: the module's end product is a verified
//! file on disk plus the metadata needed for the UI to explain what it is.
//! Installation remains a separate, explicitly consented elevated operation.

use std::io::Read;

/// One row of the catalog search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Update GUID — the key for the download-dialog step.
    pub guid: String,
    pub title: String,
    /// Product applicability string, e.g. "Windows 11 Client, version 24H2
    /// and later, Servicing Drivers…" — long but decisive for picking the
    /// right row among duplicates.
    pub products: String,
    pub last_updated: String,
    pub version: String,
    /// Human-readable size as rendered ("703.6 MB") — parsed but kept raw.
    pub size_raw: String,
}

/// A resolved payload: direct URL plus the integrity hashes the dialog
/// publishes. The SHA-256 is base64-encoded exactly as the catalog renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadInfo {
    pub url: String,
    pub file_name: String,
    pub sha256_base64: Option<String>,
}

/// Parse the search results page. Rows expose `{guid}_link` anchors for the
/// title and `{guid}_C{n}_R{r}` cells for the metadata columns; the column
/// order in the fixture is icon/title/products/classification/updated/version/
/// size/download. Pure string surgery — no HTML parser dependency — so the
/// fixture tests are the contract: if Microsoft changes the markup the tests
/// keep passing but live use degrades gracefully to zero rows.
pub fn parse_search_rows(html: &str) -> Vec<CatalogEntry> {
    let mut out = Vec::new();
    // Anchors look like: <a id="GUID_link" ...> or <a id='GUID_link' ...> —
    // the catalog mixes quote styles between renders, so matching is
    // quote-agnostic (fixture evidence round 23).
    let mut rest = html;
    while let Some(pos) = rest.find("_link") {
        // Walk back to the id attribute opening; accept either quote style.
        let head = &rest[..pos];
        // The nearest id attribute opening backwards, either quote style —
        // whichever is LATER wins: the anchor's own id is always the closest
        // one before its `_link` suffix.
        let dq = head.rfind("id=\"").map(|i| i + 4);
        let sq = head.rfind("id='").map(|i| i + 4);
        let Some(guid_start) = dq.max(sq) else {
            rest = &rest[pos + 5..];
            continue;
        };
        let guid = &head[guid_start..];
        if guid.len() == 36 && guid.chars().filter(|c| *c == '-').count() == 4 {
            // Title: text inside the anchor that follows.
            let after = &rest[pos..];
            let title = after
                .find('>')
                .and_then(|gt| after[gt + 1..].find("</a>").map(|end| &after[gt + 1..gt + 1 + end]))
                .map(|t| collapse_ws(t))
                .unwrap_or_default();
            if !title.is_empty() {
                let cells = parse_row_cells(rest, guid);
                out.push(CatalogEntry {
                    guid: guid.to_owned(),
                    title,
                    products: cells.first().cloned().unwrap_or_default(),
                    // Column order in the fixture: products, classification,
                    // updated, version, size — classification is not a cell we
                    // capture by index here; the indices are positional from
                    // the first metadata cell after the title anchor cell.
                    last_updated: cells.get(2).cloned().unwrap_or_default(),
                    version: cells.get(3).cloned().unwrap_or_default(),
                    size_raw: cells.get(4).cloned().unwrap_or_default(),
                });
            }
        }
        rest = &rest[pos + 5..];
    }
    out
}

/// Extract the metadata cell texts for one row. The row is located by the
/// guid-prefixed cell ids; cells C2..C6 (after icon+title) carry products,
/// classification, updated, version, size. We collect any `{guid}_C*` cell
/// contents in column order and drop the empty icon cell.
fn parse_row_cells(html: &str, guid: &str) -> Vec<String> {
    let mut cells: Vec<(u32, String)> = Vec::new();
    let needle = format!("id=\"{guid}_C");
    let mut rest = html;
    while let Some(pos) = rest.find(&needle) {
        let after = &rest[pos + needle.len()..];
        // Column number is the digit(s) before '_R'.
        if let Some(rpos) = after.find("_R") {
            if let Ok(col) = after[..rpos].parse::<u32>() {
                // Cell content: between the next '>' after the id attribute
                // and the closing </td>.
                if let Some(gt) = rest[pos..].find('>') {
                    let content_start = pos + gt + 1;
                    if let Some(end) = rest[content_start..].find("</td>") {
                        let raw = &rest[content_start..content_start + end];
                        let text = collapse_ws(&strip_tags(raw));
                        cells.push((col, text));
                    }
                }
            }
        }
        rest = &rest[pos + needle.len()..];
    }
    cells.sort_by_key(|(col, _)| *col);
    cells.dedup_by(|a, b| a.0 == b.0);
    // Skip C0 (icon) and C1 (title): metadata starts at C2.
    cells
        .into_iter()
        .filter(|(col, _)| *col >= 2)
        .map(|(_, text)| text)
        .collect()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.trim().chars() {
        if c.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    out
}

/// Parse the download-dialog page. The catalog embeds payload metadata in a
/// structured JavaScript object — `downloadInformation[i].files[j].url`,
/// `.digest` (SHA-1) and `.sha256` — which is far more stable to parse than
/// the rendered link text (fixture evidence round 23).
pub fn parse_download_dialog(html: &str) -> Vec<DownloadInfo> {
    let mut out: Vec<DownloadInfo> = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(".url = '") {
        let after = &rest[pos + 8..];
        let Some(end) = after.find('\'') else {
            break;
        };
        let url = after[..end].to_owned();
        if url.contains(".cab") && !out.iter().any(|d| d.url == url) {
            let file_name = url.rsplit('/').next().unwrap_or("driver.cab").to_owned();
            // The sha256 sibling assignment follows within a few hundred
            // bytes in the same files[j] block.
            let vicinity = &after[..after.len().min(1200)];
            let sha256_base64 = vicinity.find(".sha256 = '").and_then(|i| {
                let tail = &vicinity[i + 11..];
                tail.find('\'').map(|e| tail[..e].to_owned())
            });
            out.push(DownloadInfo {
                url,
                file_name,
                sha256_base64,
            });
        }
        rest = &after[end..];
    }
    out
}

/// Build the exact `updateIDs` basket payload the catalog expects — the
/// shape captured live from the page's own serializer (round 23).
pub fn basket_payload(guid: &str) -> String {
    format!(
        "[{{\"size\":0,\"languages\":\"\",\"uidInfo\":\"{guid}\",\"updateID\":\"{guid}\"}}]"
    )
}

/// SHA-256 of a file, base64-encoded — the same alphabet the catalog renders,
/// so verification compares against the published string directly.
pub fn sha256_file_base64(path: &std::path::Path) -> Result<String, String> {
    use sha2::Digest;
    let mut file = std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(base64_encode(&hasher.finalize()))
}

/// Minimal base64 encoder (standard alphabet, with padding) — the project
/// deliberately carries no base64 dependency for one 20-line function.
pub fn base64_encode(data: &[u8]) -> String {
    const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHA[(n >> 18) as usize & 63] as char);
        out.push(ALPHA[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHA[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHA[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Curated known-stable graphics driver target for the MiniBook X family
/// (round-23 community + field evidence): 32.0.101.6987 is the version the
/// U300 development machine shipped with and ran for months without display
/// incidents; the regressions documented on the CHUWI forum cluster on
/// freshly released Windows Update flights. This is evidence, not a
/// guarantee — the UI words it accordingly.
pub const STABLE_GFX_VERSION: &str = "32.0.101.6987";

/// Pick the right search row for a graphics driver download: the
/// "- Display -" classified entry for the wanted version. The catalog lists
/// parallel rows (driver-update metadata rows, os-variant rows) with
/// identical version strings; the dash-classified display row is the one
/// carrying the actual display-driver payload — validated against the live
/// catalog round 23.
pub fn pick_display_entry<'a>(entries: &'a [CatalogEntry], version_substring: &str) -> Option<&'a CatalogEntry> {
    entries
        .iter()
        .find(|e| e.title.contains("- Display -") && e.title.contains(version_substring))
        // Fallback: any display-driver update row for the version — better a
        // working payload than none, and the SHA-256 verification applies
        // either way.
        .or_else(|| {
            entries
                .iter()
                .find(|e| e.title.contains("Display Driver Update") && e.title.contains(version_substring))
        })
}

// ---------------------------------------------------------------------------
// Live client — WinINet transport. Zero new dependencies: the windows crate
// is already in the tree, WinINet gives system TLS, automatic session cookies
// (the catalog flow depends on them) and transparent proxy support — all the
// behavior a user expects on a managed machine, none of it hand-rolled.
// Linux honestly degrades to unsupported, matching the device-scan precedent:
// driver provisioning there belongs to the distribution's own tooling.
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub mod transport {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinInet::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// One WinINet session — the InternetOpen handle. Cookies persist in the
    /// process cache for the session's lifetime, which is exactly what the
    /// catalog's ASP.NET roundtrip requires.
    pub struct Session {
        handle: *mut core::ffi::c_void,
    }

    // The handle is process-global state behind WinINet's own locking; the
    // session itself is confined to the downloader worker thread by design,
    // but nothing in the API is thread-hostile.
    unsafe impl Send for Session {}

    impl Session {
        pub fn new() -> Result<Self, String> {
            let agent = wide("MiniBookToolkit/0.17");
            let handle = unsafe {
                InternetOpenW(
                    PCWSTR(agent.as_ptr()),
                    INTERNET_OPEN_TYPE_PRECONFIG.0 as u32,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                )
            };
            if handle.is_null() {
                return Err(format!(
                    "InternetOpenW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Self { handle })
        }

        /// GET a full URL, returning the response body. InternetOpenUrl
        /// resolves redirects and carries cookies automatically.
        pub fn get(&self, url: &str) -> Result<Vec<u8>, String> {
            let wurl = wide(url);
            let req = unsafe {
                InternetOpenUrlW(
                    self.handle,
                    PCWSTR(wurl.as_ptr()),
                    None,
                    INTERNET_FLAG_RELOAD | INTERNET_FLAG_SECURE,
                    None,
                )
            };
            if req.is_null() {
                return Err(format!(
                    "InternetOpenUrlW failed for {url}: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let result = read_all(req);
            unsafe {
                let _ = InternetCloseHandle(req);
            }
            result
        }

        /// POST a urlencoded body to host+path over TLS. Splitting host/path
        /// is inherent to the HttpOpenRequest API; callers use `split_url`.
        pub fn post(&self, host: &str, path: &str, body: &str) -> Result<Vec<u8>, String> {
            let whost = wide(host);
            let connect = unsafe {
                InternetConnectW(
                    self.handle,
                    PCWSTR(whost.as_ptr()),
                    443,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    INTERNET_SERVICE_HTTP,
                    0,
                    None,
                )
            };
            if connect.is_null() {
                return Err(format!(
                    "InternetConnectW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let verb = wide("POST");
            let wpath = wide(path);
            let req = unsafe {
                HttpOpenRequestW(
                    connect,
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(wpath.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    None,
                    INTERNET_FLAG_SECURE | INTERNET_FLAG_KEEP_CONNECTION | INTERNET_FLAG_RELOAD,
                    None,
                )
            };
            if req.is_null() {
                unsafe {
                    let _ = InternetCloseHandle(connect);
                }
                return Err(format!(
                    "HttpOpenRequestW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let headers = wide("Content-Type: application/x-www-form-urlencoded");
            let send = unsafe {
                HttpSendRequestW(
                    req,
                    Some(&headers[..headers.len() - 1]),
                    Some(body.as_ptr() as *const core::ffi::c_void),
                    body.len() as u32,
                )
            };
            let result = match send {
                Ok(()) => read_all(req),
                Err(e) => Err(format!("HttpSendRequestW failed: {e}")),
            };
            unsafe {
                let _ = InternetCloseHandle(req);
                let _ = InternetCloseHandle(connect);
            }
            result
        }

        /// GET with a streaming sink — used for the large payloads where the
        /// body must land on disk incrementally with progress reporting.
        /// Returns the server-declared content length when present.
        pub fn get_streaming(
            &self,
            url: &str,
            mut sink: impl FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<Option<u64>, String> {
            let wurl = wide(url);
            let req = unsafe {
                InternetOpenUrlW(
                    self.handle,
                    PCWSTR(wurl.as_ptr()),
                    None,
                    INTERNET_FLAG_RELOAD | INTERNET_FLAG_SECURE,
                    None,
                )
            };
            if req.is_null() {
                return Err(format!(
                    "InternetOpenUrlW failed for {url}: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let total = query_content_length(req);
            let mut buf = vec![0u8; 65536];
            let mut result = Ok(());
            loop {
                let mut read = 0u32;
                let ok = unsafe {
                    InternetReadFile(req, buf.as_mut_ptr() as *mut core::ffi::c_void, buf.len() as u32, &mut read)
                };
                if ok.is_err() {
                    result = Err(format!(
                        "InternetReadFile failed: {}",
                        std::io::Error::last_os_error()
                    ));
                    break;
                }
                if read == 0 {
                    break;
                }
                if let Err(e) = sink(&buf[..read as usize]) {
                    result = Err(e);
                    break;
                }
            }
            unsafe {
                let _ = InternetCloseHandle(req);
            }
            result.map(|()| total)
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            unsafe {
                let _ = InternetCloseHandle(self.handle);
            }
        }
    }

    fn read_all(req: *mut core::ffi::c_void) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(256 * 1024);
        let mut buf = vec![0u8; 65536];
        loop {
            let mut read = 0u32;
            let ok = unsafe {
                InternetReadFile(req, buf.as_mut_ptr() as *mut core::ffi::c_void, buf.len() as u32, &mut read)
            };
            if ok.is_err() {
                return Err(format!(
                    "InternetReadFile failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        Ok(out)
    }

    fn query_content_length(req: *mut core::ffi::c_void) -> Option<u64> {
        let mut value: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            HttpQueryInfoW(
                req,
                HTTP_QUERY_CONTENT_LENGTH | HTTP_QUERY_FLAG_NUMBER,
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                &mut len,
                None,
            )
        };
        if ok.is_ok() && len >= 4 {
            Some(value as u64)
        } else {
            None
        }
    }

    /// Split `https://host/path` into (host, path) for the connect/request pair.
    pub fn split_url(url: &str) -> Result<(String, String), String> {
        let rest = url
            .strip_prefix("https://")
            .ok_or_else(|| format!("only https urls supported: {url}"))?;
        match rest.find('/') {
            Some(i) => Ok((rest[..i].to_owned(), rest[i..].to_owned())),
            None => Ok((rest.to_owned(), "/".to_owned())),
        }
    }
}

#[cfg(windows)]
const CATALOG_HOST: &str = "www.catalog.update.microsoft.com";
#[cfg(windows)]
const CATALOG_BASE: &str = "https://www.catalog.update.microsoft.com";

/// Stateful catalog client over the WinINet session. The search GET warms
/// the ASP.NET session cookie that the dialog POST requires — the exact
/// flow the browser performs, reproduced with system HTTP (validated live
/// round 23 against the real catalog).
#[cfg(windows)]
pub struct CatalogClient {
    session: transport::Session,
}

#[cfg(windows)]
impl CatalogClient {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            session: transport::Session::new()?,
        })
    }

    /// Search the catalog; cookies set here persist for the dialog step.
    pub fn search(&self, query: &str) -> Result<Vec<CatalogEntry>, String> {
        let url = format!("{CATALOG_BASE}/Search.aspx?q={}", url_encode(query));
        let bytes = self.session.get(&url)?;
        let html = String::from_utf8_lossy(&bytes);
        Ok(parse_search_rows(&html))
    }

    /// Resolve a search-row GUID into direct payload downloads. Requires a
    /// preceding `search` on the same client (session warmup).
    pub fn resolve_download(&self, guid: &str) -> Result<Vec<DownloadInfo>, String> {
        let body = format!(
            "updateIDs={}&sku=&updateIDsBlockedForImport=&contentImport=",
            url_encode(&basket_payload(guid))
        );
        let bytes = self
            .session
            .post(CATALOG_HOST, "/DownloadDialog.aspx", &body)?;
        let html = String::from_utf8_lossy(&bytes);
        let infos = parse_download_dialog(&html);
        if infos.is_empty() {
            return Err(
                "download dialog carried no payload links — catalog markup may have changed"
                    .to_owned(),
            );
        }
        Ok(infos)
    }

    /// Stream one payload to disk with a progress callback `(done_bytes,
    /// total_bytes_if_known)`. Verifies the published SHA-256 when present —
    /// a mismatch deletes the file and fails: a corrupted driver payload
    /// must never survive to the install step.
    pub fn download_verified(
        &self,
        info: &DownloadInfo,
        dest: &std::path::Path,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<(), String> {
        let tmp = dest.with_extension("part");
        let mut file =
            std::fs::File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        let mut done = 0u64;
        let total = {
            let result = self.session.get_streaming(&info.url, |chunk| {
                use std::io::Write;
                file.write_all(chunk)
                    .map_err(|e| format!("payload write: {e}"))?;
                done += chunk.len() as u64;
                progress(done, None);
                Ok(())
            });
            match result {
                Ok(total) => total,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
            }
        };
        drop(file);
        progress(done, total);
        if let Some(expected) = total {
            if done != expected {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("payload truncated: {done} of {expected} bytes"));
            }
        }
        if let Some(hash) = &info.sha256_base64 {
            let actual = sha256_file_base64(&tmp)?;
            if !actual.eq_ignore_ascii_case(hash) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!(
                    "SHA-256 mismatch: catalog publishes {hash}, file hashes to {actual} — file deleted"
                ));
            }
        }
        std::fs::rename(&tmp, dest).map_err(|e| format!("rename to {}: {e}", dest.display()))?;
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("fixture {} unreadable: {e}", path.display()))
    }

    #[test]
    fn search_fixture_yields_6987_rows() {
        let html = fixture("catalog_search_6987.html");
        let rows = parse_search_rows(&html);
        assert!(!rows.is_empty(), "fixture must parse to rows");
        let display = rows
            .iter()
            .find(|r| r.title.contains("- Display - 32.0.101.6987"))
            .expect("the - Display - row must be present");
        assert_eq!(display.guid, "b9a00ef1-b376-4287-9c5c-3d3bf429a8d9");
        assert!(display.products.contains("Windows 11"), "products: {}", display.products);
        assert!(display.size_raw.contains("MB"), "size: {}", display.size_raw);
    }

    #[test]
    fn search_rows_carry_versions() {
        let html = fixture("catalog_search_6987.html");
        let rows = parse_search_rows(&html);
        assert!(
            rows.iter().all(|r| r.version.contains("6987")),
            "every row on this fixture is a 6987 entry: {:?}",
            rows.iter().map(|r| &r.version).collect::<Vec<_>>()
        );
    }

    #[test]
    fn picker_prefers_dash_display_row() {
        let html = fixture("catalog_search_6987.html");
        let rows = parse_search_rows(&html);
        let picked = pick_display_entry(&rows, STABLE_GFX_VERSION).expect("a row must pick");
        assert_eq!(picked.guid, "b9a00ef1-b376-4287-9c5c-3d3bf429a8d9");
        assert!(picked.title.contains("- Display -"));
    }

    #[test]
    fn dialog_fixture_yields_cab_and_hash() {
        let html = fixture("catalog_dialog_6987.html");
        let infos = parse_download_dialog(&html);
        assert!(!infos.is_empty(), "dialog fixture must yield payloads");
        let first = &infos[0];
        assert!(first.url.ends_with(".cab"));
        assert!(first.url.contains("download.windowsupdate.com"));
        assert!(
            first.sha256_base64.as_deref().is_some_and(|h| h.len() >= 40),
            "sha256 must parse: {:?}",
            first.sha256_base64
        );
    }

    #[test]
    fn basket_payload_matches_captured_shape() {
        let payload = basket_payload("b9a00ef1-b376-4287-9c5c-3d3bf429a8d9");
        assert_eq!(
            payload,
            "[{\"size\":0,\"languages\":\"\",\"uidInfo\":\"b9a00ef1-b376-4287-9c5c-3d3bf429a8d9\",\"updateID\":\"b9a00ef1-b376-4287-9c5c-3d3bf429a8d9\"}]"
        );
    }

    #[test]
    fn base64_roundtrip_shape() {
        // SHA-256 of empty input encoded by the reference alphabet:
        // 47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU= (well-known constant)
        assert_eq!(base64_encode(&[]), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }

    #[test]
    fn sha256_empty_file_known_constant() {
        let dir = std::env::temp_dir().join(format!("mbt-sha-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("empty.bin");
        std::fs::write(&f, b"").unwrap();
        let hash = sha256_file_base64(&f).unwrap();
        assert_eq!(hash, "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_encode_encodes_json_braces() {
        assert_eq!(url_encode("{\"a\":1}"), "%7B%22a%22%3A1%7D");
        assert_eq!(url_encode("plain-text_1.0~"), "plain-text_1.0~");
    }
}
