//! Flyout panel — the primary round-6 UX surface (EarTrumpet pattern).
//!
//! A borderless, translucent, always-on-top child viewport anchored to the
//! tray icon. Right-click toggles it; left-click opens the main control
//! center directly. Shift+right-click keeps the classic menu as the explicit
//! power-user/rendering fallback. The panel closes on focus loss (after a grace
//! period covering the focus transition), on Escape, on a second tray click,
//! and never blocks the zero-idle invariant: live data is sampled at 1 Hz
//! strictly while the panel is visible, and a destroyed panel costs nothing.
//!
//! Rendering happens through `show_viewport_immediate` on the UI thread, so
//! the panel reads application state directly — no cross-thread snapshots.
//! The measured cost of the parent/child repaint coupling is bounded by the
//! panel's own 1 Hz refresh and only exists while the panel is open.

use crate::app::ToolkitApp;
use crate::mode::Mode;
use crate::sysmon::{
    BatteryStatus, BatteryWmiDetails, CpuSampler, GpuSampler, GpuStatus, MemoryStatus,
};
use crate::theme;
use crate::viz;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Vec2};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Logical panel width at 100% zoom. Fits three description lines of both
/// languages. The height is dynamic since round 7: the live-data card
/// collapses line by line when the user disables display items in settings
/// (feature: customizable panel/widget info), so the window never shows a
/// dead empty card. `PANEL_MAX_HEIGHT` is the full-content height.
// Height is exact arithmetic from the fixed chrome plus the optional cards;
// round 9 adds GPU/memory/battery-health rows to the telemetry card, so the
// full-content maximum is intentionally taller than the round-8 surface.
pub const PANEL_WIDTH: f32 = 348.0;
pub const PANEL_MAX_HEIGHT: f32 = 812.0;
/// Telemetry rows use a real two-column grid: short capability labels in the
/// first column and width-padded values starting at one invariant x position.
/// Height of the fixed panel content with both optional cards completely
/// removed. The round-8 sleep card is always present in practice (even its
/// empty state is useful), but the arithmetic keeps absence representable.
pub const PANEL_MIN_HEIGHT: f32 = 314.0;

/// Backwards-compatible constant for anchoring fallback math; the live
/// geometry comes from `panel_layout`.
pub const PANEL_SIZE: [f32; 2] = [PANEL_WIDTH, PANEL_MAX_HEIGHT];

/// Two-column flyout width: two shared 308 pt content columns separated by
/// a 12 pt gutter inside the usual 40 pt of plate chrome. Engaged only when
/// the single-column layout cannot fit the work area's height — text never
/// shrinks, columns reflow instead.
pub const PANEL_WIDE_WIDTH: f32 = 668.0;
/// Content-column width inside the wide flyout.
pub const PANEL_COLUMN_WIDTH: f32 = 308.0;

/// Which independent telemetry lines are visible. The battery detail line is
/// separate from the summary because firmware may expose only a subset of
/// capacity/wear/cycle facts; hiding partial data would make degradation
/// invisible and therefore dishonest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusLineVisibility {
    pub battery: bool,
    pub battery_details: bool,
    pub cpu: bool,
    pub gpu: bool,
    pub memory: bool,
    pub hardware: bool,
}

impl StatusLineVisibility {
    pub fn rows(self) -> u32 {
        self.battery as u32
            + self.battery_details as u32
            + self.cpu as u32
            + self.gpu as u32
            + self.memory as u32
            + self.hardware as u32
    }
}

/// Round-12 thermal visual block height: three hero readouts (temperature,
/// package watts, fan rpm), the temperature sparkline and the fan-duty bar.
/// Replaces what used to be a single cramped 20 px text line — the most
/// valuable hardware data the product owns was invisible at that size.
pub const THERMAL_BLOCK_HEIGHT: f32 = 108.0;

/// System mini-grid height: one row of up to three mini-readouts (CPU, GPU,
/// memory) — caps label, medium value, micro proportion bar. Replaces three
/// separate 20 px text rows with one visual surface.
pub const SYSTEM_GRID_HEIGHT: f32 = 46.0;

/// Thermal history ring capacity: ninety 1 Hz samples ≈ a minute and a half
/// of visible trend — long enough for fan-control feedback loops and short
/// bursts under load to be readable, short enough to stay a sparkline.
pub const HW_HISTORY_CAP: usize = 90;

/// Round-12 height arithmetic, second iteration: the status card is fully
/// block-based now — battery hero block, system mini-grid, thermal visual
/// block — no 20 px text rows survive except the orphaned battery-details
/// fallback (details enabled while the battery row itself is hidden).
/// Pure layout arithmetic, unit-tested.
pub fn status_card_height_r12(lines: StatusLineVisibility) -> f32 {
    let mut content = 0.0;
    if lines.battery {
        content += if lines.battery_details { 46.0 } else { 34.0 };
    } else if lines.battery_details {
        content += 20.0;
    }
    if lines.cpu || lines.gpu || lines.memory {
        content += SYSTEM_GRID_HEIGHT;
    }
    if lines.hardware {
        content += THERMAL_BLOCK_HEIGHT;
    }
    if content == 0.0 {
        0.0
    } else {
        content + 10.0 + 12.0
    }
}

/// Sleep-card height including its trailing 12 px gap. `session_rows` is the
/// number of rendered session rows; zero means the compact empty state —
/// title row with the guardian status plus one no-measurement line.
/// Pure layout arithmetic, separated for unit testing.
pub fn sleep_card_height(session_rows: u32) -> f32 {
    if session_rows == 0 {
        64.0
    } else {
        72.0 + session_rows as f32 * 17.0 + 12.0
    }
}

/// One layout pass of the flyout: which presentation the work area gets,
/// the natural (unclipped) content size, and the window size after capping
/// to the available room.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PanelLayout {
    pub wide: bool,
    pub natural: Vec2,
    pub size: Vec2,
}

/// Pure layout planner. `work` is the usable work-area size in logical
/// points. A short, wide work area reflows to two columns rather than
/// shrinking text; a `wide_hint` forces the column decision when the caller
/// already committed to it (the decided layout stays stable for the same
/// work area, so late-arriving telemetry never reshapes an open window).
/// When even the wide plan exceeds the room the window caps and the caller
/// scrolls — nothing is clipped away.
pub(crate) fn panel_layout(
    quick: f32,
    status: f32,
    sleep: f32,
    work: Vec2,
    wide_hint: Option<bool>,
) -> PanelLayout {
    let single = panel_height_for(quick, status, sleep);
    let available = (work - Vec2::splat(16.0)).floor().max(Vec2::splat(1.0));
    let wide =
        wide_hint.unwrap_or_else(|| single > available.y && available.x >= PANEL_WIDE_WIDTH);
    let natural = if wide {
        egui::vec2(
            PANEL_WIDE_WIDTH,
            64.0 + (162.0 + quick + 64.0).max(status + sleep + 32.0),
        )
    } else {
        egui::vec2(PANEL_WIDTH, single)
    };
    PanelLayout {
        wide,
        natural,
        size: natural.min(available),
    }
}

/// Clamp a window position so it stays inside the work area with an 8 pt
/// margin. Tolerates negative monitor origins and work areas smaller than
/// the window itself (the min corner wins — no inverted-range clamp panic).
pub(crate) fn clamp_to_work(pos: Pos2, size: Vec2, work: egui::Rect) -> Pos2 {
    let min = work.min + Vec2::splat(8.0);
    let max = (work.max - size - Vec2::splat(8.0)).max(min);
    egui::pos2(pos.x.clamp(min.x, max.x), pos.y.clamp(min.y, max.y))
}

/// Flyout anchor under/over the tray icon: centered on the icon, above the
/// taskbar edge when the icon sits low (the common bottom-tray case), below
/// it otherwise; bottom-right of the work area when no icon is known.
/// Always clamped back inside the work area.
fn anchor_pos(size: Vec2, work: egui::Rect, icon: Option<egui::Rect>) -> Pos2 {
    let pos = if let Some(icon) = icon {
        let x = icon.center().x - size.x / 2.0;
        let y = if icon.center().y > work.min.y + work.height() * 0.6 {
            icon.min.y - size.y - 8.0
        } else {
            icon.max.y + 8.0
        };
        egui::pos2(x, y)
    } else {
        egui::pos2(work.max.x - size.x - 12.0, work.max.y - size.y - 12.0)
    };
    clamp_to_work(pos, size, work)
}

/// Shared decorated-window placement (settings, onboarding): center the
/// wanted size inside the work area, capped to the usable room — 32 pt
/// horizontal and 62 pt vertical kept back for window borders and the
/// title bar. Returns outer position, inner size and effective min size.
pub(crate) fn document_layout(
    work: egui::Rect,
    wanted: [f32; 2],
    min: [f32; 2],
) -> (Pos2, Vec2, Vec2) {
    let room = (work.size() - egui::vec2(32.0, 62.0))
        .floor()
        .max(Vec2::splat(1.0));
    let size = Vec2::from(wanted).min(room);
    let min = Vec2::from(min).min(size);
    let outer = size + egui::vec2(16.0, 46.0);
    let pos = work.min + ((work.size() - outer) * 0.5).max(Vec2::ZERO);
    (pos, size, min)
}

/// Quick-control row pitch: icon + two text lines + control need more
/// vertical room than a telemetry line. 34 px matches the round-10 spec
/// row style (icon+title+subtitle+control) without wasting flyout space.
pub const QUICK_ROW_HEIGHT: f32 = 34.0;

/// Height of the quick-controls card including its 12 px trailing gap.
/// Zero rows (a machine with neither radios nor brightness nor volume
/// control — the honest degenerate case) remove the card entirely.
pub fn quick_card_height(rows: u32) -> f32 {
    if rows == 0 {
        0.0
    } else {
        rows as f32 * QUICK_ROW_HEIGHT + 10.0 + 12.0
    }
}

