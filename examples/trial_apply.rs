//! One-shot volatile refresh-rate apply for supervised trials. The watchdog
//! is spawned separately from the real app binary — this probe only flips
//! the mode and reports. Never spawns guards itself (the recursion trap is
//! documented in refreshguard).
fn main() {
    let rate: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(60);
    match minibook_toolkit::displayctl::apply_hz(rate, false) {
        Ok(()) => println!("apply {rate}: ok (volatile)"),
        Err(e) => println!("apply {rate} FAILED: {e}"),
    }
    match minibook_toolkit::displayctl::current_mode() {
        Ok(m) => println!("current: {}x{} @ {} Hz", m.width, m.height, m.hz),
        Err(e) => println!("current mode error: {e}"),
    }
}
