//! Zero-display-risk probe of the native trial countdown dialog: shows the
//! exact window the refresh guard presents, with a configurable timeout,
//! and prints the outcome. No display mode is ever touched — this exercises
//! window creation, DPI-scaled fonts, button dispatch and the timeout
//! branch only. Validation tooling, never shipped behavior.
fn main() {
    let timeout_ms: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(15000);
    let lang = match std::env::args().nth(2).as_deref() {
        Some("ru") => minibook_toolkit::i18n::Lang::Ru,
        _ => minibook_toolkit::i18n::Lang::En,
    };
    let strings = minibook_toolkit::i18n::strings(lang);
    let dialog = minibook_toolkit::guardui::GuardStrings {
        title: strings.disp_guard_title.to_owned(),
        question: strings.disp_trial_question.to_owned(),
        countdown: strings.disp_countdown.replace("{s}", "{n}"),
        keep_session: strings.disp_keep_session.to_owned(),
        keep_startup: strings.disp_keep_startup.to_owned(),
        revert: strings.disp_revert_50.to_owned(),
    };
    let choice = minibook_toolkit::guardui::run_countdown_dialog(
        std::time::Duration::from_millis(timeout_ms),
        &dialog,
    );
    println!("dialog outcome: {choice:?}");
}
