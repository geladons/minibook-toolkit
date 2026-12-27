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
    // validate the byte-conservative patch renders deterministically
    let mut original = [0u8; 128];
    original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    if let Some(edid) = minibook_toolkit::edidgen::patch_detailed_timings(
        &original,
        &minibook_toolkit::edidgen::ladder_timings(),
    ) {
        println!("patched edid checksum byte: {:#04x}", edid[127]);
        let sum: u32 = edid[..128].iter().map(|b| *b as u32).sum();
        println!("patched edid sum % 256 = {} (must be 0)", sum % 256);
    }
    // and whether discovery finds the ACTIVE panel rather than a ghost
    println!(
        "active panel instance: {:?}",
        minibook_toolkit::displayunlock::active_panel_instance()
    );
}