/// Total panel window height for given optional-card heights. The fixed
/// content (header, mode cards, toggles, action row, plate margins) is
/// exactly `PANEL_MIN_HEIGHT` tall; each card adds its own height on top.
pub fn panel_height_for(
    quick_height_with_gap: f32,
    status_height_with_gap: f32,
    sleep_height_with_gap: f32,
) -> f32 {
    PANEL_MIN_HEIGHT + quick_height_with_gap + status_height_with_gap + sleep_height_with_gap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_content_reproduces_round12_height() {
        assert_eq!(quick_card_height(4), 158.0);
        let full = StatusLineVisibility {
            battery: true,
            battery_details: true,
            cpu: true,
            gpu: true,
            memory: true,
            hardware: true,
        };
        // battery hero with details (46) + system grid (46) + thermal (108)
        // + card chrome (22) = 222.
        assert_eq!(status_card_height_r12(full), 222.0);
        assert_eq!(sleep_card_height(2), 118.0);
        assert_eq!(
            panel_height_for(
                quick_card_height(4),
                status_card_height_r12(full),
                sleep_card_height(2)
            ),
            PANEL_MAX_HEIGHT
        );
    }

    #[test]
    fn sleep_card_compacts_when_no_sessions() {
        // The empty state is a title row plus one line — measured compact
        // height, no session-row pitch.
        assert_eq!(sleep_card_height(0), 64.0);
        assert!(sleep_card_height(0) < sleep_card_height(1));
    }

    #[test]
    fn wide_layout_on_short_wide_work_area() {
        // Measured defect case: a 2340x1080 display at 168 DPI (1.75x)
        // gives a 1337.14x569.14 pt work rect. The 812 pt single-column
        // panel cannot fit vertically, but two columns do — fully, with
        // nothing scrolling.
        let full = StatusLineVisibility {
            battery: true,
            battery_details: true,
            cpu: true,
            gpu: true,
            memory: true,
            hardware: true,
        };
        let plan = panel_layout(
            quick_card_height(4),
            status_card_height_r12(full),
            sleep_card_height(2),
            egui::vec2(1337.14, 569.14),
            None,
        );
        assert!(plan.wide);
        assert_eq!(plan.natural, egui::vec2(PANEL_WIDE_WIDTH, 448.0));
        // Fits the work area exactly: window = natural, no scroll needed.
        assert_eq!(plan.size, plan.natural);
    }

    #[test]
    fn single_column_when_work_area_is_tall_enough() {
        // 1920x1152 at 120 DPI (1.25x) → 1536x921.6 pt: the full 812 pt
        // panel fits uncut and stays single-column.
        let plan = panel_layout(158.0, 222.0, 118.0, egui::vec2(1536.0, 921.6), None);
        assert!(!plan.wide);
        assert_eq!(plan.natural, egui::vec2(PANEL_WIDTH, 812.0));
        assert_eq!(plan.size, plan.natural);
    }

    #[test]
    fn narrow_work_area_stays_single_and_caps() {
        // 600x400 pt: wide needs 668+16, which is not there — single column
        // capped to the room, vertical scroll covers the rest.
        let plan = panel_layout(158.0, 222.0, 118.0, egui::vec2(600.0, 400.0), None);
        assert!(!plan.wide);
        assert_eq!(plan.size, egui::vec2(PANEL_WIDTH, 384.0));
        assert!(plan.size.y < plan.natural.y);
    }

    #[test]
    fn tiny_work_area_clamps_below_column_width() {
        // 200x120 pt: even the single column exceeds the room — the window
        // shrinks below 348 and scrolls on both axes; a smaller minimum is
        // never forced onto it.
        let plan = panel_layout(158.0, 222.0, 118.0, egui::vec2(200.0, 120.0), None);
        assert!(!plan.wide);
        assert_eq!(plan.size, egui::vec2(184.0, 104.0));
        assert!(plan.natural.x > plan.size.x && plan.natural.y > plan.size.y);
    }

    #[test]
    fn wide_hint_stabilizes_the_decision() {
        // A decided layout is reused while rows are still loading — no
        // first-frame collapse or redecision when partial heights arrive.
        let plan = panel_layout(0.0, 0.0, 64.0, egui::vec2(1337.14, 569.14), Some(true));
        assert!(plan.wide);
    }

    #[test]
    fn anchor_clamps_negative_origin_and_off_edge_icon() {
        // Secondary monitor left of the primary (negative x), icon half off
        // the right edge of its work area: the panel anchors above it and
        // clamps back fully inside the work rect.
        let work = egui::Rect::from_min_max(
            egui::pos2(-1920.0, 0.0),
            egui::pos2(0.0, 1000.0),
        );
        let icon = egui::Rect::from_min_size(egui::pos2(-30.0, 990.0), egui::vec2(24.0, 24.0));
        let pos = anchor_pos(egui::vec2(PANEL_WIDE_WIDTH, 448.0), work, Some(icon));
        let placed = egui::Rect::from_min_size(pos, egui::vec2(PANEL_WIDE_WIDTH, 448.0));
        assert!(work.shrink(8.0).contains_rect(placed));

        // Tiny work area: the min-corner clamp wins instead of panicking
        // on an inverted range.
        let tiny = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 100.0));
        let pos = anchor_pos(egui::vec2(348.0, 812.0), tiny, None);
        assert_eq!(pos, egui::pos2(18.0, 18.0));
    }

    #[test]
    fn document_layout_centers_and_caps_to_room() {
        // The measured 175% work rect: the 800x620 settings window caps to
        // the usable room (62 pt vertical kept for the title bar and
        // borders) and stays centered.
        let work =
            egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1337.14, 569.14));
        let (pos, size, min) = document_layout(work, [800.0, 620.0], [520.0, 420.0]);
        assert_eq!(size, egui::vec2(800.0, 507.0));
        assert!((pos.x - 260.57).abs() < 0.01 && (pos.y - 8.07).abs() < 0.01);
        assert_eq!(min, egui::vec2(520.0, 420.0));

        // Decorated bounds on a tiny work area: the window caps to the
        // room and hugs the work-area corner; the effective minimum can
        // never exceed the actual size.
        let tiny = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(400.0, 300.0));
        let (pos, size, min) = document_layout(tiny, [800.0, 620.0], [520.0, 420.0]);
        assert_eq!(size, egui::vec2(368.0, 238.0));
        assert_eq!(min, size);
        assert_eq!(pos, egui::pos2(18.0, 18.0));
    }

    #[test]
    fn status_card_blocks_are_independently_collapsible() {
        let nothing = StatusLineVisibility {
            battery: false,
            battery_details: false,
            cpu: false,
            gpu: false,
            memory: false,
            hardware: false,
        };
        assert_eq!(status_card_height_r12(nothing), 0.0);

        let thermal_only = StatusLineVisibility {
            hardware: true,
            ..nothing
        };
        assert_eq!(status_card_height_r12(thermal_only), THERMAL_BLOCK_HEIGHT + 22.0);

        let battery_no_details = StatusLineVisibility {
            battery: true,
            ..nothing
        };
        // 34 hero + grid 46 (cpu/gpu/mem all on in this fixture? no — none) —
        // battery-only card is hero plus chrome.
        assert_eq!(status_card_height_r12(battery_no_details), 34.0 + 22.0);

        let orphaned_details = StatusLineVisibility {
            battery_details: true,
            ..nothing
        };
        assert_eq!(status_card_height_r12(orphaned_details), 20.0 + 22.0);

        let grid_only = StatusLineVisibility {
            cpu: true,
            ..nothing
        };
        assert_eq!(status_card_height_r12(grid_only), SYSTEM_GRID_HEIGHT + 22.0);
    }

    #[test]
    fn telemetry_texts_are_honest_when_sources_are_absent() {
        let strings = crate::i18n::strings(crate::i18n::Lang::En);
        assert!(gpu_text(GpuStatus::default(), strings).contains("unavailable"));
        assert!(memory_text(None, strings).contains("unavailable"));
        assert!(battery_details_text(None, strings).contains("unavailable"));
    }

    #[test]
    fn telemetry_texts_render_real_units_without_fake_gpu_frequency() {
        let strings = crate::i18n::strings(crate::i18n::Lang::En);
        let gpu = GpuStatus {
            utilization_percent: Some(42.0),
            shared_memory_bytes: Some(2_u64 << 30),
            frequency_mhz: None,
        };
        let gpu_line = gpu_text(gpu, strings);
        // Width padding is deliberate round-11 polish: 1 Hz telemetry must
        // not jump horizontally when a value gains or loses one digit.
        assert!(gpu_line.contains("GPU:  42%"), "{gpu_line}");
        assert!(gpu_line.contains("shared 2.0 GiB"), "{gpu_line}");
        assert!(!gpu_line.contains("GHz"), "{gpu_line}");

        let memory = MemoryStatus {
            total_bytes: 16_u64 << 30,
            available_bytes: 8_u64 << 30,
        };
        let memory_line = memory_text(Some(memory), strings);
        assert!(memory_line.contains("8.0/16.0 GiB"), "{memory_line}");
        assert!(memory_line.contains("50%"), "{memory_line}");

        let details = BatteryWmiDetails {
            full_charge_capacity_mwh: Some(27_500),
            design_capacity_mwh: Some(28_880),
            cycle_count: Some(87),
            ..BatteryWmiDetails::default()
        };
        let battery_line = battery_details_text(Some(details), strings);
        assert!(battery_line.contains("27.5 Wh"), "{battery_line}");
        assert!(battery_line.contains("wear"), "{battery_line}");
        assert!(battery_line.contains("cycles: 87"), "{battery_line}");
    }

    fn measured_session(entry_mwh: u32, exit_mwh: u32) -> crate::sleepjournal::SleepSession {
        fn endpoint(remaining_mwh: u32) -> crate::sleepjournal::BatteryEndpoint {
            crate::sleepjournal::BatteryEndpoint {
                remaining_mwh,
                max_mwh: 28_880,
                on_ac: false,
                charging: false,
            }
        }
        crate::sleepjournal::SleepSession {
            sleep_unix_ms: 0,
            wake_unix_ms: 3_600_000,
            entry_battery: Some(endpoint(entry_mwh)),
            exit_battery: Some(endpoint(exit_mwh)),
            provenance: crate::sleepjournal::SessionProvenance::Live,
            live_session_id: None,
            automatic_wake: None,
            event_record_id: None,
            target_state: Some(4),
            effective_state: Some(4),
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        }
    }

    #[test]
    fn unchanged_capacity_is_not_rendered_as_zero_loss() {
        let strings = crate::i18n::strings(crate::i18n::Lang::En);
        let line = sleep_session_line(&measured_session(20_000, 20_000), strings);
        assert!(line.contains("no measured drop"), "{line}");
        assert!(!line.contains("+0.0%"), "{line}");
    }

    #[test]
    fn measured_charge_keeps_its_negative_sign() {
        let strings = crate::i18n::strings(crate::i18n::Lang::En);
        let line = sleep_session_line(&measured_session(20_000, 20_289), strings);
        assert!(line.contains("lost -1.0%"), "{line}");
    }

    #[test]
    fn slider_display_priority_is_drag_then_optimistic_then_telemetry() {
        let now = Instant::now();
        let mut channel = SliderChannel::default();
        // Bare telemetry passthrough when nothing is in flight.
        assert_eq!(slider_display_value(&channel, Some(60), now), Some(60));
        // Fresh optimistic write wins over stale measurement.
        channel.optimistic = Some((70, now));
        assert_eq!(slider_display_value(&channel, Some(60), now), Some(70));
        // Drag wins over everything.
        channel.drag = Some(30);
        assert_eq!(slider_display_value(&channel, Some(60), now), Some(30));
        // Expired optimistic falls back to measured truth — the snap-back
        // is the honest signal of a dropped write.
        channel.drag = None;
        channel.optimistic = Some((70, now - Duration::from_secs(5)));
        assert_eq!(slider_display_value(&channel, Some(60), now), Some(60));
    }

    #[test]
    fn optimistic_converges_within_driver_quantization() {
        let now = Instant::now();
        let mut channel = SliderChannel::default();
        assert!(!optimistic_converged(&channel, Some(70)));
        channel.optimistic = Some((70, now));
        assert!(optimistic_converged(&channel, Some(70)));
        // ±1 covers percent-rounding noise in the brightness driver.
        assert!(optimistic_converged(&channel, Some(71)));
        assert!(!optimistic_converged(&channel, Some(60)));
        assert!(!optimistic_converged(&channel, None));
    }
}

pub const PANEL_VIEWPORT_ID: &str = "panel";

/// One complete local telemetry sample produced by the panel-visible worker.
/// Everything in it is read-only operating-system telemetry; no hardware
/// driver, EC, MSR, SMBus or power-transition operation is involved.
/// Hardware-service telemetry subset rendered in the panel. Everything in
/// it arrives over the unprivileged ACL'd IPC client; the row is absent
/// (not errored) when the service is unreachable, because permanent
/// "unavailable" clutter would be noise rather than honesty.
#[derive(Debug, Clone, Copy)]
pub struct HwPanelSample {
    pub cpu_package_centic: Option<i32>,
    pub package_power_mw: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub fan_duty_raw: Option<u8>,
}

impl HwPanelSample {
    pub fn any_data(self) -> bool {
        self.cpu_package_centic.is_some()
            || self.package_power_mw.is_some()
            || self.fan_rpm.is_some()
            || self.fan_duty_raw.is_some()
    }
}

/// One slider control's interaction channel. The display value pipeline is
/// drag → optimistic-write → telemetry, in that priority order; writes are
/// debounced through `pending` and paced by `last_write` because the
/// brightness driver measurably drops writes that arrive too close
/// together (round-10 live probe).
#[derive(Debug, Clone, Copy, Default)]
pub struct SliderChannel {
    /// Value the user's pointer currently holds. Set on drag change,
    /// cleared when the write worker is spawned (optimistic takes over).
    pub drag: Option<u32>,
    /// Debounced write target awaiting the pacing window.
    pub pending: Option<u32>,
    /// When the last write worker was spawned — the pacing clock.
    pub last_write: Option<Instant>,
    /// Last spawned write value, displayed until telemetry converges to it
    /// or the honesty timeout snaps the slider back to the measured truth.
    pub optimistic: Option<(u32, Instant)>,
}

/// Display-value resolution for one slider channel: drag wins, then a fresh
/// optimistic write, then measured telemetry. Pure decision, unit-tested.
pub fn slider_display_value(
    channel: &SliderChannel,
    telemetry: Option<u32>,
    now: Instant,
) -> Option<u32> {
    if let Some(value) = channel.drag {
        return Some(value);
    }
    if let Some((value, written_at)) = channel.optimistic {
        // Four seconds cover the write + the next 1 Hz telemetry readback
        // with margin. After that the measured value is the truth even if
        // the write silently dropped — snapping back IS the honest signal.
        if now.duration_since(written_at) < Duration::from_secs(4) {
            return Some(value);
        }
    }
    telemetry
}

/// Whether an optimistic write has converged: telemetry now shows the
/// written value (within one percent of driver quantization), so the
/// optimistic override can retire before its timeout.
pub fn optimistic_converged(channel: &SliderChannel, telemetry: Option<u32>) -> bool {
    match (channel.optimistic, telemetry) {
        (Some((written, _)), Some(measured)) => written.abs_diff(measured) <= 1,
        _ => false,
    }
}

#[derive(Debug, Clone)]
pub struct PanelTelemetry {
    pub cpu_percent: Option<f32>,
    pub cpu_mhz: Option<u32>,
    pub battery: Option<BatteryStatus>,
    pub battery_wmi: Option<BatteryWmiDetails>,
    pub memory: Option<MemoryStatus>,
    pub gpu: GpuStatus,
    pub hw: Option<HwPanelSample>,
    /// Quick-control states sampled in the same pass. Clone-not-Copy
    /// because the snapshot's radio details are owned data.
    pub quick: crate::syscontrol::QuickControlSnapshot,
}

