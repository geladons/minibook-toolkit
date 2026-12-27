//! Boot-safety mitigation: persist the known-scanout-working 60 Hz mode so
//! a boot never lands on the exact-reduced 50 Hz timing this panel cannot
//! sync. User-mode operation, no elevation.
fn main() {
    match minibook_toolkit::displayctl::apply_hz(60, true) {
        Ok(()) => println!("persistent apply 60: ok"),
        Err(e) => println!("persistent apply 60 FAILED: {e}"),
    }
    match minibook_toolkit::displayctl::current_mode() {
        Ok(m) => println!("current: {}x{} @ {} Hz", m.width, m.height, m.hz),
        Err(e) => println!("current mode error: {e}"),
    }
}
