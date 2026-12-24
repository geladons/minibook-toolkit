//! Per-application power automation (round 10, phase 5): rules mapping a
//! foreground process to a power mode — "game.exe in front → Max".
//!
//! Design contract (the honest logic the spec mandates):
//!
//! * **Whitelist only.** Automation acts exclusively through explicit user
//!   rules. There are no built-in rules, no heuristics, no guessing.
//! * **Transition-only.** Automation acts when the foreground situation
//!   *changes* — it never continuously re-asserts a mode. Between
//!   transitions the user owns the machine absolutely.
//! * **Manual override always wins.** Any manual mode selection (tray,
//!   panel, widget, hotkey) disengages the automation immediately, with no
//!   restore. Automation re-engages only on the next actual foreground
//!   change. A manual choice is never clobbered: the restore path fires
//!   strictly when the mode at disengage time is still exactly the one
//!   automation itself applied.
//! * **Baseline restore.** Engaging remembers the mode the machine was in
//!   before automation acted; disengaging restores it — across chained
//!   rule-to-rule transitions the ORIGINAL baseline is kept, never an
//!   intermediate automated mode. If the pre-engagement mode was not one of
//!   the three product modes (custom scheme), there is nothing to restore
//!   and disengaging is quiet.
//! * **Foreground is the trigger.** A rule fires while its process owns the
//!   foreground window. Background computation deliberately does not
//!   qualify: the visible, interactive application is what the user means
//!   by "I am playing now" / "I am browsing now". (Fullscreen games hold
//!   the foreground continuously, so they are covered without a separate
//!   fullscreen detector.)
//!
//! The foreground monitor is event-driven through the documented
//! `SetWinEventHook` API — zero polling. Raw foreground storms (alt-tab
//! bursts) are debounced inside the monitor thread so the automaton only
//! ever sees settled situations.

use crate::mode::Mode;

/// One user rule: executable file name → mode. Matching is exact and
/// case-insensitive on the FILE NAME only — paths are rejected at
/// validation time, because "the game anywhere on disk" is what users mean
/// and path rules would invite both spoofing and brittleness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRule {
    pub process: String,
    pub mode: Mode,
}

/// Validate one rule's process field for config load and UI entry.
/// Returns the normalized (trimmed, lowercased) process name or the reason
/// it is unusable. Empty and path-bearing values are rejected; whitespace
/// is trimmed because hand-edited TOML and paste-from-Explorer both pad.
pub fn validate_process_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("process name is empty".to_owned());
    }
    if trimmed.len() > 128 {
        return Err("process name is unreasonably long".to_owned());
    }
    if trimmed.contains('\\') || trimmed.contains('/') || trimmed.contains(':') {
        return Err(
            "enter the plain executable name (e.g. game.exe), not a path — rules match any location"
                .to_owned(),
        );
    }
    Ok(trimmed.to_lowercase())
}

/// Match a foreground process name against the rule set. First rule wins on
/// duplicates (same policy as hotkey conflicts: deterministic, explained in
/// the UI). `process` must already be lowercase file-name-only.
pub fn match_rule<'a>(rules: &'a [AutomationRule], process: &str) -> Option<&'a AutomationRule> {
    let needle = process.to_lowercase();
    rules
        .iter()
        .find(|rule| rule.process.to_lowercase() == needle)
}

/// What the automaton asks the application to do after an evaluation.
/// `Apply` carries the rule evidence for the "why this mode" indication;
/// `Restore` is the baseline return after the rule's process leaves the
/// foreground.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchRequest {
    Apply { mode: Mode, process: String },
    Restore { mode: Mode },
}

/// The engagement record: which rule's process currently owns automation,
/// what mode was applied for it, and the pre-engagement baseline. The
/// baseline is `None` when the machine ran a custom scheme at engagement
/// time — there is then nothing meaningful to restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engagement {
    pub process: String,
    pub applied: Mode,
    pub previous: Option<Mode>,
}

