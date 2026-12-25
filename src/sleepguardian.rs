//! Auto-hibernate escalation policy for the sleep/battery guardian.
//!
//! This module is deliberately pure and platform-neutral. The Windows monitor
//! thread supplies measured facts (suspend time, resume time, whether the user
//! returned, event-log wake ownership); this file turns those facts into one
//! auditable decision. Keeping the policy pure is what allows the loop-safety
//! rules to be tested exhaustively without putting the development machine to
//! sleep in a unit test.

use crate::sleepevents::PowerSleepEvent;

/// Per-supply escalation thresholds in minutes. Zero means "never" for that
/// supply branch, matching the user-facing configuration contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardianThresholds {
    pub ac_minutes: u32,
    pub dc_minutes: u32,
}

impl GuardianThresholds {
    pub fn minutes_for(&self, on_ac: bool) -> Option<u32> {
        let minutes = if on_ac { self.ac_minutes } else { self.dc_minutes };
        (minutes != 0).then_some(minutes)
    }
}

/// What the post-resume evidence says about the wake source. Ownership is more
/// important than the numeric Windows wake-source type: the numeric values are
/// not a stable documented contract, while the wake-timer owner path measured
/// in Power-Troubleshooter events names the executable that armed the timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeEvidence {
    /// The wake timer owner/source text names this minibook-toolkit executable.
    OurTimer,
    /// The event names another timer/device or another executable.
    Other,
    /// No usable owner/source evidence was available.
    Unknown,
}

/// Effective low-power state reported by Windows for the session that just
/// ended. This is only known after the event log becomes visible; until then
/// it is honestly `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviousPowerState {
    Sleep,
    Hibernate,
    Unknown,
}

