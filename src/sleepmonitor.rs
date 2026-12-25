//! Hidden-window power-broadcast monitor used by the sleep/battery guardian.
//!
//! Two responsibilities share this thread, deliberately in strict order:
//!
//! 1. precise measurement — append durable journal endpoints on suspend and
//!    resume, independent of any later escalation outcome;
//! 2. auto-hibernate escalation — synchronously arm a process-local wake timer
//!    inside `PBT_APMSUSPEND`, cancel it on early resume, and make the
//!    post-resume decision in a short-lived worker after a user-presence and
//!    event-log grace window.
//!
//! Architectural constraint measured on the validation machine: unlike the
//! lid monitor, suspend/resume broadcasts do **not** reach a message-only
//! (`HWND_MESSAGE`) window. This module therefore creates a zero-size hidden
//! top-level window. It never appears, owns no taskbar entry, and handles only
//! power broadcasts.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

/// UI-visible monitor notification. Decision actions/reasons are stable
/// machine-facing keys; translation belongs to the UI layer.
#[derive(Debug, Clone)]
pub enum SleepMonitorEvent {
    SuspendRecorded {
        session_id: String,
        observed_unix_ms: i64,
    },
    ResumeRecorded {
        session_id: String,
        observed_unix_ms: i64,
        automatic: bool,
    },
    GuardianDecision {
        session_id: String,
        action: String,
        reason: String,
    },
    Warning(String),
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use crate::config::Config;
    use crate::logging::log_line;
    use crate::sleepguardian::{
        decide_escalation, matching_power_event, previous_power_state, wake_evidence,
        EscalationDecision, EscalationInput, GuardianThresholds, HibernateReason,
        NoActionReason, PreviousPowerState, WakeEvidence,
    };
    use crate::sleepjournal::{append_record_to_path, BatteryEndpoint, SleepJournalRecord};
    use crate::sysmon;

    const WM_POWERBROADCAST: u32 = 0x0218;
    const WM_DESTROY: u32 = 0x0002;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMECRITICAL: usize = 0x0006;
    const PBT_APMRESUMESUSPEND: usize = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

    /// Power-Troubleshooter events measured on this machine commit about one
    /// to two seconds after the resume broadcast. Eight seconds leaves ample
    /// margin while staying far below the typical ~120 s unattended re-sleep
    /// timeout that starts after an automatic wake.
    const ESCALATION_GRACE_MS: u64 = 8_000;
    /// Keyboard/mouse input shortly before the resume broadcast is the input
    /// that physically woke the machine. Hibernate resume can take several
    /// seconds in firmware/loader code, so the backward window is wider than
    /// the userspace grace window.
    const USER_INPUT_WINDOW_MS: u32 = 30_000;
    /// If a guardian hibernation request does not reach its suspend broadcast
    /// (for example because the call fails before broadcasting), suppression
    /// must expire rather than disabling escalation for every later sleep.
    const GUARDIAN_HIBERNATE_ARM_SUPPRESS_MS: i64 = 60_000;
    /// Private top-level-window message used to refresh hibernation usability
    /// after a hibernation remediation. The probe runs while the machine is
    /// awake, keeping the suspend-broadcast critical path small.
    const WM_APP: u32 = 0x8000;
    const WM_POWERMODE_REPROBE_HIBERNATE: u32 = WM_APP + 0x51;

    type HANDLE = *mut c_void;
    type HWND = HANDLE;
    type HINSTANCE = HANDLE;
    type HMENU = HANDLE;
    type HICON = HANDLE;
    type HCURSOR = HANDLE;
    type HBRUSH = HANDLE;
    type LPCWSTR = *const u16;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[repr(C)]
    struct WNDCLASSW {
        style: u32,
        lpfn_wnd_proc: Option<
            unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        >,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: HCURSOR,
        hbr_background: HBRUSH,
        lpsz_menu_name: LPCWSTR,
        lpsz_class_name: LPCWSTR,
    }

    #[repr(C)]
    struct LASTINPUTINFO {
        cb_size: u32,
        dw_time: u32,
    }