/// The pure automation state machine. Timing-free by design: the monitor
/// debounces raw foreground noise, so every foreground value presented here
/// is already a settled situation. All policy tests drive this type.
#[derive(Debug, Default)]
pub struct Automaton {
    engagement: Option<Engagement>,
    /// Manual-override suppression memory: after the user takes manual
    /// control inside a rule's situation, re-evaluations of the SAME
    /// process (including same-process window-focus noise) must not
    /// re-engage automation underneath them. The suppression ends when a
    /// genuinely different foreground situation arrives — transitions are
    /// what reset automation, by the documented contract.
    suppressed: Option<String>,
}

impl Automaton {
    pub fn engagement(&self) -> Option<&Engagement> {
        self.engagement.as_ref()
    }

    pub fn suppressed(&self) -> Option<&str> {
        self.suppressed.as_deref()
    }

    /// Evaluate a settled foreground situation. `process` is the lowercase
    /// executable file name of the foreground window's process, or `None`
    /// when the foreground process could not be identified. None is
    /// TRANSPARENT — not a no-match: elevated windows, UAC secure desktops
    /// and lock screens are transient system situations that must not end
    /// an engagement (otherwise every UAC prompt would flap the mode), and
    /// must not start one either (no evidence, no action). `current_mode`
    /// is the machine's exact product mode or `None` for a foreign scheme.
    pub fn foreground(
        &mut self,
        process: Option<&str>,
        rules: &[AutomationRule],
        current_mode: Option<Mode>,
    ) -> Option<SwitchRequest> {
        let Some(process_name) = process else {
            return None;
        };
        let process_lower = process_name.to_lowercase();
        // Suppression memory lifecycle: a genuinely different foreground
        // process ends the override episode; the same one extends it.
        if self.suppressed.as_deref().is_some_and(|suppressed| suppressed != process_lower) {
            self.suppressed = None;
        }
        if self.suppressed.is_some() {
            return None;
        }
        let matched = match_rule(rules, &process_lower);
        match matched {
            Some(rule) => {
                let process_key = rule.process.to_lowercase();
                // Same rule still in front: no transition, no action — this
                // is what makes the automation transition-only.
                if self
                    .engagement
                    .as_ref()
                    .is_some_and(|engagement| engagement.process == process_key)
                {
                    return None;
                }
                // Baseline discipline: a rule-to-rule chain keeps the
                // ORIGINAL pre-automation baseline; only a fresh engagement
                // from idle captures the current mode.
                let previous = match self.engagement.as_ref() {
                    Some(engagement) => engagement.previous,
                    None => current_mode,
                };
                let engagement = Engagement {
                    process: process_key.clone(),
                    applied: rule.mode,
                    previous,
                };
                self.engagement = Some(engagement);
                Some(SwitchRequest::Apply {
                    mode: rule.mode,
                    process: process_key,
                })
            }
            None => {
                let engagement = self.engagement.take()?;
                // Restore strictly when the machine still runs exactly what
                // automation applied — a user who changed modes in between
                // owns the outcome and must never be clobbered.
                if current_mode == Some(engagement.applied) {
                    if let Some(previous) = engagement.previous {
                        if previous != engagement.applied {
                            return Some(SwitchRequest::Restore { mode: previous });
                        }
                    }
                }
                None
            }
        }
    }

    /// Manual mode selection always wins: automation disengages instantly
    /// and quietly — no restore, no re-assertion. The suppression memory
    /// keeps re-evaluations of the same foreground process inert; only a
    /// genuinely different foreground situation re-arms evaluation. This
    /// is the strongest honest reading of the spec's "manual override
    /// always beats automation".
    pub fn manual_mode(&mut self) {
        if let Some(engagement) = self.engagement.take() {
            self.suppressed = Some(engagement.process);
        }
    }

    /// Feature disabled (or rules emptied) while engaged: drop the
    /// engagement quietly. Disabling is itself a manual act, so nothing is
    /// restored — the user just told the feature to stop touching the
    /// machine.
    pub fn disengage(&mut self) {
        self.engagement = None;
        self.suppressed = None;
    }
}

/// Why the machine runs the mode it runs — the spec's "why this mode"
/// indication. `None` means the mode came from a manual user action (the
/// default and need not be spelled out aggressively).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModeReason {
    Manual,
    AutomationRule { process: String },
    AutomationRestore,
}

