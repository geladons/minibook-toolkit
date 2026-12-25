//! Live validation probe for round-10 phase-3 quick controls.
//!
//! Exercises every syscontrol surface on real hardware and prints an
//! evidence log. Every write is restored with read-back verification —
//! the machine must be left exactly as found (the round-10 brightness
//! incident established why: silent write drops need retry-verified
//! restores, not blind restore writes).
//!
//! Run: `cargo run --example syscontrol_probe`

#[cfg(windows)]
fn main() {
    use minibook_toolkit::syscontrol;
    use std::thread::sleep;
    use std::time::Duration;

    println!("=== syscontrol live probe ===\n");

    // ---- 1. radio enumeration -------------------------------------------
    println!("-- step 1: radio enumeration");
    let radios = match syscontrol::enumerate_radios() {
        Ok(radios) => {
            if radios.is_empty() {
                println!("  WARNING: no WiFi/BT radios enumerated");
            }
            for radio in &radios {
                println!(
                    "  radio: kind={:?} state={:?} name={}",
                    radio.kind, radio.state, radio.name
                );
            }
            radios
        }
        Err(error) => {
            println!("  FAIL: {error}");
            Vec::new()
        }
    };

    // ---- 2. bluetooth toggle round-trip ----------------------------------
    // Bluetooth is deliberately chosen over Wi-Fi: a BT flap does not
    // endanger the machine's network connectivity, and BT radios reattach
    // cleanly. Wi-Fi uses the identical code path (same API, same kind
    // dispatch), so validating one kind validates the mechanism.
    println!("\n-- step 2: bluetooth toggle round-trip (off -> verify -> on -> verify)");
    let bt_original = radios
        .iter()
        .find(|radio| radio.kind == syscontrol::RadioKind::Bluetooth)
        .map(|radio| radio.state);
    match bt_original {
        None => println!("  SKIP: no bluetooth radio present"),
        Some(syscontrol::RadioState::Disabled) => {
            println!("  SKIP: bluetooth radio is system-disabled")
        }
        Some(original) => {
            println!("  original state: {original:?}");
            // Flip to the opposite of the original so the round-trip ends
            // where it started regardless of initial state.
            let flipped = !original.is_on();
            match syscontrol::set_radio_state(syscontrol::RadioKind::Bluetooth, flipped) {
                Err(error) => println!("  TOGGLE-OUT FAIL: {error}"),
                Ok(detail) => {
                    println!("  toggle-out accepted: {detail}");
                    sleep(Duration::from_millis(1500));
                    let after = syscontrol::enumerate_radios()
                        .ok()
                        .and_then(|radios| {
                            radios
                                .iter()
                                .find(|radio| radio.kind == syscontrol::RadioKind::Bluetooth)
                                .map(|radio| radio.state)
                        });
                    println!("  state after toggle-out: {after:?}");
                    let landed = after.is_some_and(|state| state.is_on() == flipped);
                    println!(
                        "  toggle-out landed: {}",
                        if landed { "YES" } else { "NO — honest negative" }
                    );
                }
            }
            // Restore: always attempted, verified, retried once — the
            // restore discipline the brightness incident established.
            match syscontrol::set_radio_state(syscontrol::RadioKind::Bluetooth, original.is_on()) {
                Err(error) => println!("  RESTORE FAIL: {error}"),
                Ok(detail) => {
                    println!("  restore accepted: {detail}");
                    for attempt in 1..=2 {
                        sleep(Duration::from_millis(1500));
                        let restored = syscontrol::enumerate_radios()
                            .ok()
                            .and_then(|radios| {
                                radios
                                    .iter()
                                    .find(|radio| radio.kind == syscontrol::RadioKind::Bluetooth)
                                    .map(|radio| radio.state)
                            });
                        println!("  restore verify attempt {attempt}: {restored:?}");
                        if restored == Some(original) {
                            println!("  RESTORED CLEAN");
                            break;
                        }
                        if attempt == 1 {
                            println!("  restore not landed yet, retrying write");
                            let _ = syscontrol::set_radio_state(
                                syscontrol::RadioKind::Bluetooth,
                                original.is_on(),
                            );
                        } else {
                            println!("  WARNING: restore did not verify — manual check advised");
                        }
                    }
                }
            }
        }
    }

    // ---- 3. brightness round-trip -----------------------------------------
    println!("\n-- step 3: brightness read/write round-trip");
    match syscontrol::read_brightness() {
        None => println!("  SKIP: no brightness-controllable display"),
        Some(original) => {
            println!("  original brightness: {original}%");
            let target = if original >= 50 { original - 10 } else { original + 10 };
            match syscontrol::write_brightness(target) {
                Err(error) => println!("  WRITE FAIL: {error}"),
                Ok(detail) => {
                    println!("  write accepted: {detail}");
                    // WMI brightness writes are slow-path — give the driver
                    // time before judging.
                    sleep(Duration::from_millis(400));
                    let after = syscontrol::read_brightness();
                    println!("  readback after write: {after:?} (target {target})");
                    println!(
                        "  write landed: {}",
                        if after == Some(target) {
                            "YES"
                        } else {
                            "NO — silent drop or driver quantization"
                        }
                    );
                }
            }
            // Restore with verify + retry — never leave the panel altered.
            println!("  restoring {original}%");
            for attempt in 1..=3 {
                let _ = syscontrol::write_brightness(original);
                sleep(Duration::from_millis(400));
                let now = syscontrol::read_brightness();
                println!("  restore attempt {attempt}: readback {now:?}");
                if now == Some(original) {
                    println!("  RESTORED CLEAN");
                    break;
                }
                if attempt == 3 {
                    println!("  WARNING: brightness restore did not verify!");
                }
            }
        }
    }

    // ---- 4. volume read/write round-trip -----------------------------------
    println!("\n-- step 4: volume read/write round-trip");
    match syscontrol::read_volume() {
        None => println!("  SKIP: no audio endpoint"),
        Some((original, muted)) => {
            println!("  original volume: {original}% muted={muted}");
            let target = if original >= 50 { original - 5 } else { original + 5 };
            match syscontrol::write_volume(target) {
                Err(error) => println!("  WRITE FAIL: {error}"),
                Ok(detail) => {
                    println!("  write accepted: {detail}");
                    let after = syscontrol::read_volume();
                    println!("  readback: {after:?} (target {target})");
                    let landed = after.is_some_and(|(vol, _)| vol.abs_diff(target) <= 1);
                    println!(
                        "  write landed: {}",
                        if landed { "YES" } else { "NO — honest negative" }
                    );
                }
            }
            let _ = syscontrol::write_volume(original);
            let restored = syscontrol::read_volume();
            println!(
                "  restore: {restored:?} {}",
                if restored.is_some_and(|(vol, _)| vol.abs_diff(original) <= 1) {
                    "RESTORED CLEAN"
                } else {
                    "WARNING: restore mismatch"
                }
            );
        }
    }

    println!("\n=== probe complete ===");
}

#[cfg(not(windows))]
fn main() {
    println!("syscontrol probe is Windows-only");
}
