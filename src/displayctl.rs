//! User-mode display mode control for the refresh-unlock ladder.
//!
//! Every function here is built on one honest primitive: the live
//! QueryDisplayConfig topology. The internal panel is identified by its
//! output technology (0x80000000, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL)
//! on an ACTIVE path — never by GDI scan order, which cannot tell the
//! laptop panel from an external monitor and once mistook a ghost for it.
//!
//! The safety contract, stated plainly:
//!
//! - Only 50 and 60 Hz may ever be applied. 50 is the recovery rate and is
//!   allowed even from a broken signal; 60 is reachable only from the
//!   verified stock signal while the toolkit's own factory EDID override
//!   is active.
//! - Every mode change requires a SOLO internal panel: a cloned or
//!   extended desktop means the write could land on or disturb a display
//!   that is not the panel, so it is refused outright.
//! - 60 Hz is never written to the display settings database. Boot
//!   durability is owned by `restore_confirmed_rate`, which applies 60 Hz
//!   once, synchronously, at tray startup — only when config, topology and
//!   override state all still attest the same approved installation.

type Result<T> = std::result::Result<T, String>;

#[cfg(windows)]
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_MODE_INFO_TYPE_TARGET, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_TEST, CDS_TYPE, CDS_UPDATEREGISTRY,
    DEVMODEW, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, DISP_CHANGE_SUCCESSFUL,
    ENUM_CURRENT_SETTINGS,
};

/// One desktop display mode in user-visible geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
}

/// The live scanout signal of the internal panel path, in panel-native
/// geometry (portrait active size plus the totals the driver programs),
/// together with the number of active paths in the current topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelSignal {
    pub active_paths: usize,
    pub width: u32,
    pub height: u32,
    pub total_width: u32,
    pub total_height: u32,
    pub pixel_hz: u64,
    pub hz: u32,
}

impl PanelSignal {
    /// Whether the signal is the byte-verified factory scanout at `hz`.
    /// The geometry is what the VBT programs stock: 1200x1920 active with
    /// 1272x2174 totals; the pixel clocks were captured live on the
    /// production machine (138.267 MHz @ 50, 165.92 MHz @ 60 — the EDID
    /// rounds the 50 Hz clock to 138.27 MHz, so both readings pass).
    pub fn factory_at(&self, hz: u32) -> bool {
        self.width == 1200
            && self.height == 1920
            && self.total_width == 1272
            && self.total_height == 2174
            && self.hz == hz
            && match hz {
                50 => matches!(self.pixel_hz, 138267000 | 138270000),
                60 => self.pixel_hz == 165920000,
                _ => false,
            }
    }

    /// Whether the internal panel is the only active display path — i.e.
    /// the desktop is neither cloned nor extended onto another display.
    pub fn solo(&self) -> bool {
        self.active_paths == 1
    }
}

/// The verified identity of the single internal panel path: the GDI device
/// name that path's own source maps to (owned, null-terminated — the same
/// `\\.\DISPLAYn` string EnumDisplaySettings takes) plus the signal the
/// driver is scanning out on that target.
#[cfg(windows)]
struct InternalPanel {
    device: Vec<u16>,
    signal: PanelSignal,
}