/// All facts needed for one escalation decision. Times are Unix milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EscalationInput {
    /// Observed suspend-entry time from the live broadcast monitor.
    pub sleep_enter_unix_ms: i64,
    /// Observed resume time from the live broadcast monitor.
    pub resume_unix_ms: i64,
    /// Deadline for which the process-local wake timer was armed. `None` means
    /// escalation was disabled or impossible at suspend time, so no action can
    /// ever be taken for this session.
    pub armed_due_unix_ms: Option<i64>,
    /// Current thresholds, re-evaluated at wake so a changed configuration or
    /// AC transition does not use stale policy blindly.
    pub thresholds: GuardianThresholds,
    /// Supply state after resume.
    pub current_on_ac: bool,
    /// Whether any user-input resume broadcast/input evidence appeared during
    /// the post-resume grace window.
    pub user_present: bool,
    /// Whether this was an automatic resume broadcast. A user-initiated resume
    /// still starts with PBT_APMRESUMEAUTOMATIC on Windows, so this bit is not
    /// user-presence evidence by itself; it only excludes critical/manual-only
    /// odd paths.
    pub automatic_resume: bool,
    /// Whether hibernation is currently usable according to capability probing.
    pub hibernate_usable: bool,
    /// Event-log classification, or `Unknown` when the event had not committed
    /// within the grace window / could not be queried.
    pub wake_evidence: WakeEvidence,
    /// Effective state of the session that just ended.
    pub previous_power_state: PreviousPowerState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HibernateReason {
    /// The configured sleep deadline elapsed and no user returned.
    DeadlineElapsedUnattended,
    /// Windows woke from a previous hibernate without user input. This can
    /// happen because user-mode cannot distinguish S3 from S4 when arming the
    /// timer; re-hibernating preserves the user's original power-state intent.
    PreserveHibernateIntent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoActionReason {
    DisabledAtSuspend,
    HibernateUnavailable,
    NotAutomaticResume,
    UserPresent,
    PolicyDisabledForCurrentSupply,
    DeadlineNotReached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationDecision {
    Hibernate(HibernateReason),
    NoAction(NoActionReason),
}

/// Decide whether the machine must hibernate now.
///
/// Loop-safety and user-respect invariants:
///
/// * no timer armed at suspend => never act;
/// * any user-present evidence wins over every escalation reason;
/// * unattended wake **from hibernate** re-hibernates rather than treating the
///   session as successful drain escalation — user-mode cannot know S4 was the
///   target when arming, so this is the bounded mitigation for the measured S4
///   wake edge case;
/// * wake before the armed deadline never hibernates, regardless of source;
/// * once the deadline has elapsed, any unattended wake is sufficient. It does
///   not matter whether our timer, a maintenance task, or device noise caused
///   the wake: the machine should already have transitioned to hibernate, and
///   leaving it awake would consume more battery.
pub fn decide_escalation(input: EscalationInput) -> EscalationDecision {
    let Some(due_unix_ms) = input.armed_due_unix_ms else {
        return EscalationDecision::NoAction(NoActionReason::DisabledAtSuspend);
    };
    if !input.hibernate_usable {
        return EscalationDecision::NoAction(NoActionReason::HibernateUnavailable);
    }
    if !input.automatic_resume {
        return EscalationDecision::NoAction(NoActionReason::NotAutomaticResume);
    }
    if input.user_present {
        return EscalationDecision::NoAction(NoActionReason::UserPresent);
    }

    if input.previous_power_state == PreviousPowerState::Hibernate {
        return EscalationDecision::Hibernate(HibernateReason::PreserveHibernateIntent);
    }

    if input
        .thresholds
        .minutes_for(input.current_on_ac)
        .is_none()
    {
        return EscalationDecision::NoAction(NoActionReason::PolicyDisabledForCurrentSupply);
    }
    if input.resume_unix_ms < due_unix_ms {
        return EscalationDecision::NoAction(NoActionReason::DeadlineNotReached);
    }
    EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
}

/// Maximum endpoint mismatch when correlating a live monitor session with the
/// Power-Troubleshooter event. Measured on the validation machine: the event's
/// `SleepTime` can precede the userspace suspend broadcast by about 1.2 s,
/// while event commit after resume is typically one to two seconds.
pub const EVENT_ENDPOINT_MATCH_TOLERANCE_MS: i64 = 15_000;

/// Find the newest event plausibly describing the live session. Both endpoints
/// must be within tolerance. This conservative rule avoids misclassifying a
/// short manual sleep merely because it is the newest event in the log.
pub fn matching_power_event<'a>(
    events: &'a [PowerSleepEvent],
    sleep_enter_unix_ms: i64,
    resume_unix_ms: i64,
) -> Option<&'a PowerSleepEvent> {
    events
        .iter()
        .filter(|event| {
            (event.sleep_unix_ms - sleep_enter_unix_ms).abs()
                <= EVENT_ENDPOINT_MATCH_TOLERANCE_MS
                && (event.wake_unix_ms - resume_unix_ms).abs()
                    <= EVENT_ENDPOINT_MATCH_TOLERANCE_MS
        })
        .max_by_key(|event| event.event_record_id)
}

/// Classify wake ownership from a Power-Troubleshooter event. `exe_file_name`
/// is the current executable's file name (`minibook-toolkit.exe` normally); matching
/// is ASCII-case-insensitive because Windows paths are case-insensitive.
pub fn wake_evidence(event: &PowerSleepEvent, exe_file_name: &str) -> WakeEvidence {
    let exe = exe_file_name.to_ascii_lowercase();
    let owner = event.wake_timer_owner.as_deref().unwrap_or_default();
    let text = event.wake_source_text.as_deref().unwrap_or_default();
    let owner_l = owner.to_ascii_lowercase();
    let text_l = text.to_ascii_lowercase();
    if !exe.is_empty() && (owner_l.contains(&exe) || text_l == exe) {
        WakeEvidence::OurTimer
    } else if !owner.is_empty() || !text.is_empty() {
        WakeEvidence::Other
    } else {
        WakeEvidence::Unknown
    }
}

