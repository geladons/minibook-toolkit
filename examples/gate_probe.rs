//! Live check of the factory_override_active gate after the round-31
//! fingerprint fix, plus the can_trial inputs the settings page uses.
fn main() {
    println!("factory active: {}", minibook_toolkit::displayunlock::factory_override_active());
    let status = minibook_toolkit::displayunlock::status();
    println!("override present: {}", status.override_present);
    println!("enumerated rates: {:?}", status.enumerated_rates);
    match minibook_toolkit::displayctl::panel_signal() {
        Ok(s) => println!("panel signal: solo={} factory50={} factory60={}", s.solo(), s.factory_at(50), s.factory_at(60)),
        Err(e) => println!("panel signal error: {e}"),
    }
    println!("require_stock_panel: {:?}", minibook_toolkit::displayctl::require_stock_panel().map_err(|e| e.to_string()));
}