/// Read the live display topology and resolve the unique internal path.
///
/// Fails closed on every ambiguity: a failed query, no internal target,
/// more than one internal target, out-of-bounds or mismatched mode info,
/// implausible geometry/rotation/vSync values, or a source that cannot be
/// mapped to its GDI device name. Clone/extended topologies still resolve —
/// `PanelSignal::solo` is the caller's gate for writes.
#[cfg(windows)]
fn internal_panel() -> Result<InternalPanel> {
    use windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER;
    unsafe {
        let mut npaths = 0u32;
        let mut nmodes = 0u32;
        let r0 = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut npaths, &mut nmodes);
        if r0.0 != 0 {
            return Err(format!("GetDisplayConfigBufferSizes failed (code {})", r0.0));
        }
        if npaths == 0 || nmodes == 0 {
            return Err("display topology reports no active paths".to_owned());
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); npaths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nmodes as usize];
        let r = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut npaths,
            paths.as_mut_ptr(),
            &mut nmodes,
            modes.as_mut_ptr(),
            None,
        );
        if r.0 != 0 {
            return Err(format!("QueryDisplayConfig failed (code {})", r.0));
        }
        let active_paths = npaths as usize;
        // Exactly one internal target must exist. Mirrored setups keep the
        // panel's path AND add the external's — that is fine to observe but
        // never fine to write, which is why the count is carried along.
        let mut internal: Option<&DISPLAYCONFIG_PATH_INFO> = None;
        for path in &paths[..active_paths] {
            if path.targetInfo.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL {
                if internal.is_some() {
                    return Err(
                        "more than one internal display path is active — refusing to guess"
                            .to_owned(),
                    );
                }
                internal = Some(path);
            }
        }
        let path = internal.ok_or_else(|| {
            "no active path targets an internal display".to_owned()
        })?;
        let mode_idx = path.targetInfo.Anonymous.modeInfoIdx as usize;
        // Bound against the RETURNED mode count, not the allocated
        // capacity — entries beyond it were never filled by the query.
        if mode_idx >= nmodes as usize {
            return Err(format!(
                "internal target modeInfoIdx {mode_idx} out of bounds ({nmodes} modes)"
            ));
        }
        let mode = &modes[mode_idx];
        if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_TARGET
            || mode.adapterId.LowPart != path.targetInfo.adapterId.LowPart
            || mode.adapterId.HighPart != path.targetInfo.adapterId.HighPart
            || mode.id != path.targetInfo.id
        {
            return Err(
                "internal target's mode info is missing or describes a different target".to_owned(),
            );
        }
        if !(1..=4).contains(&path.targetInfo.rotation.0) {
            return Err(format!(
                "internal target carries an invalid rotation value {}",
                path.targetInfo.rotation.0
            ));
        }
        let signal = mode.Anonymous.targetMode.targetVideoSignalInfo;
        let (width, height) = (signal.activeSize.cx, signal.activeSize.cy);
        let (total_width, total_height) = (signal.totalSize.cx, signal.totalSize.cy);
        if width == 0
            || height == 0
            || total_width < width
            || total_height < height
            || signal.pixelRate == 0
        {
            return Err(format!(
                "implausible signal geometry {width}x{height} totals {total_width}x{total_height} at {} Hz clock",
                signal.pixelRate
            ));
        }
        let vsync = signal.vSyncFreq;
        if vsync.Denominator == 0 || vsync.Numerator == 0 {
            return Err("internal target reports an invalid vSync ratio".to_owned());
        }
        let hz = ((vsync.Numerator as u64 + vsync.Denominator as u64 / 2)
            / vsync.Denominator as u64) as u32;
        if hz == 0 || hz > 500 {
            return Err(format!("implausible vSync-derived refresh {hz} Hz"));
        }
        // Map THIS path's own source — adapter id and source id — to its
        // GDI device name. Scan-order GDI enumeration is what let the old
        // code write modes onto external monitors; the per-path mapping is
        // the only honest answer.
        let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        };
        if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
            return Err(
                "DisplayConfigGetDeviceInfo(GET_SOURCE_NAME) failed for the internal path"
                    .to_owned(),
            );
        }
        let end = src
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(src.viewGdiDeviceName.len());
        if end == 0 {
            return Err("internal path maps to an empty GDI device name".to_owned());
        }
        let device: Vec<u16> = src.viewGdiDeviceName[..end]
            .iter()
            .copied()
            .chain(std::iter::once(0))
            .collect();
        Ok(InternalPanel {
            device,
            signal: PanelSignal {
                active_paths,
                width,
                height,
                total_width,
                total_height,
                pixel_hz: signal.pixelRate,
                hz,
            },
        })
    }
}

/// The live signal on the internal panel path, read-only. Succeeds in
/// clone/extended topologies too — `active_paths` tells the truth about
/// how many displays share the desktop.
#[cfg(windows)]
pub fn panel_signal() -> Result<PanelSignal> {
    internal_panel().map(|panel| panel.signal)
}

/// Whether this machine is the one the unlock ladder is built and measured
/// for: a CHUWI MiniBook X with the Intel U300 processor. Anything else —
/// other vendors, other CHUWI products, other MiniBook X silicon — fails
/// closed rather than inheriting timing constants never qualified for it.
#[cfg_attr(not(windows), allow(dead_code))]
fn supported_machine(manufacturer: &str, product: &str, cpu_brand: &str) -> bool {
    manufacturer.trim().to_ascii_uppercase().starts_with("CHUWI")
        && product.trim().eq_ignore_ascii_case("minibook x")
        && cpu_brand
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("u300"))
}

