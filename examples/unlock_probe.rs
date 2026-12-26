//! Read-only validation of the displayunlock discovery logic against the
//! real machine. Writes nothing, elevates nothing, restarts nothing.
fn main() {
    let status = minibook_toolkit::displayunlock::status();
    println!("panel instance: {:?}", status.panel_instance);
    println!("override present: {}", status.override_present);
    println!("enumerated rates at 1920x1200: {:?}", status.enumerated_rates);
    match minibook_toolkit::displayctl::current_mode() {
        Ok(mode) => println!(
            "current mode: {}x{} @ {} Hz",
            mode.width, mode.height, mode.hz
        ),
        Err(e) => println!("current mode error: {e}"),
    }
    // validate the ladder EDID renders deterministically
    let edid = minibook_toolkit::edidgen::build_base_block(&minibook_toolkit::edidgen::ladder_timings());
    println!("ladder edid checksum byte: {:#04x}", edid[127]);
    let sum: u32 = edid.iter().map(|b| *b as u32).sum();
    println!("ladder edid sum % 256 = {} (must be 0)", sum % 256);
}