/// Map the event's effective numeric ACPI state to the small semantic set the
/// guardian needs. Measured on the validation machine: S3 sleeps report 4 and
/// hibernation reports 5 in Power-Troubleshooter EventID 1.
pub fn previous_power_state(event: &PowerSleepEvent) -> PreviousPowerState {
    match event.effective_state {
        Some(4) => PreviousPowerState::Sleep,
        Some(5) => PreviousPowerState::Hibernate,
        _ => PreviousPowerState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> EscalationInput {
        EscalationInput {
            sleep_enter_unix_ms: 1_000_000,
            resume_unix_ms: 8_200_000,
            armed_due_unix_ms: Some(8_200_000),
            thresholds: GuardianThresholds {
                ac_minutes: 0,
                dc_minutes: 120,
            },
            current_on_ac: false,
            user_present: false,
            automatic_resume: true,
            hibernate_usable: true,
            wake_evidence: WakeEvidence::OurTimer,
            previous_power_state: PreviousPowerState::Sleep,
        }
    }

    #[test]
    fn timer_deadline_unattended_sleep_hibernates() {
        assert_eq!(
            decide_escalation(input()),
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
        );
    }

    #[test]
    fn exact_deadline_boundary_is_elapsed() {
        let mut value = input();
        value.resume_unix_ms = value.armed_due_unix_ms.unwrap();
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
        );
    }

    #[test]
    fn ac_nonzero_policy_can_hibernate_on_ac() {
        let mut value = input();
        value.current_on_ac = true;
        value.thresholds.ac_minutes = 30;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
        );
    }

    #[test]
    fn foreign_wake_after_deadline_still_reaches_the_configured_end_state() {
        // Ownership is journaled for forensics, but after the deadline the
        // desired state is already hibernate. Refusing merely because another
        // source won the wake race would leave the machine awake precisely
        // when the guardian should already have escalated it.
        let mut value = input();
        value.wake_evidence = WakeEvidence::Other;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
        );
    }

    #[test]
    fn hibernate_unavailable_is_an_early_absolute_blocker() {
        let mut value = input();
        value.hibernate_usable = false;
        value.user_present = true;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::HibernateUnavailable)
        );
    }

    #[test]
    fn hibernate_preservation_applies_even_to_foreign_or_early_wake() {
        // This surprising ordering is deliberate and was exercised in the S4
        // rehearsal: once Windows has actually been in hibernate, any
        // unattended wake would otherwise leave the machine on for hours.
        // Supply-policy/deadline logic belongs to the initial sleep-to-
        // hibernate escalation, not to preserving an already hibernated state.
        let mut value = input();
        value.previous_power_state = PreviousPowerState::Hibernate;
        value.wake_evidence = WakeEvidence::Other;
        value.resume_unix_ms = value.armed_due_unix_ms.unwrap() - 1;
        value.current_on_ac = true; // AC policy is zero in the fixture.
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::PreserveHibernateIntent)
        );
    }

    #[test]
    fn no_armed_timer_is_absolute_no_action() {
        let mut value = input();
        value.armed_due_unix_ms = None;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::DisabledAtSuspend)
        );
    }

    #[test]
    fn user_presence_always_cancels_even_after_deadline() {
        let mut value = input();
        value.resume_unix_ms += 3_600_000;
        value.user_present = true;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::UserPresent)
        );
    }

    #[test]
    fn wake_before_deadline_never_hibernates() {
        let mut value = input();
        value.resume_unix_ms = 8_199_999;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::DeadlineNotReached)
        );
    }

    #[test]
    fn ac_transition_to_never_policy_cancels() {
        let mut value = input();
        value.current_on_ac = true;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::PolicyDisabledForCurrentSupply)
        );
    }

    #[test]
    fn wake_from_hibernate_without_user_preserves_hibernate_intent() {
        let mut value = input();
        value.previous_power_state = PreviousPowerState::Hibernate;
        value.wake_evidence = WakeEvidence::OurTimer;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::PreserveHibernateIntent)
        );
    }

    #[test]
    fn user_wake_from_hibernate_cancels_preservation() {
        let mut value = input();
        value.previous_power_state = PreviousPowerState::Hibernate;
        value.user_present = true;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::UserPresent)
        );
    }

    #[test]
    fn unknown_unattended_wake_after_deadline_still_hibernates() {
        let mut value = input();
        value.wake_evidence = WakeEvidence::Unknown;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::Hibernate(HibernateReason::DeadlineElapsedUnattended)
        );
    }

    #[test]
    fn nonautomatic_resume_is_not_actionable() {
        let mut value = input();
        value.automatic_resume = false;
        assert_eq!(
            decide_escalation(value),
            EscalationDecision::NoAction(NoActionReason::NotAutomaticResume)
        );
    }

    fn event(id: u64, sleep_ms: i64, wake_ms: i64) -> PowerSleepEvent {
        PowerSleepEvent {
            event_record_id: id,
            sleep_unix_ms: sleep_ms,
            wake_unix_ms: wake_ms,
            target_state: Some(4),
            effective_state: Some(4),
            wake_source_type: None,
            wake_source_text: None,
            wake_timer_owner: None,
            wake_timer_context: None,
        }
    }

    #[test]
    fn event_matching_uses_both_endpoints_with_tolerance() {
        let events = vec![
            event(10, 995_000, 8_202_000),
            event(11, 1_000_000, 8_200_000),
        ];
        let found = matching_power_event(&events, 1_000_000, 8_200_000).unwrap();
        assert_eq!(found.event_record_id, 11);
    }

    #[test]
    fn event_matching_rejects_wrong_session() {
        let events = vec![event(10, 900_000, 8_200_000)];
        assert!(matching_power_event(&events, 1_000_000, 8_200_000).is_none());
    }

    #[test]
    fn event_matching_tolerance_boundary_is_exact() {
        let inside = vec![event(
            10,
            1_000_000 - EVENT_ENDPOINT_MATCH_TOLERANCE_MS,
            8_200_000 + EVENT_ENDPOINT_MATCH_TOLERANCE_MS,
        )];
        assert!(matching_power_event(&inside, 1_000_000, 8_200_000).is_some());

        let outside = vec![event(
            10,
            1_000_000 - EVENT_ENDPOINT_MATCH_TOLERANCE_MS - 1,
            8_200_000,
        )];
        assert!(matching_power_event(&outside, 1_000_000, 8_200_000).is_none());
    }

    #[test]
    fn ambiguous_event_matches_choose_newest_record_id() {
        let events = vec![
            event(10, 1_000_000, 8_200_000),
            event(12, 1_000_100, 8_200_100),
            event(11, 1_000_000, 8_200_000),
        ];
        assert_eq!(
            matching_power_event(&events, 1_000_000, 8_200_000)
                .unwrap()
                .event_record_id,
            12
        );
    }

    #[test]
    fn timer_owner_executable_is_case_insensitive_evidence() {
        let mut value = event(10, 0, 0);
        value.wake_timer_owner = Some(
            "\\Device\\HarddiskVolume4\\Users\\x\\MiniBook-Toolkit.EXE".to_owned(),
        );
        assert_eq!(wake_evidence(&value, "minibook-toolkit.exe"), WakeEvidence::OurTimer);
    }

    #[test]
    fn foreign_owner_and_empty_owner_are_distinguished() {
        let mut value = event(10, 0, 0);
        value.wake_timer_owner = Some("\\Device\\HarddiskVolume4\\other.exe".to_owned());
        assert_eq!(wake_evidence(&value, "minibook-toolkit.exe"), WakeEvidence::Other);
        value.wake_timer_owner = None;
        assert_eq!(wake_evidence(&value, "minibook-toolkit.exe"), WakeEvidence::Unknown);
    }

    #[test]
    fn effective_state_maps_sleep_and_hibernate() {
        let mut value = event(10, 0, 0);
        assert_eq!(previous_power_state(&value), PreviousPowerState::Sleep);
        value.effective_state = Some(5);
        assert_eq!(previous_power_state(&value), PreviousPowerState::Hibernate);
        value.effective_state = Some(7);
        assert_eq!(previous_power_state(&value), PreviousPowerState::Unknown);
    }
}