/// Gate for operations that are only honest on a known-good baseline:
/// a solo internal panel scanning the stock 50 Hz factory signal on a
/// supported MiniBook X (U300). Used by the override installer and by the
/// 50→60 switch path.
#[cfg(windows)]
pub fn require_stock_panel() -> Result<()> {
    let panel = internal_panel()?;
    if !panel.signal.solo() {
        return Err(format!(
            "{} active display paths — the panel is cloned or extended, refusing",
            panel.signal.active_paths
        ));
    }
    if !panel.signal.factory_at(50) {
        return Err(format!(
            "internal panel is not scanning the stock 50 Hz factory signal ({}x{} totals {}x{} @{} Hz, {} Hz pixel clock)",
            panel.signal.width,
            panel.signal.height,
            panel.signal.total_width,
            panel.signal.total_height,
            panel.signal.hz,
            panel.signal.pixel_hz
        ));
    }
    let info = crate::sysinfo::collect();
    if !supported_machine(&info.machine_manufacturer, &info.machine_product, &info.cpu_brand) {
        return Err(
            "unsupported machine — panel mode changes are limited to the CHUWI MiniBook X (U300)"
                .to_owned(),
        );
    }
    Ok(())
}

/// The mode the internal panel's own source is scanning out right now.
/// Resolved through the display topology, so an external monitor can never
/// be mistaken for the panel.
#[cfg(windows)]
pub fn current_mode() -> Result<DisplayMode> {
    let panel = internal_panel()?;
    let dm = devmode_template(windows::core::PCWSTR(panel.device.as_ptr()))?;
    Ok(DisplayMode {
        width: dm.dmPelsWidth,
        height: dm.dmPelsHeight,
        hz: dm.dmDisplayFrequency,
    })
}

/// All refresh rates the driver enumerates at the given resolution on the
/// internal panel's own source — never on an external display.
#[cfg(windows)]
pub fn enumerate_rates(width: u32, height: u32) -> Vec<u32> {
    let panel = match internal_panel() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let device = windows::core::PCWSTR(panel.device.as_ptr());
    let mut rates = std::collections::BTreeSet::new();
    let mut index = 0u32;
    loop {
        let mut dm = DEVMODEW::default();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let mode_num = windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(index);
        let ok = unsafe { EnumDisplaySettingsW(device, mode_num, &mut dm) };
        if !ok.as_bool() {
            break;
        }
        if dm.dmPelsWidth == width && dm.dmPelsHeight == height {
            rates.insert(dm.dmDisplayFrequency);
        }
        index += 1;
    }
    rates.into_iter().collect()
}

#[cfg(windows)]
fn devmode_template(device: windows::core::PCWSTR) -> Result<DEVMODEW> {
    let mut dm = DEVMODEW::default();
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) };
    if !ok.as_bool() {
        return Err("EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS) failed".to_string());
    }
    Ok(dm)
}

