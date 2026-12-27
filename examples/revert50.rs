//! Emergency revert probe: persistent apply of stock 50 Hz.
fn main() {
    match minibook_toolkit::displayctl::apply_hz(50, true) {
        Ok(()) => println!("persistent apply 50: ok"),
        Err(e) => println!("persistent apply 50 FAILED: {e}"),
    }
    match minibook_toolkit::displayctl::current_mode() {
        Ok(m) => println!("current: {}x{} @ {} Hz", m.width, m.height, m.hz),
        Err(e) => println!("current mode error: {e}"),
    }
}
