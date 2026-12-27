//! One-shot persistent refresh-rate write — the boot-mode lock-in used by
//! the cold-start experiment. Volatile apply plus registry persistence in
//! the documented-correct displayctl path.
fn main() {
    let rate: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(60);
    match minibook_toolkit::displayctl::apply_hz(rate, true) {
        Ok(()) => println!("apply {rate}: ok (persistent)"),
        Err(e) => println!("apply {rate} FAILED: {e}"),
    }
    match minibook_toolkit::displayctl::current_mode() {
        Ok(m) => println!("current: {}x{} @ {} Hz", m.width, m.height, m.hz),
        Err(e) => println!("current mode error: {e}"),
    }
}