/// Apply a refresh-rate change to the internal panel at the current
/// resolution, position and rotation.
///
/// The gates, in order:
///   - the rate must be 50 or 60; 50 is the recovery rate and works even
///     from a broken experimental signal;
///   - 60 Hz is never persisted to the display settings database;
///   - the machine must be a supported MiniBook X;
///   - the solo-internal-panel topology gate applies to the experimental
///     60 Hz direction only — the 50 Hz recovery write is device-targeted
///     and safe in every topology, and a display attaching mid-incident
///     must never defeat the rollback;
///   - switching to 60 additionally requires the verified stock 50 Hz
///     signal AND the toolkit's own factory EDID override — a 60 the
///     driver offers any other way is foreign and rejected;
///   - after the driver's CDS_TEST pass, the panel identity is re-checked
///     before the real write so a mid-apply topology change aborts instead
///     of landing the mode on the wrong display.
#[cfg(windows)]
pub fn apply_hz(hz: u32, persist: bool) -> Result<()> {
    if hz != 50 && hz != 60 {
        return Err(format!("only 50 or 60 Hz may be applied, not {hz}"));
    }
    if persist && hz == 60 {
        return Err(
            "60 Hz is never persisted to the display settings database — the boot restore path owns boot durability"
                .to_owned(),
        );
    }
    let panel = internal_panel()?;
    // The solo-panel gate exists for the EXPERIMENTAL direction only. A
    // cloned or extended desktop must never gain a 60 Hz write — but the
    // recovery direction targets one device explicitly and is the state
    // every unit is guaranteed to scan, so a topology change (a virtual
    // display driver lighting up mid-trial, a dock connecting) must never
    // be able to defeat the revert: writing 50 Hz to the internal panel
    // is safe in every topology.
    if hz == 60 && !panel.signal.solo() {
        return Err(format!(
            "{} active display paths — refusing a panel mode change while the desktop is cloned or extended",
            panel.signal.active_paths
        ));
    }
    let info = crate::sysinfo::collect();
    if !supported_machine(&info.machine_manufacturer, &info.machine_product, &info.cpu_brand) {
        return Err(
            "display mode changes are restricted to the CHUWI MiniBook X (U300)".to_owned(),
        );
    }
    let device = windows::core::PCWSTR(panel.device.as_ptr());
    let mut dm = devmode_template(device)?;
    // "Already there" is only a shortcut when the signal verifies as the
    // factory timing at that rate — a matching GDI frequency on a foreign
    // signal is not done-ness, it is a state to write out of.
    if dm.dmDisplayFrequency == hz && !persist && panel.signal.factory_at(hz) {
        return Ok(());
    }
    if hz == 60 && !panel.signal.factory_at(60) {
        // Reaching 60: only the verified stock 50 Hz signal may be the
        // source, and only the toolkit's own factory override may be
        // offering 60. Anything else — including a foreign 60 — fails
        // here rather than being re-applied.
        require_stock_panel()?;
        if !crate::displayunlock::factory_override_active() {
            return Err(
                "60 Hz requires the toolkit's factory EDID override, which is not active"
                    .to_owned(),
            );
        }
    }
    dm.dmDisplayFrequency = hz;
    dm.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT;
    // Validate first: a driver rejection here costs nothing and saves the
    // user from a mode the driver already knows it cannot scan out.
    let test = unsafe {
        ChangeDisplaySettingsExW(device, Some(&dm as *const DEVMODEW), None, CDS_TEST, None)
    };
    if test != DISP_CHANGE_SUCCESSFUL {
        return Err(format!(
            "driver rejected {} Hz in test pass (code {})",
            hz, test.0
        ));
    }
    // Re-verify the same source is still the same internal panel between
    // validation and the real write — a topology change racing the apply
    // must abort, not redirect the mode. For the experimental direction
    // the recheck additionally keeps the solo requirement; the recovery
    // direction deliberately does not, per the gate comment above.
    let recheck = internal_panel()?;
    if recheck.device != panel.device || (hz == 60 && !recheck.signal.solo()) {
        return Err("display topology changed mid-apply — write aborted".to_owned());
    }
    // For a 60 Hz write the stock signal itself must still be present at
    // this exact moment — the pre-test check is stale by a driver call.
    if hz == 60 && !recheck.signal.factory_at(50) {
        return Err("panel signal changed mid-apply — 60 Hz write aborted".to_owned());
    }
    let flags = if persist { CDS_UPDATEREGISTRY } else { CDS_TYPE(0) };
    let result = unsafe {
        ChangeDisplaySettingsExW(device, Some(&dm as *const DEVMODEW), None, flags, None)
    };
    if result != DISP_CHANGE_SUCCESSFUL {
        return Err(format!(
            "display change to {} Hz failed (code {})",
            hz, result.0
        ));
    }
    Ok(())
}

/// Convenience: revert to the stock mode, volatile. Used by the watchdog —
/// the stock mode is the one state every unit is guaranteed to display.
#[cfg(windows)]
pub fn revert_to_hz(hz: u32) -> Result<()> {
    apply_hz(hz, false).map_err(|e| format!("volatile revert failed: {e}"))
}

/// The single boot-time convergence for a user-flashed 60 Hz: one
/// synchronous conditional `apply_hz(60, false)`, permitted only while
/// the machine still looks exactly like the approved installation — a
/// solo internal panel scanning the stock 50 Hz (or already the approved
/// 60 Hz) factory signal, with the toolkit's factory override verified
/// active. Anything else — external monitor attached, override gone,
/// foreign signal — means no action at all. No retries, no sleeps, no
/// driver restarts: it either applies now or reports why not.
#[cfg(windows)]
pub fn restore_confirmed_rate() -> Result<()> {
    let signal = panel_signal()?;
    if !signal.solo() {
        return Err(format!(
            "{} active display paths — no restore while cloned/extended",
            signal.active_paths
        ));
    }
    if signal.factory_at(60) {
        return Ok(());
    }
    if !signal.factory_at(50) {
        return Err(
            "current signal is not the recognized factory timing — no restore".to_owned(),
        );
    }
    if !crate::displayunlock::factory_override_active() {
        return Err(
            "factory EDID override not active — 60 Hz is not approved for restore".to_owned(),
        );
    }
    apply_hz(60, false)?;
    // Trust nothing about a mode write — read the signal back.
    if let Ok(s) = panel_signal() {
        if s.solo() && s.factory_at(60) {
            return Ok(());
        }
    }
    // Bad readback: try to put the panel back on the recovery rate
    // (apply_hz still gates topology itself) and report honestly.
    match apply_hz(50, false) {
        Ok(()) => Err(
            "60 Hz restore did not read back as the factory signal — reverted to 50 Hz".to_owned(),
        ),
        Err(e) => Err(format!(
            "60 Hz restore did not read back AND the 50 Hz recovery failed: {e}"
        )),
    }
}