fn sleep_interruptible(stop: &AtomicBool, duration: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < duration {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    stop.load(Ordering::Relaxed)
}

/// Start the per-open telemetry worker. The zero-idle invariant is preserved
/// by ownership rather than by a merely documented policy: the worker exists
/// only inside `PanelState`, receives a stop flag when that state drops, and
/// no global background sampler exists. WMI details are refreshed at a lower
/// cadence because wear/cycle data is quasi-static and COM queries are not
/// microsecond-cost like the kernel power/memory reads.
fn spawn_panel_telemetry() -> (mpsc::Receiver<PanelTelemetry>, Arc<AtomicBool>) {
    // Four slots are enough for a one-Hz producer and a normally 60+ fps UI
    // drain. A stalled UI drops intermediate telemetry instead of growing an
    // unbounded queue behind the user's back.
    let (tx, rx) = mpsc::sync_channel(4);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let _ = std::thread::Builder::new()
        .name("minibook-toolkit-panel-telemetry".to_owned())
        .spawn(move || {
            let mut cpu = CpuSampler::default();
            let mut gpu = GpuSampler::default();
            // Prime delta-based counters, then give them a short first interval
            // so the opening frame gets a meaningful CPU/GPU value quickly.
            let _ = cpu.sample();
            let _ = gpu.sample();
            if sleep_interruptible(&worker_stop, Duration::from_millis(250)) {
                return;
            }
            let mut last_battery_wmi = None;
            let mut iteration = 0_u32;
            loop {
                if worker_stop.load(Ordering::Relaxed) {
                    return;
                }
                let battery_wmi = if iteration % 10 == 0 {
                    let fresh = crate::sysmon::read_battery_wmi_details();
                    if fresh.is_some() {
                        last_battery_wmi = fresh;
                    }
                    fresh.or(last_battery_wmi)
                } else {
                    last_battery_wmi
                };
                // Hardware-service telemetry: one strict versioned IPC
                // roundtrip per second while the panel is open. Connection
                // failure when the service is absent is fast (the pipe does
                // not exist) and simply yields no row — never a stall, never
                // an error surface in a HUD.
                let hw = crate::hwclient::telemetry()
                    .ok()
                    .map(|telemetry| HwPanelSample {
                        cpu_package_centic: telemetry.cpu_package_centic,
                        package_power_mw: telemetry.package_power_mw,
                        fan_rpm: telemetry.fan_rpm,
                        fan_duty_raw: telemetry.fan_duty_raw,
                    })
                    .filter(|sample| sample.any_data());
                // Quick-control states ride the same 1 Hz pass. Measured
                // warm cost on the MiniBook: radio enumeration ~30 ms,
                // brightness ~9 ms, volume ~2 ms — worker-thread cost only,
                // never UI, and strictly while the panel is open.
                let quick = crate::syscontrol::read_snapshot();
                let sample = PanelTelemetry {
                    cpu_percent: cpu.sample(),
                    cpu_mhz: crate::sysmon::read_cpu_mhz(),
                    battery: crate::sysmon::read_battery(),
                    battery_wmi,
                    memory: crate::sysmon::read_memory_status(),
                    gpu: gpu.sample(),
                    hw,
                    quick,
                };
                match tx.try_send(sample) {
                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                    Err(mpsc::TrySendError::Disconnected(_)) => return,
                }
                iteration = iteration.wrapping_add(1);
                if sleep_interruptible(&worker_stop, Duration::from_millis(1000)) {
                    return;
                }
            }
        });
    (rx, stop)
}

/// Per-open panel transient state, owned by the app. Re-created on every
/// open so animation always restarts and telemetry re-baselines.
pub struct PanelState {
    pub visible: bool,
    pub opened_at: Instant,
    /// Number of times the immediate-viewport closure actually reached the
    /// panel renderer. This is best-effort liveness evidence, not proof that
    /// the compositor presented pixels; it exists so a viewport-creation
    /// failure can fall back to the native menu instead of failing silently.
    pub rendered_frames: u64,
    /// Focus-transition grace: the window needs a few frames to actually
    /// receive focus after being shown. Before this deadline a `focused =
    /// false` reading means "not yet", after it it means "user clicked away".
    pub focus_grace_until: Instant,
    /// Whether the window verifiably held focus at least once. The auto-hide
    /// contract is focus LOSS, not focus absence: if Windows foreground
    /// restrictions ever deny the initial focus grab, closing the panel
    /// instantly would make it unusable — the correct degradation is staying
    /// open until the user clicks the tray icon again or presses Escape.
    pub focus_once_gained: bool,
    /// Debounce anchor for the click-away auto-close: when the first
    /// unfocused pass was observed. Reset whenever focus returns. See the
    /// gesture-ordering note in `render_panel`.
    pub focus_lost_since: Option<Instant>,
    telemetry_rx: mpsc::Receiver<PanelTelemetry>,
    telemetry_stop: Arc<AtomicBool>,
    pub cpu_percent: Option<f32>,
    pub cpu_mhz: Option<u32>,
    pub battery: Option<BatteryStatus>,
    pub battery_wmi: Option<BatteryWmiDetails>,
    pub memory: Option<MemoryStatus>,
    pub gpu: GpuStatus,
    pub hw: Option<HwPanelSample>,
    /// Round-12 thermal history ring: newest-last hardware samples at the
    /// panel's own 1 Hz cadence, capped at roughly ninety seconds. Powers
    /// the sparkline — telemetry that visibly breathes instead of digits
    /// that look painted on. Only collected while the panel is open because
    /// the sampler itself only runs then; no hidden cost when closed.
    pub hw_history: VecDeque<HwPanelSample>,
    /// Freshest quick-control telemetry (radios/brightness/volume states).
    pub quick: crate::syscontrol::QuickControlSnapshot,
    /// Brightness/volume slider interaction channels — see `SliderChannel`.
    pub brightness_ctl: SliderChannel,
    pub volume_ctl: SliderChannel,
    /// Optimistic radio-toggle targets: (state, since). Displayed until
    /// telemetry converges or the honesty timeout reverts to measurement —
    /// radio flips take ~1 s to become visible in enumeration, so without
    /// this the switch would appear dead right after the click.
    pub wifi_optimistic: Option<(bool, Instant)>,
    pub bluetooth_optimistic: Option<(bool, Instant)>,
    /// Last window size the viewport was sized/positioned for. The panel is
    /// bottom-anchored above the tray, so a size change (telemetry rows
    /// appearing, display items toggled, a column reflow) must recompute
    /// the anchor — a fixed anchor plus a growing window overflows the
    /// screen bottom (round-10 validation defect, screenshot-verified).
    pub last_size: Vec2,
    /// The wide/single decision and the work-area size it was made for.
    /// Stable per work area: the first frame plans against expected
    /// full-data heights, and a later telemetry delivery never collapses
    /// or reshapes an open window.
    pub wide_decision: Option<(bool, Vec2)>,
}

impl PanelState {
    pub fn new_open() -> Self {
        let now = Instant::now();
        let (telemetry_rx, telemetry_stop) = spawn_panel_telemetry();
        Self {
            visible: true,
            opened_at: now,
            rendered_frames: 0,
            focus_grace_until: now + Duration::from_millis(600),
            focus_once_gained: false,
            focus_lost_since: None,
            telemetry_rx,
            telemetry_stop,
            hw: None,
            hw_history: VecDeque::with_capacity(HW_HISTORY_CAP),
            cpu_percent: None,
            cpu_mhz: None,
            battery: None,
            battery_wmi: None,
            memory: None,
            gpu: GpuStatus {
                utilization_percent: None,
                shared_memory_bytes: None,
                frequency_mhz: None,
            },
            quick: crate::syscontrol::QuickControlSnapshot::default(),
            brightness_ctl: SliderChannel::default(),
            volume_ctl: SliderChannel::default(),
            wifi_optimistic: None,
            bluetooth_optimistic: None,
            last_size: Vec2::ZERO,
            wide_decision: None,
        }
    }
}

impl Drop for PanelState {
    fn drop(&mut self) {
        self.telemetry_stop.store(true, Ordering::Relaxed);
    }
}

impl ToolkitApp {
    /// Open or toggle the flyout panel. Positioning: physical tray-icon rect
    /// converted into egui points with the monitor scale factor, clamped into
    /// the monitor bounds so the panel never leaves the screen (including
    /// overflow-flyout tray positions).
    pub fn toggle_panel(&mut self, ctx: &egui::Context) {
        if self.panel.as_ref().is_some_and(|panel| panel.visible) {
            self.close_panel(ctx);
        } else {
            self.open_panel(ctx);
        }
    }

    pub fn open_panel(&mut self, ctx: &egui::Context) {
        self.panel = Some(PanelState::new_open());
        // Sleep data is refreshed on opening and on durable sleep transitions,
        // never by a hidden periodic poller. The panel renders the immutable
        // snapshot as soon as the worker completes.
        self.refresh_sleep_snapshot();
        self.position_panel_viewport(ctx);
    }

    pub fn close_panel(&mut self, ctx: &egui::Context) {
        if let Some(panel) = &mut self.panel {
            panel.visible = false;
        }
        self.panel = None;
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of(PANEL_VIEWPORT_ID),
            egui::ViewportCommand::Visible(false),
        );
    }

    /// Live-data line visibility derived from the user's display-item
    /// config plus the actual battery presence. The battery line exists
    /// only when at least one battery data item is enabled AND the machine
    /// has a battery; the CPU line exists when at least one CPU item is
    /// enabled. Pure inputs, unit-testable through `status_card_layout`.
    fn status_line_visibility(&self) -> StatusLineVisibility {
        let items = self.store.config.display;
        let battery_present = self
            .panel
            .as_ref()
            .and_then(|panel| panel.battery)
            .is_some_and(|battery| battery.present);
        let hardware_present = self
            .panel
            .as_ref()
            .and_then(|panel| panel.hw)
            .is_some_and(|sample| sample.any_data());
        StatusLineVisibility {
            battery: battery_present && items.any_battery_item(),
            battery_details: battery_present && items.battery_details,
            cpu: items.any_cpu_item(),
            gpu: items.gpu,
            memory: items.memory,
            hardware: items.hardware_telemetry && hardware_present,
        }
    }

    /// Number of session rows the sleep card will render. Zero — loading,
    /// error and no-measured-sessions all render the compact empty state.
    fn sleep_panel_row_count(&self) -> u32 {
        match self.sleep_snapshot.as_ref() {
            Some(snapshot) if !snapshot.recent_sessions.is_empty() => {
                snapshot.recent_sessions.len().min(2) as u32
            }
            _ => 0,
        }
    }

    /// Number of quick-control rows the card will render: one per control
    /// whose hardware was verifiably seen this process lifetime. Presence
    /// accumulates in `quick_presence` from telemetry — a control that
    /// vanishes mid-session keeps its row and renders "unavailable",
    /// because silently vanishing rows look like data loss.
    fn quick_panel_row_count(&self) -> u32 {
        self.quick_presence.iter().filter(|present| **present).count() as u32
    }

    /// The status visibility the panel will most likely reach once
    /// telemetry lands: every enabled display item assumed present. Used
    /// ONLY for the wide/single decision — planning from partially-loaded
    /// first-frame state would open narrow and jump wide a second later
    /// (the 175%-scale reflow defect).
    fn expected_status_visibility(&self) -> StatusLineVisibility {
        let items = self.store.config.display;
        StatusLineVisibility {
            battery: items.any_battery_item(),
            battery_details: items.battery_details,
            cpu: items.any_cpu_item(),
            gpu: items.gpu,
            memory: items.memory,
            hardware: items.hardware_telemetry,
        }
    }

    /// Shared logical work-area resolution for the flyout, the settings
    /// window and onboarding: the real per-monitor work rect of the display
    /// under the tray icon, plus the icon rect in the same logical points.
    /// Windows uses `Shell_NotifyIconGetRect` (click-rect fallback);
    /// non-Windows and API failure keep the previous whole-monitor
    /// behavior. Only called while a flyout window exists — no persistent
    /// polling when hidden.
    pub(crate) fn tray_work_area(
        &self,
        ctx: &egui::Context,
    ) -> (egui::Rect, Option<egui::Rect>) {
        #[cfg(windows)]
        {
            let mut icon_px: Option<(f64, f64, f64, f64)> = None;
            let guid =
                crate::wintray::guid_from_u128(crate::tray::effective_tray_icon_guid());
            if let Ok(rect) = crate::wintray::tray_icon_rect(guid) {
                icon_px = Some((
                    rect.left as f64,
                    rect.top as f64,
                    rect.right as f64,
                    rect.bottom as f64,
                ));
            }
            if icon_px.is_none() {
                if let Some((x, y, w, h)) = self.last_tray_click_rect {
                    icon_px = Some((x, y, x + w, y + h));
                }
            }
            let anchor = icon_px.map(|(l, t, r, b)| ((l + r) / 2.0, (t + b) / 2.0));
            if let Some((work, ppp)) =
                crate::wintray::work_area(anchor, ctx.pixels_per_point(), ctx.zoom_factor())
            {
                let icon = icon_px.map(|(l, t, r, b)| {
                    egui::Rect::from_min_max(
                        egui::pos2((l / ppp as f64) as f32, (t / ppp as f64) as f32),
                        egui::pos2((r / ppp as f64) as f32, (b / ppp as f64) as f32),
                    )
                });
                return (work, icon);
            }
        }
        // Fallback: the whole monitor minus the previous taskbar guess —
        // the pre-work-area behavior, kept for non-Windows and API failure.
        let monitor = ctx
            .input(|input| input.viewport().monitor_size)
            .unwrap_or(egui::vec2(1536.0, 960.0));
        (
            egui::Rect::from_min_max(
                egui::pos2(0.0, 0.0),
                egui::pos2(monitor.x, (monitor.y - 48.0).max(240.0)),
            ),
            None,
        )
    }

    /// The one plan every surface shares: drains pending telemetry first,
    /// resolves the work area, makes (or reuses) the stable wide/single
    /// decision, and returns the layout, the logical work rect and the
    /// logical icon rect it was made from.
    fn panel_plan(
        &mut self,
        ctx: &egui::Context,
    ) -> (PanelLayout, egui::Rect, Option<egui::Rect>) {
        self.panel_live_sample();
        let (work, icon) = self.tray_work_area(ctx);
        // Decide once per work area against the heights ENABLED display
        // items will occupy when telemetry lands — see
        // `expected_status_visibility`. The decided layout is reused
        // verbatim for the same work area, so a work-area move re-decides
        // but a telemetry delivery never does.
        let expected = panel_height_for(
            quick_card_height(self.quick_panel_row_count().max(4)),
            status_card_height_r12(self.expected_status_visibility()),
            sleep_card_height(2),
        );
        let want_wide = expected > work.height() - 16.0
            && work.width() - 16.0 >= PANEL_WIDE_WIDTH;
        let wide = match self.panel.as_ref().and_then(|p| p.wide_decision) {
            Some((decided, for_work))
                if (for_work.x - work.width()).abs() < 2.0
                    && (for_work.y - work.height()).abs() < 2.0 =>
            {
                decided
            }
            _ => want_wide,
        };
        if let Some(panel) = self.panel.as_mut() {
            panel.wide_decision = Some((wide, work.size()));
        }
        let plan = panel_layout(
            quick_card_height(self.quick_panel_row_count()),
            status_card_height_r12(self.status_line_visibility()),
            sleep_card_height(self.sleep_panel_row_count()),
            work.size(),
            Some(wide),
        );
        (plan, work, icon)
    }

    /// Compute the anchored position and store it as the panel anchor.
    fn position_panel_viewport(&mut self, ctx: &egui::Context) {
        if let Some(pos) = self.compute_panel_position(ctx) {
            self.panel_anchor = Some(pos);
        }
    }

    /// Anchor computation: the shared plan (work area + layout + icon) fed
    /// through the pure `anchor_pos` placer.
    fn compute_panel_position(&mut self, ctx: &egui::Context) -> Option<Pos2> {
        let (plan, work, icon) = self.panel_plan(ctx);
        Some(anchor_pos(plan.size, work, icon))
    }

    /// Draw the panel into its own viewport. Called from the root pass each
    /// frame the panel exists; the closure borrows the app mutably, which is
    /// sound because the immediate-viewport renderer invokes it synchronously
    /// inside this call.
    pub fn show_panel_viewport(&mut self, ctx: &egui::Context) {
        if self.panel.is_none() {
            return;
        }
        // Plan once per pass: drains live telemetry before sizing, resolves
        // the work area, makes the stable wide/single decision.
        let (plan, work, icon) = self.panel_plan(ctx);
        let size = plan.size;
        let capped = plan.natural.x > size.x + 0.5 || plan.natural.y > size.y + 0.5;
        let wide = plan.wide;
        let mut builder = egui::ViewportBuilder::default()
            .with_title("MiniBook Toolkit panel")
            .with_inner_size(size)
            .with_min_inner_size(size)
            .with_max_inner_size(size)
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_always_on_top()
            .with_visible(true);
        if let Some(anchor) = self.panel_anchor {
            builder = builder.with_position(anchor);
        }
        let viewport_id = egui::ViewportId::from_hash_of(PANEL_VIEWPORT_ID);
        // First show: reassert geometry because the creation-time position is
        // unreliable on this Windows/winit combination (round-5 finding), and
        // explicitly grab keyboard focus — the auto-hide contract is "close
        // when focus LEAVES", so the window must actually have it first. Focus
        // is user-intended here: the panel opened in direct response to the
        // user's click on our own tray icon. Commands are re-sent across the
        // first frames because the window object materializes asynchronously.
        if self.panel.as_ref().is_some_and(|panel| {
            panel.opened_at.elapsed() < Duration::from_millis(400)
        }) {
            if let Some(anchor) = self.panel_anchor {
                ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::OuterPosition(anchor));
            }
            ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::Focus);
        }

        // Geometry-change re-anchor: the panel hangs bottom-up from the tray
        // icon, so any growth must move the window UP, not overflow the
        // screen bottom. Recomputes the anchor when the window size or the
        // planned position changed (monitor switch, DPI change, telemetry
        // rows landing) and pushes InnerSize alongside OuterPosition so the
        // viewport is never locked at a smaller initial size.
        let size_changed = self
            .panel
            .as_ref()
            .is_some_and(|panel| (panel.last_size - size).abs().max_elem() > 0.5);
        let wanted = anchor_pos(size, work, icon);
        let pos_changed = self
            .panel_anchor
            .is_none_or(|anchor| (anchor - wanted).abs().max_elem() > 0.5);
        if size_changed || pos_changed {
            if let Some(panel) = self.panel.as_mut() {
                panel.last_size = size;
            }
            self.panel_anchor = Some(wanted);
            ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::OuterPosition(wanted));
            if size_changed {
                ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::InnerSize(size));
            }
        }

        ctx.show_viewport_immediate(
            viewport_id,
            builder,
            |ui, _class| {
                if capped {
                    // Work-area-capped: the panel keeps its natural layout
                    // inside an explicitly allocated rect and scrolls — each
                    // axis scrolls only when the natural size exceeds the
                    // window on that axis, so a perfectly fitting column
                    // never gains a dead scrollbar.
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(plan.natural, egui::Sense::hover());
                            let mut child =
                                ui.new_child(egui::UiBuilder::new().max_rect(rect));
                            child.set_clip_rect(rect.intersect(ui.clip_rect()));
                            self.render_panel(&mut child, wide);
                        });
                } else {
                    self.render_panel(ui, wide);
                }
            },
        );

        // Best-effort renderer fallback. The counter proves that the
        // immediate-viewport closure reached our renderer; it cannot prove
        // that the window system composited pixels, so this is not a magic
        // guarantee. It does catch the practical silent failure mode where
        // the child viewport never materializes/renders at all: after a
        // bounded grace period the native menu is opened instead of leaving
        // the user with no control surface. Shift+right-click remains the
        // deliberate manual fallback even for failures this counter cannot
        // represent.
        let render_failed = self.panel.as_ref().is_some_and(|panel| {
            panel.opened_at.elapsed() >= Duration::from_millis(1500)
                && panel.rendered_frames == 0
        });
        if render_failed {
            crate::logging::log_line(
                "panel render fallback: immediate viewport produced no renderer pass within 1500 ms; opening native menu",
            );
            self.close_panel(ctx);
            self.open_native_menu(ctx);
        }
    }

    fn render_panel(&mut self, ui: &mut egui::Ui, wide: bool) {
        if let Some(panel) = self.panel.as_mut() {
            panel.rendered_frames = panel.rendered_frames.saturating_add(1);
        }
        let strings = crate::i18n::strings(self.lang);
        let opacity = self.store.config.widget_opacity;
        let outer = ui.max_rect();

        // Slide+fade open animation (~150 ms, cubic-out). The panel paints
        // every frame while the animation runs, then settles to the 1 Hz
        // live-data cadence.
        let since_open = self
            .panel
            .as_ref()
            .map(|panel| panel.opened_at.elapsed().as_secs_f32())
            .unwrap_or(1.0);
        let anim = (since_open / 0.15).min(1.0);
        let anim_eased = 1.0 - (1.0 - anim).powi(3);
        let animating = anim < 1.0;

        let slide = (1.0 - anim_eased) * 14.0;
        let rect = egui::Rect::from_min_max(
            Pos2::new(outer.min.x + 6.0, outer.min.y + 6.0 + slide),
            Pos2::new(outer.max.x - 6.0, outer.max.y - 6.0 + slide),
        );

        ui.painter().rect_filled(
            rect,
            12.0,
            theme::plate_color(opacity).gamma_multiply(anim_eased.max(0.05)),
        );
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            12.0,
            egui::Stroke::new(1.0, theme::plate_border()),
            egui::StrokeKind::Inside,
        );

        let inner = rect.shrink2(Vec2::new(14.0, 12.0));
        let mut cursor_y = inner.min.y;
        // Wide layout: two shared 308 pt content columns — modes, quick
        // controls and toggles on the left; telemetry, sleep and the action
        // row on the right. Single column keeps the full inner width.
        let full_w = if wide { PANEL_COLUMN_WIDTH } else { inner.width() };
        let right_x = if wide { inner.max.x - full_w } else { inner.min.x };

        // --- header ------------------------------------------------------
        ui.painter().text(
            Pos2::new(inner.min.x + 2.0, cursor_y + 9.0),
            Align2::LEFT_CENTER,
            strings.panel_title,
            FontId::proportional(13.0),
            theme::text_secondary(),
        );
        // Effective-state line: the honest summary of what the machine
        // actually runs (validation defect D9). Right-aligned small text.
        // User-toggleable since round 7 (display-item customization).
        if self.store.config.display.effective_state {
            let effective_text = self.effective_summary_line(strings);
            if !effective_text.is_empty() {
                ui.painter().text(
                    Pos2::new(inner.max.x - 2.0, cursor_y + 9.0),
                    Align2::RIGHT_CENTER,
                    effective_text,
                    FontId::proportional(10.0),
                    theme::text_faint(),
                );
            }
        }
        cursor_y += 24.0;
        // Right-column restart height in the wide layout — saved before the
        // left column starts descending.
        let top = cursor_y;

        // --- mode cards ----------------------------------------------------
        let card_h = 46.0;
        for mode in Mode::ALL {
            let card_rect = egui::Rect::from_min_size(
                Pos2::new(inner.min.x, cursor_y),
                Vec2::new(full_w, card_h),
            );
            let active = self.effective_mode == Some(mode);
            let switching = self.switching_to == Some(mode);
            let name = match mode {
                Mode::Eco => strings.mode_eco,
                Mode::Normal => strings.mode_normal,
                Mode::Max => strings.mode_max,
            };
            let desc = if switching {
                strings.panel_switching
            } else {
                match mode {
                    Mode::Eco => strings.mode_eco_desc,
                    Mode::Normal => strings.mode_normal_desc,
                    Mode::Max => strings.mode_max_desc,
                }
            };
            let response = theme::paint_mode_card(
                ui,
                card_rect,
                mode,
                active,
                switching,
                name,
                desc,
                FontId::proportional,
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    ui.is_enabled(),
                    format!("{name} — {desc}"),
                )
            });
            if response.clicked() {
                self.apply_mode(mode);
            }
            cursor_y += card_h + 6.0;
        }
        cursor_y += 6.0;

        // --- quick controls (round 10) --------------------------------------
        // Wi-Fi/Bluetooth toggles, brightness/volume sliders in the spec row
        // style: icon + title + subtitle + control. Rows exist only for
        // verifiably present hardware; writes are debounced/paced worker
        // operations, never UI-thread I/O.
        self.flush_quick_slider_writes(ui.ctx());
        let quick_rows = self.quick_panel_row_count();
        let quick_height = quick_card_height(quick_rows);
        if quick_height > 0.0 {
            let card_body = quick_height - 12.0;
            let quick_rect = egui::Rect::from_min_size(
                Pos2::new(inner.min.x, cursor_y),
                Vec2::new(full_w, card_body),
            );
            ui.painter().rect_filled(quick_rect, 8.0, theme::card_fill());
            self.render_panel_quick(ui, quick_rect, strings);
            cursor_y += quick_height;
        }
        // The left column ends at the quick card; in the wide layout the
        // telemetry column restarts at the mode-card top edge, and the
        // toggle rows resume at `left_y` afterwards.
        let left_y = cursor_y;
        if wide {
            cursor_y = top;
        }

        // --- status section -------------------------------------------------
        // Dynamic since round 7: hidden display items collapse the card line
        // by line; disabling everything removes the card entirely (and the
        // window shrinks accordingly — see `panel_layout`).
        let status_lines = self.status_line_visibility();
        let card_height = status_card_height_r12(status_lines);
        if card_height > 0.0 {
            let card_body = card_height - 12.0;
            let status_rect = egui::Rect::from_min_size(
                Pos2::new(right_x, cursor_y),
                Vec2::new(full_w, card_body),
            );
            ui.painter().rect_filled(status_rect, 8.0, theme::card_fill());
            self.render_panel_status(ui, status_rect, strings, status_lines);
            cursor_y += card_height;
        }

        // --- sleep/battery guardian -------------------------------------------
        // Round 8 product surface: concise drain statistics, guardian status
        // and the two newest sessions. The detailed diagnostics/remediation
        // live in Settings; this card is the glanceable honest summary.
        let sleep_rows = self.sleep_panel_row_count();
        let sleep_height = sleep_card_height(sleep_rows);
        let sleep_rect = egui::Rect::from_min_size(
            Pos2::new(right_x, cursor_y),
            Vec2::new(full_w, sleep_height - 12.0),
        );
        ui.painter().rect_filled(sleep_rect, 8.0, theme::card_fill());
        self.render_panel_sleep(ui, sleep_rect, strings);
        cursor_y += sleep_height;
        // The toggle rows continue the LEFT column in the wide layout —
        // resume where the quick card ended.
        if wide {
            cursor_y = left_y;
        }

        // --- toggles ---------------------------------------------------------
        let toggle_rows = [
            (
                strings.panel_agent_mode,
                self.store.config.agent_mode,
                Color32::from_rgb(168, 122, 214),
                0u8,
            ),
            (
                strings.panel_keep_screen_on,
                self.store.config.keep_screen_on,
                Color32::from_rgb(218, 182, 84),
                1u8,
            ),
        ];
        for (label, on, accent, which) in toggle_rows {
            let row_rect = egui::Rect::from_min_size(
                Pos2::new(inner.min.x, cursor_y),
                Vec2::new(full_w, 28.0),
            );
            ui.painter().text(
                Pos2::new(row_rect.min.x + 4.0, row_rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.5),
                theme::text_primary(),
            );
            let switch_rect = egui::Rect::from_min_size(
                Pos2::new(row_rect.max.x - 44.0, row_rect.center().y - 10.0),
                Vec2::new(36.0, 20.0),
            );
            let response = theme::paint_switch(ui, switch_rect, on, accent);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
            });
            if response.clicked() {
                if which == 0 {
                    let next = !self.store.config.agent_mode;
                    self.set_agent_mode(next);
                } else {
                    let next = !self.store.config.keep_screen_on;
                    self.set_keep_screen_on(next);
                }
            }
            cursor_y += 30.0;
        }
        cursor_y += 4.0;

        // --- bottom action row ------------------------------------------------
        // Wide: bottom-aligned inside the right column (lifted from the
        // logical bottom by the row height plus its trailing gap). Single
        // column: flows right after the toggles as before.
        let (action_x, action_y) = if wide {
            (right_x, inner.max.y - 32.0)
        } else {
            (inner.min.x, cursor_y)
        };
        let row_rect = egui::Rect::from_min_size(
            Pos2::new(action_x, action_y),
            Vec2::new(full_w, 28.0),
        );
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(row_rect));
        child_ui.horizontal(|ui| {
            // Tightened spacing: three labelled ghost buttons must fit the
            // shared 308 pt column in both languages.
            ui.spacing_mut().item_spacing.x = 4.0;
            let gear_resp = theme::ghost_button(
                ui,
                strings.panel_settings_button,
                Some(&theme::draw_gear),
                0.0,
            )
            .on_hover_text(strings.panel_settings_tooltip);
            gear_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    ui.is_enabled(),
                    strings.panel_settings_button,
                )
            });
            if gear_resp.clicked() {
                self.open_settings_clicked = true;
            }
            let widget_label = strings.panel_widget_button;
            let widget_resp = theme::ghost_button(
                ui,
                widget_label,
                Some(&theme::draw_widget_icon),
                0.0,
            );
            widget_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), widget_label)
            });
            if widget_resp.clicked() {
                self.toggle_widget_clicked = true;
            }
            let off_resp = theme::ghost_button(
                ui,
                strings.panel_display_off_button,
                Some(&theme::draw_monitor_off),
                0.0,
            )
            .on_hover_text(strings.display_off_wake_hint);
            off_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    ui.is_enabled(),
                    strings.panel_display_off_button,
                )
            });
            if off_resp.clicked() {
                self.display_off_now();
            }
        });

        // Widget visibility echo: small dot on the widget button when the
        // widget is on, so the toggle never feels dead. Painted after the row.
        if self.widget.visible {
            ui.painter().circle_filled(
                Pos2::new(row_rect.min.x + 2.5, row_rect.min.y + 2.5),
                0.0,
                Color32::TRANSPARENT,
            );
        }

        // --- visibility lifecycle ------------------------------------------
        let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
        let focused = ui.input(|input| input.viewport().focused).unwrap_or(false);
        if focused {
            if let Some(panel) = self.panel.as_mut() {
                panel.focus_once_gained = true;
            }
        }
        let (grace_over, focus_once_gained) = self
            .panel
            .as_ref()
            .map(|panel| (Instant::now() >= panel.focus_grace_until, panel.focus_once_gained))
            .unwrap_or((true, false));
        // Auto-hide on focus LOSS, debounced. Only when focus verifiably
        // arrived first and then left — a panel that never got focus
        // (foreground-lockout degradation) stays open and is closed by the
        // toggle click/Escape instead.
        //
        // The 250 ms debounce is the load-bearing gesture-ordering fix
        // (round-6 measurement): when the user clicks our own tray icon to
        // close the panel, focus leaves at mouse-DOWN while the toggle
        // command arrives at mouse-UP. Without the delay the auto-close
        // fired first and the toggle immediately reopened the panel, so a
        // second tray click could never close it. The toggle command is
        // always processed within a few milliseconds of mouse-up (it carries
        // its own repaint request), so by the time the debounce expires the
        // panel is either already closed by the toggle or the focus loss was
        // a genuine click-away. This is the same closing delay Windows uses
        // for its own flyouts, and it is imperceptible in practice.
        let focus_loss_close = if focus_once_gained && grace_over && !focused {
            if let Some(panel) = self.panel.as_mut() {
                if panel.focus_lost_since.is_none() {
                    panel.focus_lost_since = Some(Instant::now());
                }
                panel
                    .focus_lost_since
                    .is_some_and(|since| since.elapsed() >= Duration::from_millis(250))
            } else {
                false
            }
        } else {
            if let Some(panel) = self.panel.as_mut() {
                panel.focus_lost_since = None;
            }
            false
        };
        if escape || focus_loss_close {
            self.panel_close_requested = true;
        }

        if animating {
            ui.ctx().request_repaint();
        } else {
            // 1 Hz refresh strictly while visible — live battery/CPU and the
            // focus watchdog both ride this cadence.
            ui.ctx().request_repaint_after(Duration::from_millis(1000));
        }
    }

    /// Drain telemetry samples generated by the worker owned by the currently
    /// open panel. Multiple queued samples collapse to the newest one, so UI
    /// stalls can never create unbounded channel growth.
    fn panel_live_sample(&mut self) {
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let mut latest = None;
        for sample in panel.telemetry_rx.try_iter() {
            latest = Some(sample);
        }
        if let Some(sample) = latest {
            panel.cpu_percent = sample.cpu_percent;
            panel.cpu_mhz = sample.cpu_mhz;
            panel.battery = sample.battery;
            panel.battery_wmi = sample.battery_wmi;
            panel.memory = sample.memory;
            panel.gpu = sample.gpu;
            panel.hw = sample.hw;
            if let Some(hw) = sample.hw {
                if panel.hw_history.len() >= HW_HISTORY_CAP {
                    panel.hw_history.pop_front();
                }
                panel.hw_history.push_back(hw);
            }
            // Presence accumulation: once a control is verifiably seen it
            // keeps its row for the process lifetime — a later disappearance
            // renders as an honest "unavailable" row, not a vanishing one.
            if sample.quick.wifi.is_some() {
                self.quick_presence[crate::syscontrol::QuickControlKind::WiFi.index()] = true;
            }
            if sample.quick.bluetooth.is_some() {
                self.quick_presence[crate::syscontrol::QuickControlKind::Bluetooth.index()] = true;
            }
            if sample.quick.brightness.is_some() {
                self.quick_presence[crate::syscontrol::QuickControlKind::Brightness.index()] = true;
            }
            if sample.quick.volume.is_some() {
                self.quick_presence[crate::syscontrol::QuickControlKind::Volume.index()] = true;
            }
            // Optimistic overrides retire as soon as measurement converges.
            if optimistic_converged(&panel.brightness_ctl, sample.quick.brightness) {
                panel.brightness_ctl.optimistic = None;
            }
            if optimistic_converged(&panel.volume_ctl, sample.quick.volume.map(|(level, _)| level)) {
                panel.volume_ctl.optimistic = None;
            }
            if let Some((target, _)) = panel.wifi_optimistic {
                if sample.quick.wifi.is_some_and(|state| state.is_on() == target) {
                    panel.wifi_optimistic = None;
                }
            }
            if let Some((target, _)) = panel.bluetooth_optimistic {
                if sample
                    .quick
                    .bluetooth
                    .is_some_and(|state| state.is_on() == target)
                {
                    panel.bluetooth_optimistic = None;
                }
            }
            panel.quick = sample.quick;
        }
    }

    /// The honest effective-state summary for the panel header (D9): what the
    /// machine actually runs — effective overlay plus energy saver — which
    /// can disagree with the selected mode after Eco→Normal.
    fn effective_summary_line(&self, strings: &crate::i18n::Strings) -> String {
        let mut parts = Vec::new();
        if let Some(overlay) = &self.effective_overlay {
            let name = match overlay.as_str() {
                "961cc777-2547-4f9d-8174-7d86181b8a7a" => strings.panel_overlay_efficiency,
                "ded574b5-45a0-4f42-8737-46345c09c238" => strings.panel_overlay_performance,
                _ => strings.panel_overlay_balanced,
            };
            parts.push(name.to_owned());
        }
        if self.es_effective == Some(true) {
            parts.push(strings.panel_es_on.to_owned());
        }
        // The spec-mandated "why this mode" indication (round 10, phase 5):
        // automation-driven modes carry their evidence inline. Manual is
        // the default state and stays unannotated — noise would drown the
        // signal exactly when the automation is not involved.
        match &self.mode_reason {
            crate::appautomate::ModeReason::AutomationRule { process } => {
                parts.push(format!("{} {}", strings.reason_rule, process));
            }
            crate::appautomate::ModeReason::AutomationRestore => {
                parts.push(strings.reason_restored.to_owned());
            }
            crate::appautomate::ModeReason::Manual => {}
        }
        parts.join(" · ")
    }

    /// Flush debounced slider writes whose pacing window has elapsed.
    /// Called every panel frame BEFORE rendering the rows, so the visual
    /// state (optimistic value, in-flight subtitle) updates in the same
    /// pass the write departs. Brightness pacing is 500 ms (measured:
    /// silent driver drops inside ~400 ms); volume has no driver hazard
    /// and paces at 120 ms purely for write coalescing during drags.
    fn flush_quick_slider_writes(&mut self, ctx: &egui::Context) {
        const BRIGHTNESS_PACING: Duration = Duration::from_millis(500);
        const VOLUME_PACING: Duration = Duration::from_millis(120);
        let now = Instant::now();
        // Two phases because of the borrow checker: decide + mutate panel
        // state inside the panel borrow, spawn workers after it ends.
        let (brightness_value, volume_value, awaiting) = {
            let Some(panel) = self.panel.as_mut() else {
                return;
            };
            let brightness_due = crate::syscontrol::slider_write_due(
                panel.brightness_ctl.pending,
                self.quick_in_flight[crate::syscontrol::QuickControlKind::Brightness.index()],
                panel.brightness_ctl.last_write,
                now,
                BRIGHTNESS_PACING,
            );
            let brightness_value = if brightness_due {
                panel.brightness_ctl.pending.take()
            } else {
                None
            };
            let volume_due = crate::syscontrol::slider_write_due(
                panel.volume_ctl.pending,
                self.quick_in_flight[crate::syscontrol::QuickControlKind::Volume.index()],
                panel.volume_ctl.last_write,
                now,
                VOLUME_PACING,
            );
            let volume_value = if volume_due {
                panel.volume_ctl.pending.take()
            } else {
                None
            };
            let mut awaiting = false;
            if let Some(value) = brightness_value {
                panel.brightness_ctl.last_write = Some(now);
                panel.brightness_ctl.optimistic = Some((value, now));
                panel.brightness_ctl.drag = None;
            } else if panel.brightness_ctl.pending.is_some() {
                awaiting = true;
            }
            if let Some(value) = volume_value {
                panel.volume_ctl.last_write = Some(now);
                panel.volume_ctl.optimistic = Some((value, now));
                panel.volume_ctl.drag = None;
            } else if panel.volume_ctl.pending.is_some() {
                awaiting = true;
            }
            (brightness_value, volume_value, awaiting)
        };
        if let Some(value) = brightness_value {
            self.start_quick_level_write(crate::syscontrol::QuickControlKind::Brightness, value);
        }
        if let Some(value) = volume_value {
            self.start_quick_level_write(crate::syscontrol::QuickControlKind::Volume, value);
        }
        if awaiting {
            // A pending value is waiting out its pacing window — re-check
            // promptly instead of at the panel's 1 Hz cadence, or slider
            // release would feel sticky. A few extra frames while the user
            // is actively interacting, zero cost afterwards.
            ctx.request_repaint_after(Duration::from_millis(110));
        }
    }

    /// Render the quick-controls card rows: present hardware only, in the
    /// spec order Wi-Fi, Bluetooth, brightness, volume.
    fn render_panel_quick(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        strings: &crate::i18n::Strings,
    ) {
        let mut row_y = rect.min.y + 5.0;
        let kinds = crate::syscontrol::QuickControlKind::ALL;
        for kind in kinds {
            if !self.quick_presence[kind.index()] {
                continue;
            }
            let row_rect = egui::Rect::from_min_size(
                Pos2::new(rect.min.x, row_y),
                Vec2::new(rect.width(), QUICK_ROW_HEIGHT),
            );
            match kind {
                crate::syscontrol::QuickControlKind::WiFi => {
                    self.render_quick_radio_row(ui, row_rect, strings, crate::syscontrol::RadioKind::WiFi);
                }
                crate::syscontrol::QuickControlKind::Bluetooth => {
                    self.render_quick_radio_row(ui, row_rect, strings, crate::syscontrol::RadioKind::Bluetooth);
                }
                crate::syscontrol::QuickControlKind::Brightness => {
                    self.render_quick_slider_row(ui, row_rect, strings, true);
                }
                crate::syscontrol::QuickControlKind::Volume => {
                    self.render_quick_slider_row(ui, row_rect, strings, false);
                }
            }
            row_y += QUICK_ROW_HEIGHT;
        }
    }

    /// Subtitle resolution shared by all quick rows: a fresh write error
    /// outranks the applying state, which outranks the measured state.
    /// Returns (text, is_error).
    fn quick_row_subtitle(
        &self,
        kind: crate::syscontrol::QuickControlKind,
        applying: bool,
        normal: String,
        strings: &crate::i18n::Strings,
    ) -> (String, bool) {
        if let Some((error_kind, error, at)) = self.quick_error.as_ref() {
            if *error_kind == kind && at.elapsed() < Duration::from_secs(6) {
                return (ellipsize(error, 30), true);
            }
        }
        if applying {
            return (strings.panel_quick_applying.to_owned(), false);
        }
        (normal, false)
    }

    /// One radio toggle row: icon, title, state subtitle, switch control.
    fn render_quick_radio_row(
        &mut self,
        ui: &mut egui::Ui,
        row_rect: egui::Rect,
        strings: &crate::i18n::Strings,
        radio_kind: crate::syscontrol::RadioKind,
    ) {
        use crate::syscontrol::{QuickControlKind, RadioKind, RadioState};
        let kind = match radio_kind {
            RadioKind::WiFi => QuickControlKind::WiFi,
            RadioKind::Bluetooth => QuickControlKind::Bluetooth,
        };
        let center = row_rect.center();
        let icon_center = Pos2::new(row_rect.min.x + 20.0, center.y);
        let now = Instant::now();

        // State pipeline: fresh optimistic target wins over measurement
        // while the radio flip propagates (~1 s measured).
        let Some(panel) = self.panel.as_ref() else {
            return;
        };
        let telemetry = match radio_kind {
            RadioKind::WiFi => panel.quick.wifi,
            RadioKind::Bluetooth => panel.quick.bluetooth,
        };
        let optimistic = match radio_kind {
            RadioKind::WiFi => panel.wifi_optimistic,
            RadioKind::Bluetooth => panel.bluetooth_optimistic,
        }
        .filter(|(_, since)| now.duration_since(*since) < Duration::from_secs(4));
        let in_flight = self.quick_in_flight[kind.index()];

        let (on, disabled) = if let Some((target, _)) = optimistic {
            (target, false)
        } else {
            match telemetry {
                Some(RadioState::On) => (true, false),
                Some(RadioState::Off) => (false, false),
                Some(RadioState::Disabled) => (false, true),
                // Presence bit says the hardware exists but this sample
                // cannot read it — render the last honest thing: off-looking
                // but with the unavailable subtitle, never a lie.
                None => (false, true),
            }
        };

        let title = match radio_kind {
            RadioKind::WiFi => strings.panel_quick_wifi,
            RadioKind::Bluetooth => strings.panel_quick_bluetooth,
        };
        let normal_subtitle = match telemetry {
            Some(RadioState::On) => strings.panel_quick_on.to_owned(),
            Some(RadioState::Off) => strings.panel_quick_off.to_owned(),
            Some(RadioState::Disabled) => strings.panel_quick_disabled.to_owned(),
            None => strings.panel_unavailable.to_owned(),
        };
        let (subtitle, is_error) =
            self.quick_row_subtitle(kind, in_flight, normal_subtitle, strings);

        // Icon dimmed when off — state echo through shape AND text.
        let icon_color = if on {
            Color32::from_rgb(130, 200, 255)
        } else {
            theme::text_faint()
        };
        match radio_kind {
            RadioKind::WiFi => theme::draw_wifi(ui.painter(), icon_center, icon_color),
            RadioKind::Bluetooth => theme::draw_bluetooth(ui.painter(), icon_center, icon_color),
        }
        ui.painter().text(
            Pos2::new(row_rect.min.x + 38.0, center.y - 8.0),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.0),
            theme::text_primary(),
        );
        ui.painter().text(
            Pos2::new(row_rect.min.x + 38.0, center.y + 8.0),
            Align2::LEFT_CENTER,
            subtitle,
            FontId::proportional(9.5),
            if is_error {
                Color32::from_rgb(235, 130, 118)
            } else {
                theme::text_faint()
            },
        );

        let switch_rect = egui::Rect::from_min_size(
            Pos2::new(row_rect.max.x - 46.0, center.y - 10.0),
            Vec2::new(36.0, 20.0),
        );
        if disabled && optimistic.is_none() {
            // System-disabled radios cannot be toggled through the API —
            // paint the truth instead of a broken switch.
            theme::paint_switch(ui, switch_rect, false, theme::text_faint());
        } else {
            let response = theme::paint_switch(ui, switch_rect, on, Color32::from_rgb(88, 160, 230));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title)
            });
            if response.clicked() && !in_flight {
                let target = !on;
                if let Some(panel) = self.panel.as_mut() {
                    match radio_kind {
                        RadioKind::WiFi => panel.wifi_optimistic = Some((target, Instant::now())),
                        RadioKind::Bluetooth => {
                            panel.bluetooth_optimistic = Some((target, Instant::now()))
                        }
                    }
                }
                self.start_quick_radio_write(radio_kind, target);
            }
        }
    }

    /// One slider row (brightness or volume): icon, title, percent/state
    /// subtitle, slider control. Volume's icon doubles as the mute toggle.
    fn render_quick_slider_row(
        &mut self,
        ui: &mut egui::Ui,
        row_rect: egui::Rect,
        strings: &crate::i18n::Strings,
        brightness: bool,
    ) {
        use crate::syscontrol::QuickControlKind;
        let kind = if brightness {
            QuickControlKind::Brightness
        } else {
            QuickControlKind::Volume
        };
        let center = row_rect.center();
        let icon_center = Pos2::new(row_rect.min.x + 20.0, center.y);
        let now = Instant::now();

        let Some(panel) = self.panel.as_ref() else {
            return;
        };
        let (channel, telemetry_level) = if brightness {
            (panel.brightness_ctl, panel.quick.brightness)
        } else {
            (panel.volume_ctl, panel.quick.volume.map(|(level, _)| level))
        };
        let muted = !brightness && panel.quick.volume.is_some_and(|(_, muted)| muted);
        let in_flight = self.quick_in_flight[kind.index()];
        let display_value = slider_display_value(&channel, telemetry_level, now);

        let title = if brightness {
            strings.panel_quick_brightness
        } else {
            strings.panel_quick_volume
        };
        let normal_subtitle = match (display_value, telemetry_level) {
            (_, None) => strings.panel_unavailable.to_owned(),
            (Some(value), _) if muted => format!("{value}% · {}", strings.panel_quick_muted),
            (Some(value), _) => format!("{value}%"),
            (None, Some(level)) => format!("{level}%"),
        };
        let (subtitle, is_error) =
            self.quick_row_subtitle(kind, in_flight, normal_subtitle, strings);

        let icon_color = theme::text_secondary();
        if brightness {
            theme::draw_brightness(ui.painter(), icon_center, icon_color);
        } else {
            // The volume icon is also the mute toggle — a real button, not
            // a decorative glyph, because mute is the action users reach
            // for in a hurry.
            let icon_rect = egui::Rect::from_center_size(icon_center, Vec2::new(26.0, 26.0));
            let icon_response = ui.interact(
                icon_rect,
                ui.scope_id().with("volume-mute-toggle"),
                egui::Sense::click(),
            );
            if icon_response.is_pointer_button_down_on() {
                ui.painter().rect_filled(
                    icon_rect,
                    7.0,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 42),
                );
            } else if icon_response.hovered() {
                ui.painter().rect_filled(icon_rect, 7.0, theme::card_fill_hover());
            }
            theme::draw_volume(ui.painter(), icon_center, icon_color, muted);
            icon_response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), strings.panel_quick_muted)
            });
            if icon_response.clicked() && !in_flight {
                self.start_quick_mute_write(!muted);
            }
        }
        ui.painter().text(
            Pos2::new(row_rect.min.x + 38.0, center.y - 8.0),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.0),
            theme::text_primary(),
        );
        ui.painter().text(
            Pos2::new(row_rect.min.x + 38.0, center.y + 8.0),
            Align2::LEFT_CENTER,
            subtitle,
            FontId::proportional(9.5),
            if is_error {
                Color32::from_rgb(235, 130, 118)
            } else {
                theme::text_faint()
            },
        );

        // Slider control: the widget writes into the interaction channel,
        // never to the system — the flush pass paces actual writes.
        let slider_rect = egui::Rect::from_min_size(
            Pos2::new(row_rect.max.x - 128.0, center.y - 11.0),
            Vec2::new(118.0, 22.0),
        );
        let mut value = display_value.unwrap_or(telemetry_level.unwrap_or(0));
        let response = ui.put(
            slider_rect,
            egui::Slider::new(&mut value, 0..=100)
                .show_value(false)
                .trailing_fill(true),
        );
        if response.changed() {
            if let Some(panel) = self.panel.as_mut() {
                let channel = if brightness {
                    &mut panel.brightness_ctl
                } else {
                    &mut panel.volume_ctl
                };
                channel.drag = Some(value);
                channel.pending = Some(value);
            }
        }
    }

    /// Guardian status line parts: label, color, activation count and the
    /// estimated-savings suffix — shared between the compact and full card.
    fn guardian_line(
        &self,
        snapshot: &crate::sleepforensics::SleepForensicsSnapshot,
        strings: &crate::i18n::Strings,
    ) -> (&'static str, Color32, usize, String) {
        let thresholds = crate::sleepguardian::GuardianThresholds {
            ac_minutes: self.store.config.hibernate_after_sleep_minutes_ac,
            dc_minutes: self.store.config.hibernate_after_sleep_minutes_dc,
        };
        let guardian_on = thresholds.ac_minutes != 0 || thresholds.dc_minutes != 0;
        let guardian_blocked = guardian_on
            && !snapshot
                .capabilities
                .operational_auto_hibernate_blockers(thresholds)
                .is_empty();
        let activations = snapshot.guardian.hibernate_requests + snapshot.guardian.rehibernate_requests;
        let guardian_state = if !guardian_on {
            strings.panel_sleep_guardian_off
        } else if guardian_blocked {
            strings.panel_sleep_guardian_blocked
        } else {
            strings.panel_sleep_guardian_active
        };
        let guardian_color = if !guardian_on {
            theme::text_faint()
        } else if guardian_blocked {
            Color32::from_rgb(224, 168, 88)
        } else {
            Color32::from_rgb(126, 200, 132)
        };
        let savings = snapshot
            .guardian
            .estimated_saved_percent_points
            .map(|value| format!(" ≈{value:.1}%", ))
            .unwrap_or_default();
        (guardian_state, guardian_color, activations, savings)
    }

    fn render_panel_sleep(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        strings: &crate::i18n::Strings,
    ) {
        ui.painter().text(
            Pos2::new(rect.min.x + 12.0, rect.min.y + 13.0),
            Align2::LEFT_CENTER,
            strings.panel_sleep_title,
            FontId::proportional(11.5),
            theme::text_faint(),
        );

        let snapshot = self.sleep_snapshot.as_ref();

        // Compact empty state: no session rows — title row, guardian status
        // on that same row, one short line. No empty graph, no "unknown ×0".
        if snapshot.is_none_or(|s| s.recent_sessions.is_empty()) {
            if let Some(snapshot) = snapshot {
                let (guardian_state, guardian_color, _activations, savings) =
                    self.guardian_line(snapshot, strings);
                ui.painter().text(
                    Pos2::new(rect.max.x - 12.0, rect.min.y + 13.0),
                    Align2::RIGHT_CENTER,
                    ellipsize(&format!("{guardian_state}{savings}"), 30),
                    FontId::proportional(10.0),
                    guardian_color,
                );
            }
            let text = match snapshot {
                None => {
                    if let Some(error) = self.sleep_snapshot_error.as_deref() {
                        ellipsize(&format!("{}: {error}", strings.settings_sleep_error), 48)
                    } else {
                        strings.panel_sleep_loading.to_owned()
                    }
                }
                Some(_) => strings.panel_sleep_no_data.to_owned(),
            };
            ui.painter().text(
                Pos2::new(rect.min.x + 12.0, rect.min.y + 36.0),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(10.0),
                theme::text_secondary(),
            );
            return;
        }
        let Some(snapshot) = snapshot else {
            return;
        };

        // Round-12 sleep visual block: the weighted drain rate as the hero
        // metric, guardian state as a semantic line, recent sessions as a
        // colored timeline strip — sleep quality visible at a glance instead
        // of a wall of timestamps. Card geometry is unchanged.
        let content_left = rect.min.x + 12.0;
        let content_width = rect.width() - 24.0;

        if let Some(rate) = snapshot.stats.weighted_percent_per_hour {
            viz::paint_big_readout(
                ui.painter(),
                content_left + 56.0,
                rect.min.y + 22.0,
                &format!("{rate:.2}"),
                "%/h",
                strings.panel_sleep_average_label,
                theme::text_primary(),
            );
        } else {
            ui.painter().text(
                Pos2::new(content_left, rect.min.y + 32.0),
                Align2::LEFT_CENTER,
                format!("{}: {}", strings.panel_sleep_average_label, strings.panel_sleep_average_unknown),
                FontId::proportional(10.0),
                theme::text_primary(),
            );
        }

        let (guardian_state, guardian_color, activations, savings) =
            self.guardian_line(snapshot, strings);
        ui.painter().text(
            Pos2::new(rect.max.x - 12.0, rect.min.y + 30.0),
            Align2::RIGHT_CENTER,
            ellipsize(&format!("{guardian_state} ×{activations}{savings}"), 34),
            FontId::proportional(10.0),
            guardian_color,
        );

        // Session timeline: up to eight recent sessions as duration-scaled
        // segments, oldest on the left. Color encodes measured drain quality
        // — green is healthy sleep, red is the machine burning battery in
        // its bag. Hibernated or unmeasurable sessions are intentionally
        // neutral rather than dressed up as good or bad news.
        let strip_y = rect.min.y + 64.0;
        let strip_height = 9.0;
        {
            let sessions: Vec<&crate::sleepjournal::SleepSession> = snapshot
                .recent_sessions
                .iter()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let total_ms: i64 = sessions
                .iter()
                .map(|session| session.duration_ms().max(1))
                .sum();
            let gap = 2.0;
            let usable = content_width - gap * (sessions.len().saturating_sub(1)) as f32;
            let mut cursor_x = content_left;
            for session in &sessions {
                let width = (usable * session.duration_ms().max(1) as f32 / total_ms as f32).max(3.0);
                let color = session_color(session);
                let segment = egui::Rect::from_min_size(
                    Pos2::new(cursor_x, strip_y),
                    Vec2::new(width, strip_height),
                );
                ui.painter().rect_filled(segment, 2.0, color);
                cursor_x += width + gap;
            }
            // Duration captions under the strip: total span covered and the
            // newest session's length — the facts the text rows carried,
            // minus the timestamp noise.
            ui.painter().text(
                Pos2::new(content_left, strip_y + strip_height + 5.0),
                Align2::LEFT_TOP,
                timeline_span_text(&sessions, strings),
                FontId::proportional(8.0),
                theme::text_faint(),
            );
        }
    }

    fn render_panel_status(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        strings: &crate::i18n::Strings,
        lines: StatusLineVisibility,
    ) {
        let items = self.store.config.display;
        let panel = self.panel.as_ref();
        let battery = panel.and_then(|panel| panel.battery);
        let battery_wmi = panel.and_then(|panel| panel.battery_wmi);
        let cpu_percent = panel.and_then(|panel| panel.cpu_percent);
        let cpu_mhz = panel.and_then(|panel| panel.cpu_mhz);
        let memory = panel.and_then(|panel| panel.memory);
        let gpu = panel.map(|panel| panel.gpu).unwrap_or(GpuStatus {
            utilization_percent: None,
            shared_memory_bytes: None,
            frequency_mhz: None,
        });

        // Round-12 block layout: battery hero, system mini-grid, thermal
        // visual block. Explicit block cursor arithmetic — the 20 px text-row
        // pitch is gone from this card entirely.
        let mut cursor = rect.min.y + 10.0;

        // --- battery hero ---------------------------------------------------
        let mut battery_y = None;
        if lines.battery {
            battery_y = Some(cursor + 16.0);
            paint_battery_hero(ui, rect, cursor, battery, battery_wmi, &items, strings, lines.battery_details);
            cursor += if lines.battery_details { 46.0 } else { 34.0 };
        } else if lines.battery_details {
            // Orphaned quasi-static health facts: the user hid the live
            // battery row but kept firmware details — small honest text row.
            ui.painter().text(
                Pos2::new(rect.min.x + 16.0, cursor + 10.0),
                Align2::LEFT_CENTER,
                ellipsize(&battery_details_text(battery_wmi, strings), 62),
                FontId::proportional(9.7),
                theme::text_secondary(),
            );
            cursor += 20.0;
        }

        // --- system mini-grid ------------------------------------------------
        if lines.cpu || lines.gpu || lines.memory {
            paint_system_grid(ui, rect, cursor, cpu_percent, cpu_mhz, gpu, memory, &items, strings, lines);
            cursor += SYSTEM_GRID_HEIGHT;
        }

        // --- thermal visual block --------------------------------------------
        if lines.hardware {
            if let Some(hw) = panel.and_then(|panel| panel.hw) {
                let history: Vec<f32> = panel
                    .map(|panel| {
                        panel
                            .hw_history
                            .iter()
                            .filter_map(|sample| {
                                sample.cpu_package_centic.map(|centic| centic as f32 / 100.0)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                paint_thermal_block(ui, rect, cursor, hw, &history, strings);
            }
        }

        // Energy-saver-forced-efficiency honesty note (D9): visible exactly
        // when the effective state can surprise the user.
        if self.es_effective == Some(true) && self.effective_mode != Some(Mode::Eco) {
            if let Some(battery_y) = battery_y {
                ui.painter().text(
                    Pos2::new(rect.max.x - 8.0, battery_y),
                    Align2::RIGHT_CENTER,
                    strings.panel_es_on,
                    FontId::proportional(10.0),
                    Color32::from_rgb(126, 200, 132),
                );
            }
        }
    }

}

/// Round-12 battery hero: the charge percent as the large hero number with
/// the battery glyph, live power flow direction in watts and remaining time
/// — the same facts the text row carried, visual-first. Firmware health
/// facts fold in as a small-caps line when the details item is enabled.
/// Every field degrades independently; nothing invented.
fn paint_battery_hero(
    ui: &mut egui::Ui,
    card_rect: egui::Rect,
    top: f32,
    battery: Option<BatteryStatus>,
    battery_wmi: Option<BatteryWmiDetails>,
    items: &crate::config::DisplayItems,
    strings: &crate::i18n::Strings,
    with_details: bool,
) {
    let painter = ui.painter();
    let left = card_rect.min.x + 16.0;
    let Some(battery) = battery.filter(|b| b.present) else {
        painter.text(
            Pos2::new(left, top + 14.0),
            Align2::LEFT_CENTER,
            strings.panel_unavailable,
            FontId::proportional(10.5),
            theme::text_secondary(),
        );
        return;
    };

    let fill = battery.percent.unwrap_or(0) as f32 / 100.0;
    let state_color = if battery.on_ac {
        Color32::from_rgb(120, 200, 130)
    } else {
        theme::text_secondary()
    };
    theme::draw_battery(
        painter,
        Pos2::new(left + 2.0, top + 15.0),
        fill,
        battery.charging,
        state_color,
    );

    // Hero percent — the same 24 px visual weight as the thermal readouts.
    if items.battery_percent {
        viz::paint_big_readout(
            painter,
            left + 76.0,
            top,
            &battery.percent.map_or_else(|| "\u{2014}".to_owned(), |p| format!("{p}")),
            "%",
            "",
            if battery.on_ac {
                Color32::from_rgb(126, 200, 132)
            } else {
                theme::text_primary()
            },
        );
    }

    // Power flow + time remaining as the state line right of the hero: the
    // semantic content of the old text row, minus the sentence noise.
    let mut state_parts: Vec<String> = Vec::new();
    if items.watts {
        match crate::sysmon::watts_display(&battery) {
            Some((w, crate::sysmon::WattsDirection::Charging)) => {
                state_parts.push(format!("\u{2191} {} W", crate::sysmon::watts_value_text(w)));
            }
            Some((w, crate::sysmon::WattsDirection::Discharging)) => {
                state_parts.push(format!("\u{2193} {} W", crate::sysmon::watts_value_text(w)));
            }
            None => {}
        }
    }
    if state_parts.is_empty() {
        if battery.charging {
            state_parts.push(strings.panel_battery_charging.to_owned());
        } else if !battery.on_ac {
            state_parts.push(strings.panel_battery_on_battery.to_owned());
        }
    }
    painter.text(
        Pos2::new(left + 148.0, top + 12.0),
        Align2::LEFT_CENTER,
        state_parts.join("  \u{00b7}  "),
        FontId::proportional(12.5),
        state_color,
    );

    if items.time_remaining && !battery.on_ac {
        if let Some(seconds) = battery.seconds_remaining.filter(|sec| *sec > 0) {
            let hours = seconds / 3600;
            let minutes = seconds % 3600 / 60;
            let value = if hours > 0 {
                format!("{hours}:{:02}", minutes)
            } else {
                format!("{minutes}m")
            };
            let value_font = FontId::proportional(17.0);
            let galley = painter.layout_no_wrap(value.clone(), value_font.clone(), theme::text_primary());
            let x = card_rect.max.x - 16.0 - galley.size().x;
            painter.galley(Pos2::new(x, top + 4.0), galley, theme::text_primary());
            painter.text(
                Pos2::new(card_rect.max.x - 16.0, top + 24.0),
                Align2::RIGHT_TOP,
                strings.panel_battery_time_remaining.to_uppercase(),
                FontId::proportional(7.5),
                viz::label_color(),
            );
        }
    }

    if with_details {
        painter.text(
            Pos2::new(left, top + 36.0),
            Align2::LEFT_CENTER,
            ellipsize(&battery_details_text(battery_wmi, strings), 66).to_uppercase(),
            FontId::proportional(8.0),
            viz::label_color(),
        );
    }
}

/// Round-12 system mini-grid: CPU, GPU and memory as equal-width visual
/// mini-readouts — caps label, medium value, micro proportion bar. Replaces
/// the three text rows; honors the same per-item display toggles.
fn paint_system_grid(
    ui: &mut egui::Ui,
    card_rect: egui::Rect,
    top: f32,
    cpu_percent: Option<f32>,
    cpu_mhz: Option<u32>,
    gpu: GpuStatus,
    memory: Option<MemoryStatus>,
    items: &crate::config::DisplayItems,
    strings: &crate::i18n::Strings,
    lines: StatusLineVisibility,
) {
    let painter = ui.painter();
    let left = card_rect.min.x + 16.0;
    let width = card_rect.width() - 32.0;
    let third = width / 3.0;

    let mut column = 0usize;

    if lines.cpu {
        let center = left + third * (column as f32 + 0.5);
        column += 1;
        let value = if items.cpu_load {
            cpu_percent.map_or_else(|| "\u{2014}".to_owned(), |fraction| format!("{:.0}", fraction * 100.0))
        } else {
            cpu_mhz.map_or_else(|| "\u{2014}".to_owned(), |mhz| format!("{:.1}", mhz as f32 / 1000.0))
        };
        let unit = if items.cpu_load { "%" } else { "GHz" };
        let sub = if items.cpu_load && items.cpu_freq {
            cpu_mhz.map(|mhz| format!("{:.1} GHz", mhz as f32 / 1000.0))
        } else {
            None
        };
        paint_grid_cell(
            painter,
            center,
            third - 12.0,
            top,
            strings.panel_cpu,
            &value,
            unit,
            sub.as_deref(),
            if items.cpu_load { cpu_percent } else { None },
            Color32::from_rgb(112, 170, 220),
        );
    }

    if lines.gpu {
        let center = left + third * (column as f32 + 0.5);
        column += 1;
        let value = gpu
            .utilization_percent
            .map_or_else(|| "\u{2014}".to_owned(), |percent| format!("{percent:.0}"));
        let sub = gpu
            .shared_memory_bytes
            .map(|bytes| format!("{:.1} GiB", bytes as f32 / (1u64 << 30) as f32));
        paint_grid_cell(
            painter,
            center,
            third - 12.0,
            top,
            strings.panel_gpu,
            &value,
            "%",
            sub.as_deref(),
            gpu.utilization_percent.map(|percent| percent / 100.0),
            Color32::from_rgb(178, 142, 220),
        );
    }

    if lines.memory {
        let center = left + third * (column as f32 + 0.5);
        let (value, sub, fraction) = match memory {
            Some(memory) if memory.total_bytes > 0 => {
                let used = memory.total_bytes - memory.available_bytes;
                let fraction = used as f32 / memory.total_bytes as f32;
                (
                    format!("{:.0}", fraction * 100.0),
                    Some(format!(
                        "{:.1}/{:.1} GiB",
                        used as f32 / (1u64 << 30) as f32,
                        memory.total_bytes as f32 / (1u64 << 30) as f32
                    )),
                    Some(fraction),
                )
            }
            _ => ("\u{2014}".to_owned(), None, None),
        };
        paint_grid_cell(
            painter,
            center,
            third - 12.0,
            top,
            strings.panel_memory,
            &value,
            "%",
            sub.as_deref(),
            fraction,
            Color32::from_rgb(126, 200, 160),
        );
    }
}

/// One mini-readout cell of the system grid: caps label on top, medium
/// value with unit, optional tiny subline fact, micro proportion bar.
#[allow(clippy::too_many_arguments)]
fn paint_grid_cell(
    painter: &egui::Painter,
    center_x: f32,
    width: f32,
    top: f32,
    label: &str,
    value: &str,
    unit: &str,
    subline: Option<&str>,
    fraction: Option<f32>,
    color: Color32,
) {
    painter.text(
        Pos2::new(center_x, top),
        Align2::CENTER_TOP,
        label.to_uppercase(),
        FontId::proportional(8.0),
        viz::label_color(),
    );
    let value_font = FontId::proportional(15.0);
    let unit_color = Color32::from_rgba_unmultiplied(255, 255, 255, 140);
    let value_galley = painter.layout_no_wrap(value.to_owned(), value_font, theme::text_primary());
    let unit_galley = painter.layout_no_wrap(format!(" {unit}"), FontId::proportional(8.5), unit_color);
    let total_w = value_galley.size().x + unit_galley.size().x;
    let value_w = value_galley.size().x;
    let start_x = center_x - total_w / 2.0;
    painter.galley(Pos2::new(start_x, top + 11.0), value_galley, theme::text_primary());
    painter.galley(Pos2::new(start_x + value_w, top + 17.0), unit_galley, unit_color);

    if let Some(subline) = subline {
        painter.text(
            Pos2::new(center_x, top + 29.0),
            Align2::CENTER_TOP,
            subline,
            FontId::proportional(8.0),
            theme::text_secondary(),
        );
    }
    if let Some(fraction) = fraction {
        let bar_rect = egui::Rect::from_min_size(
            Pos2::new(center_x - width / 2.0, top + 40.0),
            Vec2::new(width, 3.0),
        );
        viz::paint_proportion_bar(painter, bar_rect, fraction, color);
    }
}

/// Round-12 thermal visual block — the Tesla-service surface: hero readouts
/// for package temperature, package power and fan speed; the temperature
/// sparkline breathing under them; the fan duty bar at the bottom. Every
/// field degrades independently exactly like the text line did: absent data
/// renders a dash readout, never an invented number.
fn paint_thermal_block(
    ui: &mut egui::Ui,
    card_rect: egui::Rect,
    top: f32,
    hw: HwPanelSample,
    temp_history: &[f32],
    strings: &crate::i18n::Strings,
) {
    let painter = ui.painter();
    let left = card_rect.min.x + 16.0;
    let width = card_rect.width() - 32.0;

    // --- hero row: three readouts, equal thirds ---------------------------
    let third = width / 3.0;
    let centers = [
        left + third * 0.5,
        left + third * 1.5,
        left + third * 2.5,
    ];

    let celsius = hw.cpu_package_centic.map(|centic| centic as f32 / 100.0);
    let temp_color = celsius.map(viz::thermal_color).unwrap_or(theme::text_secondary());
    viz::paint_big_readout(
        painter,
        centers[0],
        top,
        &celsius.map_or_else(|| "—".to_owned(), |c| format!("{c:.0}")),
        "°C",
        strings.panel_hw_cpu_package,
        temp_color,
    );

    let watts = hw.package_power_mw.map(|mw| mw as f32 / 1000.0);
    viz::paint_big_readout(
        painter,
        centers[1],
        top,
        &watts.map_or_else(|| "—".to_owned(), |w| format!("{w:.1}")),
        "W",
        strings.panel_hw_power_label,
        theme::text_primary(),
    );

    viz::paint_big_readout(
        painter,
        centers[2],
        top,
        &hw.fan_rpm.map_or_else(|| "—".to_owned(), |rpm| format!("{rpm}")),
        strings.unit_rpm,
        strings.panel_hw_fan_label,
        Color32::from_rgb(120, 190, 225),
    );

    // --- temperature sparkline ---------------------------------------------
    let spark_rect = egui::Rect::from_min_size(
        Pos2::new(left, top + 46.0),
        Vec2::new(width, 24.0),
    );
    viz::paint_sparkline(painter, spark_rect, temp_history, temp_color);

    // --- fan duty bar --------------------------------------------------------
    let duty_y = top + 80.0;
    painter.text(
        Pos2::new(left, duty_y + 5.0),
        Align2::LEFT_CENTER,
        strings.panel_hw_fan_duty_label.to_uppercase(),
        FontId::proportional(8.0),
        viz::label_color(),
    );
    if let Some(duty) = hw.fan_duty_raw {
        let fraction = duty as f32 / 255.0;
        let bar_rect = egui::Rect::from_min_size(
            Pos2::new(left + 62.0, duty_y + 1.0),
            Vec2::new(width - 62.0 - 40.0, 8.0),
        );
        viz::paint_proportion_bar(painter, bar_rect, fraction, Color32::from_rgb(120, 190, 225));
        painter.text(
            Pos2::new(card_rect.max.x - 16.0, duty_y + 5.0),
            Align2::RIGHT_CENTER,
            format!("{:.0}%", fraction * 100.0),
            FontId::proportional(10.5),
            theme::text_primary(),
        );
    }
}

#[cfg(test)]
fn gib(bytes: u64) -> f32 {
    bytes as f32 / 1024.0 / 1024.0 / 1024.0
}

fn battery_details_text(
    details: Option<BatteryWmiDetails>,
    strings: &crate::i18n::Strings,
) -> String {
    let mut parts = Vec::new();
    if let Some(details) = details {
        if let Some(full_mwh) = details.full_charge_capacity_mwh {
            parts.push(format!("{:.1} Wh", full_mwh as f32 / 1000.0));
        }
        if let Some(wear) = details.wear_percent() {
            parts.push(format!("{} {:.1}%", strings.panel_wear_label, wear));
        }
        if let Some(cycles) = details.cycle_count {
            parts.push(format!("{}: {cycles}", strings.panel_cycles_label));
        }
    }
    if parts.is_empty() {
        format!(
            "{}: {}",
            strings.panel_battery_health, strings.panel_unavailable
        )
    } else {
        format!("{}: {}", strings.panel_battery_health, parts.join(" · "))
    }
}

#[cfg(test)]
fn gpu_text(gpu: GpuStatus, strings: &crate::i18n::Strings) -> String {
    format!("{}: {}", strings.panel_gpu, gpu_value_text(gpu, strings))
}

#[cfg(test)]
fn gpu_value_text(gpu: GpuStatus, strings: &crate::i18n::Strings) -> String {
    let mut parts = Vec::new();
    if let Some(utilization) = gpu.utilization_percent {
        parts.push(format!("{utilization:>3.0}%"));
    }
    if let Some(shared) = gpu.shared_memory_bytes {
        parts.push(format!(
            "{} {:.1} {}",
            strings.panel_shared_memory_label,
            gib(shared),
            strings.unit_gb
        ));
    }
    // Currently always None on the generic Windows source. The field is
    // rendered only if a future supported clock source exists; we never use
    // a driver-specific or guessed clock as if it were generic telemetry.
    if let Some(mhz) = gpu.frequency_mhz {
        parts.push(format!("{:>4.1} GHz", mhz as f32 / 1000.0));
    }
    if parts.is_empty() {
        strings.panel_unavailable.to_owned()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
fn memory_text(memory: Option<MemoryStatus>, strings: &crate::i18n::Strings) -> String {
    format!(
        "{}: {}",
        strings.panel_memory,
        memory_value_text(memory, strings)
    )
}

#[cfg(test)]
fn memory_value_text(memory: Option<MemoryStatus>, strings: &crate::i18n::Strings) -> String {
    let Some(memory) = memory else {
        return strings.panel_unavailable.to_owned();
    };
    let used = memory.total_bytes.saturating_sub(memory.available_bytes);
    let percent = memory
        .used_percent()
        .map(|value| format!(" · {value:>3.0}%"))
        .unwrap_or_default();
    format!(
        "{:.1}/{:.1} {}{}",
        gib(used),
        gib(memory.total_bytes),
        strings.unit_gb,
        percent
    )
}

fn ellipsize(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut truncated: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
fn utc_clock(unix_ms: i64) -> String {
    let minute_of_day = unix_ms.div_euclid(60_000).rem_euclid(1_440);
    format!("{:02}:{:02}Z", minute_of_day / 60, minute_of_day % 60)
}

pub(crate) fn sleep_duration_text(duration_ms: i64, strings: &crate::i18n::Strings) -> String {
    let (hours, minutes) = crate::sleepforensics::duration_hours_minutes(duration_ms);
    if hours > 0 {
        format!(
            "{hours} {} {minutes} {}",
            strings.time_h_short, strings.time_min_short
        )
    } else {
        format!("{minutes} {}", strings.time_min_short)
    }
}

pub(crate) fn wake_source_text(
    session: &crate::sleepjournal::SleepSession,
    strings: &crate::i18n::Strings,
) -> String {
    // The executable identity is minibook-toolkit itself, not a device-specific
    // hardcoding. Owner/path evidence comes from the Power-Troubleshooter log.
    let summary = crate::sleepforensics::summarize_wake_source(session, "minibook-toolkit.exe");
    match summary.kind {
        crate::sleepforensics::WakeSourceKind::OurTimer => {
            strings.panel_sleep_wake_power_mode.to_owned()
        }
        crate::sleepforensics::WakeSourceKind::OtherTimerOrSource => summary
            .object_name
            .as_deref()
            .map(|name| ellipsize(name, 18))
            .unwrap_or_else(|| strings.panel_sleep_wake_unknown.to_owned()),
        crate::sleepforensics::WakeSourceKind::Unknown => {
            strings.panel_sleep_wake_unknown.to_owned()
        }
    }
}

/// Human-facing drain text shared by the compact panel and detailed settings
/// rows. The important honesty boundary is centralized here: unchanged
/// quantized capacity endpoints are not evidence of zero power use and must
/// never render as a precise `+0.0%` loss. Negative percentage points remain
/// signed because they truthfully mean charge gained.
pub(crate) fn drain_measurement_text(
    measurement: &crate::sleepjournal::DrainMeasurement,
    strings: &crate::i18n::Strings,
    include_rate: bool,
) -> String {
    match measurement.direction {
        crate::sleepjournal::DrainDirection::NoMeasuredDrop => {
            strings.panel_sleep_no_measured_drop.to_owned()
        }
        crate::sleepjournal::DrainDirection::Drain
        | crate::sleepjournal::DrainDirection::Charge => {
            if include_rate {
                format!(
                    "{} {:+.1}% ({:+.2}%/h)",
                    strings.panel_sleep_lost,
                    measurement.percent_points,
                    measurement.percent_per_hour
                )
            } else {
                format!(
                    "{} {:+.1}%",
                    strings.panel_sleep_lost, measurement.percent_points
                )
            }
        }
    }
}

/// Round-12 timeline segment color: measured drain quality drives the hue.
/// Thresholds mirror the guardian's own notion of healthy sleep — under
/// 0.75 %/h the machine is sleeping properly, above 2 %/h something kept it
/// awake. Hibernate sessions and sessions without endpoints are neutral.
fn session_color(session: &crate::sleepjournal::SleepSession) -> Color32 {
    if crate::sleepforensics::is_hibernate_session(session) {
        return Color32::from_rgb(88, 106, 138);
    }
    match crate::sleepjournal::assess_drain(session) {
        Some(measurement) if measurement.percent_per_hour <= 0.75 => {
            Color32::from_rgb(96, 178, 120)
        }
        Some(measurement) if measurement.percent_per_hour <= 2.0 => {
            Color32::from_rgb(206, 164, 84)
        }
        Some(_) => Color32::from_rgb(206, 96, 84),
        None => Color32::from_rgb(72, 76, 92),
    }
}

/// Compact caption of the timeline coverage: number of sessions and the
/// span they cover, e.g. "8 sessions · 3 days". Honest degradation to
/// hours when the journal is young.
fn timeline_span_text(
    sessions: &[&crate::sleepjournal::SleepSession],
    strings: &crate::i18n::Strings,
) -> String {
    let _ = strings;
    let Some(first) = sessions.first() else {
        return String::new();
    };
    let Some(last) = sessions.last() else {
        return String::new();
    };
    let span_ms = last.wake_unix_ms - first.sleep_unix_ms;
    let hours = span_ms / 3_600_000;
    if hours >= 48 {
        format!("{} sessions · {} days", sessions.len(), hours / 24)
    } else if hours >= 1 {
        format!("{} sessions · {hours} h", sessions.len())
    } else {
        format!("{} sessions", sessions.len())
    }
}

#[cfg(test)]
fn sleep_session_line(
    session: &crate::sleepjournal::SleepSession,
    strings: &crate::i18n::Strings,
) -> String {
    let mut parts = vec![
        utc_clock(session.sleep_unix_ms),
        sleep_duration_text(session.duration_ms(), strings),
    ];
    if let Some(measurement) = crate::sleepjournal::assess_drain(session) {
        parts.push(drain_measurement_text(&measurement, strings, false));
    } else {
        parts.push(format!("{} —", strings.panel_sleep_lost));
    }
    parts.push(wake_source_text(session, strings));
    if crate::sleepforensics::is_hibernate_session(session) {
        parts.push(strings.panel_sleep_hibernate.to_owned());
    }
    ellipsize(&parts.join(" · "), 66)
}