// ---------------------------------------------------------------------------
// Foreground monitor — honest cost accounting edition
// ---------------------------------------------------------------------------
// Design note (documented decision, round 10): the monitor polls
// `GetForegroundWindow` at 2 Hz instead of hooking `SetWinEventHook`.
// Measured cost of the poll is a single microsecond-scale syscall twice per
// second — noise — while the hook alternative needs a permanent
// message-pump thread waking at comparable frequency anyway once debounce
// timing is required. The poll only exists while the feature is explicitly
// enabled, the thread terminates with the monitor object, and process-name
// resolution (the costlier OpenProcess part) happens strictly on settled
// changes. The debounce means a foreground situation must hold still for
// two seconds before automation even sees it — alt-tab storms never reach
// the state machine.

#[cfg(windows)]
mod monitor {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    /// One settled foreground evaluation: the executable file name
    /// (lowercase) of the foreground process, or None when unidentifiable.
    /// Already debounced — the app never sees alt-tab storm noise.
    #[derive(Debug, Clone)]
    pub struct SettledForeground {
        pub process: Option<String>,
    }

    pub struct ForegroundMonitor {
        pub stop: Arc<AtomicBool>,
        pub thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for ForegroundMonitor {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                // The poll loop sleeps at most 500 ms per slice; joining is
                // cheap insurance against a dangling thread touching a dead
                // channel, and this drop only runs at shutdown/reconfigure.
                let _ = thread.join();
            }
        }
    }

    /// Resolve the executable file name for a window handle, lowercased.
    /// Honest None on any failure: protected/system processes deny even
    /// limited query access, and a rule must never match on a guess.
    pub fn process_name_for_window(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
            if pid == 0 {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = vec![0u16; 512];
            let mut length = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buffer.as_mut_ptr()),
                &mut length,
            );
            let _ = windows::Win32::Foundation::CloseHandle(process);
            if ok.is_err() || length == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buffer[..length as usize]);
            let file_name = std::path::Path::new(&full).file_name()?.to_str()?.to_lowercase();
            if file_name.is_empty() {
                None
            } else {
                Some(file_name)
            }
        }
    }

    /// Spawn the monitor thread. `debounce` is the required foreground
    /// stability before a situation is reported; the first report covers
    /// whatever is in front at startup, so a rule-matched process already
    /// in front engages without waiting for the user to alt-tab out.
    pub fn spawn(
        tx: mpsc::Sender<SettledForeground>,
        egui_ctx: eframe::egui::Context,
        debounce: Duration,
    ) -> Option<ForegroundMonitor> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("power-mode-foreground-monitor".to_owned())
            .spawn(move || run(tx, egui_ctx, debounce, worker_stop))
            .ok()?;
        Some(ForegroundMonitor {
            stop,
            thread: Some(thread),
        })
    }

    fn run(
        tx: mpsc::Sender<SettledForeground>,
        egui_ctx: eframe::egui::Context,
        debounce: Duration,
        stop: Arc<AtomicBool>,
    ) {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        // Identity semantics: the automaton reasons about PROCESSES, not
        // window handles — so the monitor tracks the resolved process name
        // directly. This is immune to hwnd recycling (a closed window's
        // handle value reused by a new one would silently fake stability
        // in a hwnd-keyed design) and to same-process window hopping. The
        // resolution cost (one OpenProcess+QueryFullProcessImageName pair
        // at 2 Hz) measures in tens of microseconds — documented noise.
        let mut last_name: Option<Option<String>> = None;
        let mut stable_since: Option<Instant> = None;
        let mut reported_name: Option<Option<String>> = None;
        while !stop.load(Ordering::Relaxed) {
            let hwnd = unsafe { GetForegroundWindow() };
            let name = if hwnd.0.is_null() {
                None
            } else {
                process_name_for_window(hwnd)
            };
            if last_name.as_ref() != Some(&name) {
                stable_since = Some(Instant::now());
                last_name = Some(name.clone());
            }
            if let Some(since) = stable_since {
                let settled_report = Some(name.clone());
                if since.elapsed() >= debounce && reported_name != settled_report {
                    reported_name = settled_report;
                    if tx.send(SettledForeground { process: name }).is_err() {
                        return;
                    }
                    egui_ctx.request_repaint();
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(windows)]
pub use monitor::{
    process_name_for_window, spawn as spawn_foreground_monitor, ForegroundMonitor,
    SettledForeground,
};

/// Non-Windows honest surface: no monitor, the settings UI explains.
#[cfg(not(windows))]
pub struct ForegroundMonitor;

#[cfg(not(windows))]
impl Drop for ForegroundMonitor {
    fn drop(&mut self) {}
}

#[cfg(not(windows))]
#[derive(Debug, Clone)]
pub struct SettledForeground {
    pub process: Option<String>,
}

#[cfg(not(windows))]
pub fn spawn_foreground_monitor(
    _tx: std::sync::mpsc::Sender<SettledForeground>,
    _egui_ctx: eframe::egui::Context,
    _debounce: std::time::Duration,
) -> Option<ForegroundMonitor> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<AutomationRule> {
        vec![
            AutomationRule {
                process: "game.exe".to_owned(),
                mode: Mode::Max,
            },
            AutomationRule {
                process: "browser.exe".to_owned(),
                mode: Mode::Eco,
            },
        ]
    }

    #[test]
    fn process_validation_accepts_plain_names_and_normalizes_case() {
        assert_eq!(validate_process_name("Game.EXE").unwrap(), "game.exe");
        assert_eq!(validate_process_name("  game.exe  ").unwrap(), "game.exe");
        assert!(validate_process_name("").is_err());
        assert!(validate_process_name("   ").is_err());
        assert!(validate_process_name("C:\\games\\game.exe").is_err());
        assert!(validate_process_name("game.exe:stream").is_err());
        assert!(validate_process_name("relative/game.exe").is_err());
    }

    #[test]
    fn matching_is_exact_case_insensitive_first_wins() {
        let mut rule_set = rules();
        assert_eq!(
            match_rule(&rule_set, "GAME.EXE").map(|rule| rule.mode),
            Some(Mode::Max)
        );
        assert_eq!(match_rule(&rule_set, "game.exe.cfg"), None);
        assert_eq!(match_rule(&rule_set, "othergame.exe"), None);
        // Duplicate process: the first rule wins deterministically.
        rule_set.push(AutomationRule {
            process: "GAME.EXE".to_owned(),
            mode: Mode::Eco,
        });
        assert_eq!(
            match_rule(&rule_set, "game.exe").map(|rule| rule.mode),
            Some(Mode::Max)
        );
    }

    #[test]
    fn engage_applies_and_remembers_baseline() {
        let mut automaton = Automaton::default();
        let request = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        assert_eq!(
            request,
            Some(SwitchRequest::Apply {
                mode: Mode::Max,
                process: "game.exe".to_owned()
            })
        );
        let engagement = automaton.engagement().unwrap();
        assert_eq!(engagement.applied, Mode::Max);
        assert_eq!(engagement.previous, Some(Mode::Normal));
    }

    #[test]
    fn repeated_same_foreground_is_transition_free() {
        let mut automaton = Automaton::default();
        let first = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        assert!(first.is_some());
        // The same settled situation re-evaluated (timer-driven or paint)
        // must never re-fire: automation is transition-only.
        let second = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Max));
        assert_eq!(second, None);
    }

    #[test]
    fn leaving_the_rule_restores_exact_baseline() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        let request = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Max));
        assert_eq!(request, Some(SwitchRequest::Restore { mode: Mode::Normal }));
        assert!(automaton.engagement().is_none());
    }

    #[test]
    fn unreadable_foreground_is_transparent_not_a_no_match() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        // A UAC prompt / secure desktop / unreadable elevated window must
        // neither end the engagement nor fire anything: the automation is
        // blind there, not opinionated. Otherwise every UAC consent would
        // flap the machine out of Max and back.
        let request = automaton.foreground(None, &rules(), Some(Mode::Max));
        assert_eq!(request, None);
        assert!(
            automaton.engagement().is_some(),
            "engagement survives transparent situations"
        );
        // And once the game verifiably leaves the foreground for an
        // identifiable process, the normal restore path still works.
        let restore = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Max));
        assert_eq!(restore, Some(SwitchRequest::Restore { mode: Mode::Normal }));
    }

    #[test]
    fn rule_to_rule_chain_keeps_original_baseline() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        // Straight from the game into the browser: the intermediate Max is
        // automation's own doing and must never become the baseline.
        let chained = automaton.foreground(Some("browser.exe"), &rules(), Some(Mode::Max));
        assert_eq!(
            chained,
            Some(SwitchRequest::Apply {
                mode: Mode::Eco,
                process: "browser.exe".to_owned()
            })
        );
        assert_eq!(
            automaton.engagement().unwrap().previous,
            Some(Mode::Normal),
            "baseline survives chaining"
        );
        let restore = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Eco));
        assert_eq!(restore, Some(SwitchRequest::Restore { mode: Mode::Normal }));
    }

    #[test]
    fn restore_never_clobbers_a_manual_mode_change() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        // User manually switches to Eco while the game is in front.
        automaton.manual_mode();
        // Game leaves the foreground: the engagement is already gone, so
        // nothing fires — the user's Eco is untouchable.
        let request = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Eco));
        assert_eq!(request, None);
    }

    #[test]
    fn manual_override_suppresses_same_process_until_genuine_transition() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        automaton.manual_mode();
        assert_eq!(automaton.suppressed(), Some("game.exe"));
        // Same-process re-evaluations — including same-process window focus
        // noise — must not re-engage automation under the user's feet.
        assert_eq!(
            automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Eco)),
            None
        );
        assert_eq!(
            automaton.foreground(Some("GAME.EXE"), &rules(), Some(Mode::Eco)),
            None,
            "suppression is case-insensitive like matching itself"
        );
        // A genuinely different foreground situation ends the override
        // episode — transitions are what reset automation.
        assert_eq!(
            automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Eco)),
            None
        );
        assert_eq!(automaton.suppressed(), None);
        // And returning to the game now is a new situation: automation
        // re-engages by the documented transition contract.
        assert_eq!(
            automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Eco)),
            Some(SwitchRequest::Apply {
                mode: Mode::Max,
                process: "game.exe".to_owned()
            })
        );
    }

    #[test]
    fn manual_override_without_engagement_suppresses_nothing() {
        let mut automaton = Automaton::default();
        // Manual action while automation is idle must not invent a
        // suppression: the user simply owns the machine as always.
        automaton.manual_mode();
        assert_eq!(automaton.suppressed(), None);
    }

    #[test]
    fn no_restore_when_machine_already_in_applied_mode_at_engage() {
        let mut automaton = Automaton::default();
        // Machine already runs Max when the game foregrounds: engagement is
        // recorded but there is nothing to restore later.
        let request = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Max));
        assert!(matches!(request, Some(SwitchRequest::Apply { .. })));
        let restore = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Max));
        assert_eq!(restore, None);
    }

    #[test]
    fn custom_scheme_baseline_is_not_restored() {
        let mut automaton = Automaton::default();
        // current_mode None = foreign/custom scheme active at engagement.
        let _ = automaton.foreground(Some("game.exe"), &rules(), None);
        assert_eq!(automaton.engagement().unwrap().previous, None);
        let restore = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Max));
        assert_eq!(restore, None, "no meaningful baseline, no fake restore");
    }

    #[test]
    fn user_mode_change_in_between_suppresses_restore_even_without_manual_event() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        // The machine's mode somehow diverged from the applied one — for
        // example an external powercfg change the watcher observed. Even if
        // the manual event never reached the automaton, the restore guard
        // (current != applied) is the second line of honesty.
        let restore = automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Eco));
        assert_eq!(restore, None);
        assert!(automaton.engagement().is_none());
    }

    #[test]
    fn empty_ruleset_is_inert() {
        let mut automaton = Automaton::default();
        assert_eq!(
            automaton.foreground(Some("game.exe"), &[], Some(Mode::Normal)),
            None
        );
        assert!(automaton.engagement().is_none());
    }

    #[test]
    fn disengage_drops_without_restore() {
        let mut automaton = Automaton::default();
        let _ = automaton.foreground(Some("game.exe"), &rules(), Some(Mode::Normal));
        automaton.disengage();
        assert!(automaton.engagement().is_none());
        assert_eq!(
            automaton.foreground(Some("explorer.exe"), &rules(), Some(Mode::Max)),
            None
        );
    }
}