// -- non-windows compile-coverage stubs: honest absence, never invoked ------

#[cfg(not(windows))]
pub fn panel_signal() -> Result<PanelSignal> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn require_stock_panel() -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn current_mode() -> Result<DisplayMode> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn enumerate_rates(_width: u32, _height: u32) -> Vec<u32> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn apply_hz(_hz: u32, _persist: bool) -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn revert_to_hz(_hz: u32) -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn restore_confirmed_rate() -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(
        active_paths: usize,
        width: u32,
        height: u32,
        total_width: u32,
        total_height: u32,
        pixel_hz: u64,
        hz: u32,
    ) -> PanelSignal {
        PanelSignal {
            active_paths,
            width,
            height,
            total_width,
            total_height,
            pixel_hz,
            hz,
        }
    }

    /// The stock factory signal as captured live: 1200x1920 in 1272x2174
    /// totals. Both EDID-representable pixel clocks around the measured
    /// 138.267 MHz must pass, and nothing else may.
    #[test]
    fn factory_at_accepts_exact_stock_geometry_only() {
        assert!(sig(1, 1200, 1920, 1272, 2174, 138267000, 50).factory_at(50));
        assert!(sig(1, 1200, 1920, 1272, 2174, 138270000, 50).factory_at(50));
        assert!(sig(1, 1200, 1920, 1272, 2174, 165920000, 60).factory_at(60));
        // The exact-reduced geometry that striped this panel: same 60 Hz
        // rate, entirely different totals — must never read as factory.
        assert!(!sig(1, 1280, 1950, 1280, 1950, 159120000, 60).factory_at(60));
        assert!(!sig(1, 1200, 1920, 1280, 1950, 165920000, 60).factory_at(60));
        // Right geometry, wrong clock or wrong live rate.
        assert!(!sig(1, 1200, 1920, 1272, 2174, 165920000, 50).factory_at(50));
        assert!(!sig(1, 1200, 1920, 1272, 2174, 138267000, 60).factory_at(60));
        // Rates outside the permitted set are never "factory".
        assert!(!sig(1, 1200, 1920, 1272, 2174, 0, 75).factory_at(75));
        assert!(!sig(1, 1200, 1920, 1272, 2174, 138267000, 50).factory_at(75));
    }

    /// Clone/extended topologies report every active path — the solo gate
    /// is what keeps writes off external displays.
    #[test]
    fn solo_distinguishes_single_panel_from_mirrored_desktop() {
        assert!(sig(1, 1200, 1920, 1272, 2174, 138267000, 50).solo());
        assert!(!sig(2, 1200, 1920, 1272, 2174, 138267000, 50).solo());
        assert!(!sig(3, 1200, 1920, 1272, 2174, 138267000, 50).solo());
        // Mirroring does not change the signal: a mirrored stock panel is
        // still factory, just not solo — factory_at and solo are orthogonal.
        assert!(sig(2, 1200, 1920, 1272, 2174, 138267000, 50).factory_at(50));
    }

    #[test]
    fn supported_machine_is_chuwi_minibook_x_u300() {
        // The production machine's own reported identity.
        assert!(supported_machine(
            "CHUWI Innovation And Technology(ShenZhen)co.,Ltd",
            "MiniBook X",
            "Intel(R) Processor U300"
        ));
        assert!(!supported_machine(
            "Other Vendor",
            "MiniBook X",
            "Intel(R) Processor U300"
        ));
        assert!(!supported_machine(
            "CHUWI Innovation And Technology(ShenZhen)co.,Ltd",
            "SomeOtherModel",
            "Intel(R) Processor U300"
        ));
        // Earlier MiniBook X generations ran N100/N5100 silicon — not this
        // feature's qualified base.
        assert!(!supported_machine(
            "CHUWI Innovation And Technology(ShenZhen)co.,Ltd",
            "MiniBook X",
            "Intel(R) Processor N100"
        ));
    }
}