    // The lid monitor declares the same three message-pump imports using its
    // private ABI-equivalent message type. Centralizing all legacy user32 FFI
    // would touch unrelated round-7 code, so keep this module's documented
    // signatures local and explicitly suppress the nominal-type clash.
    #[allow(clashing_extern_declarations)]
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WNDCLASSW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: LPCWSTR,
            window_name: LPCWSTR,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: HWND,
            menu: HMENU,
            instance: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        fn DestroyWindow(hwnd: HWND) -> i32;
        fn GetModuleHandleW(module_name: LPCWSTR) -> HINSTANCE;
        fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
        fn GetMessageW(msg: *mut MSG, hwnd: HWND, filter_min: u32, filter_max: u32) -> i32;
        fn TranslateMessage(msg: *const MSG) -> i32;
        fn DispatchMessageW(msg: *const MSG) -> LRESULT;
        fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> i32;
        fn PostQuitMessage(exit_code: i32);
        fn GetLastInputInfo(info: *mut LASTINPUTINFO) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateWaitableTimerW(
            attrs: *const c_void,
            manual_reset: i32,
            name: LPCWSTR,
        ) -> HANDLE;
        fn SetWaitableTimer(
            timer: HANDLE,
            due_time: *const i64,
            period: i32,
            completion_routine: *const c_void,
            completion_arg: *const c_void,
            resume: i32,
        ) -> i32;
        fn CancelWaitableTimer(timer: HANDLE) -> i32;
        fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
        fn CloseHandle(handle: HANDLE) -> i32;
        fn GetLastError() -> u32;
        fn GetTickCount() -> u32;
    }

    static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);
    static MONITOR_HWND: AtomicUsize = AtomicUsize::new(0);
    static REPROBE_HIBERNATE_REQUESTED: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, Default)]
    struct GuardianShared {
        /// Incremented on every suspend broadcast. A worker whose generation
        /// no longer matches knows another power transition has started and
        /// must abandon its decision.
        generation: u64,
        /// Set when PBT_APMRESUMESUSPEND marks a user-initiated resume.
        user_present: bool,
        /// Generation for which the process-local wake timer was last armed.
        armed_generation: Option<u64>,
        /// Generation whose timer the waiter thread verifiably observed as
        /// signaled. This is direct evidence independent of the event log.
        signaled_generation: Option<u64>,
        /// Guardian-initiated hibernation must not arm another escalation
        /// timer in its own suspend broadcast. The deadline prevents a failed
        /// pre-broadcast call from suppressing all future sleeps forever.
        suppress_arm_until_unix_ms: Option<i64>,
    }

    fn shared_lock(shared: &Arc<Mutex<GuardianShared>>) -> MutexGuard<'_, GuardianShared> {
        shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    struct LiveSleepSession {
        session_id: String,
        enter_unix_ms: i64,
        generation: u64,
        armed_due_unix_ms: Option<i64>,
        threshold_minutes: Option<u32>,
    }

    struct MonitorRuntime {
        journal_path: PathBuf,
        config_path: PathBuf,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
        current_session: Option<LiveSleepSession>,
        wake_timer: HANDLE,
        shared: Arc<Mutex<GuardianShared>>,
        hibernate_usable: bool,
        exe_file_name: String,
    }

    impl MonitorRuntime {
        fn notify(&self, event: SleepMonitorEvent) {
            let _ = self.tx.send(event);
            self.egui_ctx.request_repaint();
        }

        fn warn(&self, message: String) {
            log_line(&format!("sleepmonitor warning: {message}"));
            self.notify(SleepMonitorEvent::Warning(message));
        }

        fn append(&self, record: SleepJournalRecord, context: &'static str) {
            if let Err(err) = append_record_to_path(&self.journal_path, &record) {
                self.warn(format!("{context} journal append failed: {err}"));
            }
        }
    }

    fn refresh_hibernate_usability(runtime: &mut MonitorRuntime) {
        let capabilities = crate::sleepcap::probe();
        let usable = capabilities.hibernate_usable();
        if runtime.hibernate_usable != usable {
            log_line(&format!(
                "sleep guardian hibernation usability changed {} -> {}; blockers={:?}",
                runtime.hibernate_usable,
                usable,
                capabilities.auto_hibernate_blockers()
            ));
        } else {
            log_line(&format!(
                "sleep guardian hibernation usability reprobed: {usable}; blockers={:?}",
                capabilities.auto_hibernate_blockers()
            ));
        }
        runtime.hibernate_usable = usable;
    }

    fn take_hibernate_reprobe_request() -> bool {
        REPROBE_HIBERNATE_REQUESTED.swap(false, Ordering::SeqCst)
    }

    /// Ask the monitor thread to reprobe hibernation support while awake. The
    /// request is coalesced; if posting fails because the window is not ready
    /// or already gone, the flag remains pending and is consumed at the next
    /// power broadcast instead of silently losing the state change.
    pub(super) fn request_hibernate_capability_reprobe_inner() {
        REPROBE_HIBERNATE_REQUESTED.store(true, Ordering::SeqCst);
        let hwnd = MONITOR_HWND.load(Ordering::SeqCst) as HWND;
        if !hwnd.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_POWERMODE_REPROBE_HIBERNATE, 0, 0);
            }
        }
    }

    thread_local! {
        static RUNTIME: RefCell<Option<MonitorRuntime>> = const { RefCell::new(None) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn unix_time_ms() -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_millis() as i64,
            Err(_) => 0,
        }
    }

    fn endpoint_from_live_battery() -> Option<BatteryEndpoint> {
        let battery = sysmon::read_battery()?;
        BatteryEndpoint::from_status(&battery)
    }

    fn live_on_ac() -> bool {
        sysmon::read_battery().map(|battery| battery.on_ac).unwrap_or(true)
    }

    /// Read the guardian policy directly from the persisted config at the
    /// power transition. This avoids stale in-memory snapshots and costs only
    /// a small file read at an already disruptive transition. Malformed config
    /// fails safe to disabled escalation rather than inventing a threshold.
    fn load_guardian_thresholds(config_path: &std::path::Path) -> GuardianThresholds {
        match std::fs::read_to_string(config_path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(config) => GuardianThresholds {
                    ac_minutes: config.hibernate_after_sleep_minutes_ac,
                    dc_minutes: config.hibernate_after_sleep_minutes_dc,
                },
                Err(err) => {
                    log_line(&format!(
                        "sleep guardian config parse failed; escalation disabled for this transition: {err}"
                    ));
                    GuardianThresholds {
                        ac_minutes: 0,
                        dc_minutes: 0,
                    }
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let default = Config::default();
                GuardianThresholds {
                    ac_minutes: default.hibernate_after_sleep_minutes_ac,
                    dc_minutes: default.hibernate_after_sleep_minutes_dc,
                }
            }
            Err(err) => {
                log_line(&format!(
                    "sleep guardian config read failed from {}: {err}; escalation disabled for this transition",
                    config_path.display()
                ));
                GuardianThresholds {
                    ac_minutes: 0,
                    dc_minutes: 0,
                }
            }
        }
    }

    fn filetime_at_unix_ms(unix_ms: i64) -> i64 {
        // Unix epoch -> Windows FILETIME epoch is 11644473600 seconds. Use
        // Euclidean division so even synthetic negative values remain exact.
        let seconds = unix_ms.div_euclid(1_000);
        let millis = unix_ms.rem_euclid(1_000);
        (seconds + 11_644_473_600) * 10_000_000 + millis * 10_000
    }

    fn arm_wake_timer(runtime: &MonitorRuntime, due_unix_ms: i64) -> Result<(), String> {
        if runtime.wake_timer.is_null() {
            return Err("waitable timer handle is unavailable".to_owned());
        }
        let due = filetime_at_unix_ms(due_unix_ms);
        let ok = unsafe {
            SetWaitableTimer(
                runtime.wake_timer,
                &due,
                0,
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if ok == 0 {
            let error = unsafe { GetLastError() };
            Err(format!(
                "SetWaitableTimer failed with error {error} (0x{error:08x})"
            ))
        } else {
            Ok(())
        }
    }

    fn cancel_wake_timer(timer: HANDLE) {
        if !timer.is_null() {
            unsafe {
                CancelWaitableTimer(timer);
            }
        }
    }

    /// Dedicated waiter for the auto-reset timer. The wake itself does not
    /// depend on this thread being scheduled, but observing the signaled object
    /// gives the decision worker direct evidence even when event-log ingestion
    /// is delayed or unavailable.
    fn timer_waiter(timer_addr: usize, shared: Arc<Mutex<GuardianShared>>) {
        const WAIT_OBJECT_0: u32 = 0;
        const WAIT_FAILED: u32 = 0xffff_ffff;
        const INFINITE: u32 = 0xffff_ffff;
        let timer = timer_addr as HANDLE;
        loop {
            let result = unsafe { WaitForSingleObject(timer, INFINITE) };
            if result == WAIT_OBJECT_0 {
                let mut state = shared_lock(&shared);
                if let Some(generation) = state.armed_generation {
                    state.signaled_generation = Some(generation);
                }
            } else if result == WAIT_FAILED {
                log_line("sleep guardian timer waiter stopped after WaitForSingleObject failure");
                break;
            }
        }
    }

    fn mark_user_resume(runtime: &MonitorRuntime) {
        shared_lock(&runtime.shared).user_present = true;
    }

    fn handle_suspend(runtime: &mut MonitorRuntime) {
        let now = unix_time_ms();
        let ordinal = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
        let session_id = format!(
            "live-{}-{now}-{ordinal}",
            std::process::id()
        );

        let (generation, suppress_arm) = {
            let mut shared = shared_lock(&runtime.shared);
            shared.generation = shared.generation.wrapping_add(1);
            shared.user_present = false;
            shared.armed_generation = None;
            let generation = shared.generation;
            let suppress = shared
                .suppress_arm_until_unix_ms
                .is_some_and(|until| now <= until);
            if suppress {
                shared.suppress_arm_until_unix_ms = None;
            }
            (generation, suppress)
        };

        let endpoint = endpoint_from_live_battery();
        let on_ac = endpoint.map(|battery| battery.on_ac).unwrap_or_else(live_on_ac);
        let thresholds = load_guardian_thresholds(&runtime.config_path);
        let threshold_minutes = thresholds.minutes_for(on_ac);
        let mut armed_due_unix_ms = None;

        if suppress_arm {
            log_line("sleep guardian hibernate transition detected; escalation timer intentionally not armed");
        } else if let Some(minutes) = threshold_minutes {
            if runtime.hibernate_usable {
                // Saturating arithmetic protects a hand-edited enormous value;
                // the wake deadline is represented in signed milliseconds.
                let due = now.saturating_add(i64::from(minutes).saturating_mul(60_000));
                match arm_wake_timer(runtime, due) {
                    Ok(()) => {
                        armed_due_unix_ms = Some(due);
                        shared_lock(&runtime.shared).armed_generation = Some(generation);
                        log_line(&format!(
                            "sleep guardian wake timer armed for unix_ms={due} threshold={minutes}m on_ac={on_ac}"
                        ));
                    }
                    Err(err) => runtime.warn(format!("wake timer arm failed: {err}")),
                }
            } else {
                log_line("sleep guardian threshold configured but hibernation is not currently usable; timer not armed");
            }
        }

        // Measurement is independent of escalation and intentionally happens
        // after the timer arm: if suspend is very fast, the wake/deadline
        // mechanism must already exist. The append itself is still synchronous
        // and durable before the handler returns.
        let record = SleepJournalRecord::sleep_enter(session_id.clone(), now, endpoint);
        runtime.append(record, "suspend-entry");
        runtime.current_session = Some(LiveSleepSession {
            session_id: session_id.clone(),
            enter_unix_ms: now,
            generation,
            armed_due_unix_ms,
            threshold_minutes,
        });
        runtime.notify(SleepMonitorEvent::SuspendRecorded {
            session_id,
            observed_unix_ms: now,
        });
    }

    struct EscalationJob {
        session_id: String,
        enter_unix_ms: i64,
        resume_unix_ms: i64,
        resume_tick: u32,
        generation: u64,
        armed_due_unix_ms: i64,
        threshold_minutes: Option<u32>,
        journal_path: PathBuf,
        config_path: PathBuf,
        shared: Arc<Mutex<GuardianShared>>,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
        hibernate_usable: bool,
        exe_file_name: String,
    }

    fn worker_notify(job: &EscalationJob, event: SleepMonitorEvent) {
        let _ = job.tx.send(event);
        job.egui_ctx.request_repaint();
    }

    fn worker_warn(job: &EscalationJob, message: String) {
        log_line(&format!("sleep guardian warning: {message}"));
        worker_notify(job, SleepMonitorEvent::Warning(message));
    }

    fn user_input_near_resume(resume_tick: u32) -> bool {
        let mut info = LASTINPUTINFO {
            cb_size: size_of::<LASTINPUTINFO>() as u32,
            dw_time: 0,
        };
        if unsafe { GetLastInputInfo(&mut info) } == 0 {
            return false;
        }
        let now_tick = unsafe { GetTickCount() };
        // wrapping_sub is the correct unsigned tick arithmetic across the
        // 49-day wrap. The first clause catches input that caused the wake;
        // the second catches input during the post-resume grace window.
        resume_tick.wrapping_sub(info.dw_time) <= USER_INPUT_WINDOW_MS
            || now_tick.wrapping_sub(info.dw_time) <= ESCALATION_GRACE_MS as u32 + 1_000
    }

    fn decision_strings(decision: EscalationDecision) -> (&'static str, &'static str) {
        match decision {
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended) => {
                ("hibernate_requested", "deadline_elapsed_unattended")
            }
            EscalationDecision::Hibernate(HibernateReason::PreserveHibernateIntent) => {
                ("rehibernate_requested", "preserve_hibernate_intent")
            }
            EscalationDecision::NoAction(NoActionReason::DisabledAtSuspend) => {
                ("no_action", "disabled_at_suspend")
            }
            EscalationDecision::NoAction(NoActionReason::HibernateUnavailable) => {
                ("no_action", "hibernate_unavailable")
            }
            EscalationDecision::NoAction(NoActionReason::NotAutomaticResume) => {
                ("no_action", "not_automatic_resume")
            }
            EscalationDecision::NoAction(NoActionReason::UserPresent) => {
                ("no_action", "user_present")
            }
            EscalationDecision::NoAction(NoActionReason::PolicyDisabledForCurrentSupply) => {
                ("no_action", "policy_disabled_for_current_supply")
            }
            EscalationDecision::NoAction(NoActionReason::DeadlineNotReached) => {
                ("no_action", "deadline_not_reached")
            }
        }
    }

    fn evidence_string(evidence: WakeEvidence) -> &'static str {
        match evidence {
            WakeEvidence::OurTimer => "our_timer",
            WakeEvidence::Other => "other",
            WakeEvidence::Unknown => "unknown",
        }
    }

    fn previous_state_string(state: PreviousPowerState) -> &'static str {
        match state {
            PreviousPowerState::Sleep => "sleep",
            PreviousPowerState::Hibernate => "hibernate",
            PreviousPowerState::Unknown => "unknown",
        }
    }

    fn append_decision(
        job: &EscalationJob,
        action: &str,
        reason: &str,
        evidence: WakeEvidence,
        previous_state: PreviousPowerState,
    ) {
        let record = SleepJournalRecord::guardian_decision(
            job.session_id.clone(),
            unix_time_ms(),
            action,
            reason,
            job.resume_unix_ms - job.enter_unix_ms,
            job.threshold_minutes,
            evidence_string(evidence),
            previous_state_string(previous_state),
        );
        if let Err(err) = append_record_to_path(&job.journal_path, &record) {
            worker_warn(job, format!("decision journal append failed: {err}"));
        }
        worker_notify(
            job,
            SleepMonitorEvent::GuardianDecision {
                session_id: job.session_id.clone(),
                action: action.to_owned(),
                reason: reason.to_owned(),
            },
        );
    }

    fn escalation_worker(job: EscalationJob) {
        std::thread::sleep(Duration::from_millis(ESCALATION_GRACE_MS));

        let (generation_matches, user_broadcast, timer_signaled) = {
            let shared = shared_lock(&job.shared);
            (
                shared.generation == job.generation,
                shared.user_present,
                shared.signaled_generation == Some(job.generation),
            )
        };
        if !generation_matches {
            log_line("sleep guardian decision abandoned because another power transition started");
            return;
        }

        let user_present = user_broadcast || user_input_near_resume(job.resume_tick);

        let events = match crate::sleepevents::read_recent_sessions(5) {
            Ok(events) => events,
            Err(err) => {
                log_line(&format!(
                    "sleep guardian event evidence unavailable: {err}"
                ));
                Vec::new()
            }
        };
        let matched = matching_power_event(&events, job.enter_unix_ms, job.resume_unix_ms);
        let mut evidence = matched
            .map(|event| wake_evidence(event, &job.exe_file_name))
            .unwrap_or(WakeEvidence::Unknown);
        if timer_signaled {
            evidence = WakeEvidence::OurTimer;
        }
        let previous_state = matched
            .map(previous_power_state)
            .unwrap_or(PreviousPowerState::Unknown);

        let thresholds = load_guardian_thresholds(&job.config_path);
        let input = EscalationInput {
            sleep_enter_unix_ms: job.enter_unix_ms,
            resume_unix_ms: job.resume_unix_ms,
            armed_due_unix_ms: Some(job.armed_due_unix_ms),
            thresholds,
            current_on_ac: live_on_ac(),
            user_present,
            automatic_resume: true,
            hibernate_usable: job.hibernate_usable,
            wake_evidence: evidence,
            previous_power_state: previous_state,
        };
        let decision = decide_escalation(input);
        let (action, reason) = decision_strings(decision);
        append_decision(&job, action, reason, evidence, previous_state);
        log_line(&format!(
            "sleep guardian decision session={} action={action} reason={reason} evidence={} previous_state={}",
            job.session_id,
            evidence_string(evidence),
            previous_state_string(previous_state)
        ));

        if !matches!(decision, EscalationDecision::Hibernate(_)) {
            return;
        }

        // Suppress re-arming in the hibernate broadcast this call is about to
        // cause. Without this one-shot suppression the validated S4 behavior
        // would create the exact sleep→wake→hibernate→wake loop the design
        // exists to prevent. The timestamp makes suppression self-healing if
        // the call fails before any suspend broadcast.
        shared_lock(&job.shared).suppress_arm_until_unix_ms =
            Some(unix_time_ms() + GUARDIAN_HIBERNATE_ARM_SUPPRESS_MS);
        match crate::sleepcontrol::hibernate_now() {
            Ok(()) => {
                log_line("sleep guardian hibernation request returned successfully");
            }
            Err(err) => {
                shared_lock(&job.shared).suppress_arm_until_unix_ms = None;
                worker_warn(&job, format!("hibernate request failed: {err}"));
                append_decision(
                    &job,
                    "hibernate_error",
                    "hibernate_call_failed",
                    evidence,
                    previous_state,
                );
            }
        }
    }

    fn spawn_escalation_worker(runtime: &MonitorRuntime, session: &LiveSleepSession, resume_unix_ms: i64) {
        let Some(due) = session.armed_due_unix_ms else {
            return;
        };
        let job = EscalationJob {
            session_id: session.session_id.clone(),
            enter_unix_ms: session.enter_unix_ms,
            resume_unix_ms,
            resume_tick: unsafe { GetTickCount() },
            generation: session.generation,
            armed_due_unix_ms: due,
            threshold_minutes: session.threshold_minutes,
            journal_path: runtime.journal_path.clone(),
            config_path: runtime.config_path.clone(),
            shared: runtime.shared.clone(),
            tx: runtime.tx.clone(),
            egui_ctx: runtime.egui_ctx.clone(),
            hibernate_usable: runtime.hibernate_usable,
            exe_file_name: runtime.exe_file_name.clone(),
        };
        if let Err(err) = std::thread::Builder::new()
            .name("sleep-guardian-decision".to_owned())
            .spawn(move || escalation_worker(job))
        {
            runtime.warn(format!("failed to spawn escalation decision worker: {err}"));
        }
    }

    fn handle_resume(runtime: &mut MonitorRuntime, automatic: bool) {
        let now = unix_time_ms();
        // Cancellation is unconditional. On manual early wake this prevents a
        // late spurious timer wake; after a timer wake the object is already
        // signaled/consumed and cancellation is harmless.
        cancel_wake_timer(runtime.wake_timer);

        let Some(session) = runtime.current_session.take() else {
            // The process may have been started after the suspend broadcast or
            // an earlier append path may have failed before state was stored.
            // Do not fabricate a paired endpoint; event-log import supplies the
            // session instead.
            return;
        };
        let record = SleepJournalRecord::sleep_exit(
            session.session_id.clone(),
            now,
            endpoint_from_live_battery(),
            Some(automatic),
        );
        runtime.append(record, "suspend-exit");
        if automatic {
            spawn_escalation_worker(runtime, &session, now);
        }
        runtime.notify(SleepMonitorEvent::ResumeRecorded {
            session_id: session.session_id,
            observed_unix_ms: now,
            automatic,
        });
    }

    fn handle_power_broadcast(runtime: &mut MonitorRuntime, wparam: WPARAM) {
        // Normally the private reprobe message is processed while the machine
        // is awake. This fallback exists only for the rare case where posting
        // failed; performing the read-only probe here is still preferable to
        // using stale hibernation capability for the transition.
        if take_hibernate_reprobe_request() {
            refresh_hibernate_usability(runtime);
        }
        match wparam {
            PBT_APMSUSPEND => handle_suspend(runtime),
            PBT_APMRESUMEAUTOMATIC => handle_resume(runtime, true),
            PBT_APMRESUMESUSPEND => {
                mark_user_resume(runtime);
                handle_resume(runtime, false);
            }
            PBT_APMRESUMECRITICAL => handle_resume(runtime, false),
            _ => {}
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_POWERBROADCAST => {
                RUNTIME.with(|slot| {
                    if let Some(runtime) = slot.borrow_mut().as_mut() {
                        handle_power_broadcast(runtime, wparam);
                    }
                });
                1
            }
            WM_POWERMODE_REPROBE_HIBERNATE => {
                RUNTIME.with(|slot| {
                    if let Some(runtime) = slot.borrow_mut().as_mut() {
                        if take_hibernate_reprobe_request() {
                            refresh_hibernate_usability(runtime);
                        }
                    }
                });
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn current_exe_file_name() -> String {
        std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "minibook-toolkit.exe".to_owned())
    }

    fn monitor_thread(
        journal_path: PathBuf,
        config_path: PathBuf,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
    ) {
        unsafe {
            let class_name = wide("MiniBookToolkitSleepBroadcastMonitor");
            let window_name = wide("minibook-toolkit sleep broadcast monitor");
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                style: 0,
                lpfn_wnd_proc: Some(window_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: std::ptr::null_mut(),
                h_cursor: std::ptr::null_mut(),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                log_line("sleepmonitor RegisterClassW failed");
                return;
            }
            // A top-level hidden window is required. HWND_MESSAGE was measured
            // not to receive suspend/resume broadcasts on the validation host.
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                log_line("sleepmonitor CreateWindowExW failed");
                return;
            }
            MONITOR_HWND.store(hwnd as usize, Ordering::SeqCst);

            // Auto-reset waitable timer, matching the validated probe shape.
            // The object dies with the process; that is a crash-safety feature,
            // not a limitation — a crashed guardian must not keep waking the
            // machine without any decision logic alive.
            let wake_timer = CreateWaitableTimerW(std::ptr::null(), 0, std::ptr::null());
            if wake_timer.is_null() {
                let error = GetLastError();
                log_line(&format!(
                    "sleep guardian CreateWaitableTimerW failed with error {error} (0x{error:08x})"
                ));
            }

            let shared = Arc::new(Mutex::new(GuardianShared::default()));
            if !wake_timer.is_null() {
                let waiter_shared = shared.clone();
                let timer_addr = wake_timer as usize;
                if let Err(err) = std::thread::Builder::new()
                    .name("sleep-guardian-timer-waiter".to_owned())
                    .spawn(move || timer_waiter(timer_addr, waiter_shared))
                {
                    log_line(&format!("failed to spawn guardian timer waiter: {err}"));
                }
            }

            // Startup probing is by definition fresher than any reprobe
            // request posted while this thread was still being constructed.
            REPROBE_HIBERNATE_REQUESTED.store(false, Ordering::SeqCst);
            let capabilities = crate::sleepcap::probe();
            let hibernate_usable = capabilities.hibernate_usable();
            if !hibernate_usable {
                log_line(&format!(
                    "sleep guardian hibernation not usable at startup; blockers={:?}",
                    capabilities.auto_hibernate_blockers()
                ));
            }

            RUNTIME.with(|slot| {
                *slot.borrow_mut() = Some(MonitorRuntime {
                    journal_path,
                    config_path,
                    tx,
                    egui_ctx,
                    current_session: None,
                    wake_timer,
                    shared,
                    hibernate_usable,
                    exe_file_name: current_exe_file_name(),
                });
            });
            log_line(&format!(
                "sleep broadcast monitor ready hwnd={hwnd:p} hibernate_usable={hibernate_usable}"
            ));

            let mut msg: MSG = zeroed();
            loop {
                let status = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if status == 0 || status == -1 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
            MONITOR_HWND.store(0, Ordering::SeqCst);
            if !wake_timer.is_null() {
                CloseHandle(wake_timer);
            }
        }
        log_line("sleep broadcast monitor exited");
    }

    pub(super) fn spawn_inner(
        journal_path: PathBuf,
        config_path: PathBuf,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
    ) {
        if let Err(err) = std::thread::Builder::new()
            .name("sleep-broadcast-monitor".to_owned())
            .spawn(move || monitor_thread(journal_path, config_path, tx, egui_ctx))
        {
            log_line(&format!("failed to spawn sleep broadcast monitor: {err}"));
        }
    }

    // Silence dead-code lint for fields retained in the standard message shape.
    #[allow(dead_code)]
    fn _message_layout_probe(msg: &MSG) -> (HWND, isize) {
        (msg.hwnd, msg.lparam)
    }

    #[allow(dead_code)]
    fn _size_probe() -> usize {
        size_of::<WNDCLASSW>()
    }

    #[cfg(test)]
    mod tests {
        use super::filetime_at_unix_ms;

        #[test]
        fn wake_timer_filetime_epoch_conversion_is_exact() {
            const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;
            assert_eq!(filetime_at_unix_ms(0), UNIX_EPOCH_FILETIME);
            assert_eq!(filetime_at_unix_ms(1), UNIX_EPOCH_FILETIME + 10_000);
            assert_eq!(filetime_at_unix_ms(1_000), UNIX_EPOCH_FILETIME + 10_000_000);
            // Euclidean arithmetic must represent one millisecond before the
            // epoch as exactly that, not as a truncation artifact.
            assert_eq!(filetime_at_unix_ms(-1), UNIX_EPOCH_FILETIME - 10_000);
        }
    }
}

/// Request an awake-time hibernation capability reprobe. Used after the
/// explicit hibernation remediation helper finishes; on non-Windows this is a
/// deliberate no-op because the guardian itself is unsupported there.
pub fn request_hibernate_capability_reprobe() {
    #[cfg(windows)]
    imp::request_hibernate_capability_reprobe_inner();
}

/// Start the monitor once per process. Cheap no-op on non-Windows targets.
pub fn spawn(
    journal_path: PathBuf,
    config_path: PathBuf,
    tx: Sender<SleepMonitorEvent>,
    egui_ctx: eframe::egui::Context,
) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }

    #[cfg(windows)]
    imp::spawn_inner(journal_path, config_path, tx, egui_ctx);

    #[cfg(not(windows))]
    {
        let _ = (journal_path, config_path, tx, egui_ctx);
    }
}
