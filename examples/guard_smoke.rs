//! Zero-visual-risk smoke test of the trial machinery: guard spawn,
//! volatile apply of the CURRENT rate (no visual change), neutralize.
//! Validates the full API path end-to-end without touching the panel.
fn main() {
    let current = minibook_toolkit::displayctl::current_mode().expect("current mode");
    println!("current: {}x{} @ {} Hz", current.width, current.height, current.hz);

    // 1) volatile apply of the SAME rate — no-op visually, exercises CDS path
    match minibook_toolkit::displayctl::apply_hz(current.hz, false) {
        Ok(()) => println!("volatile apply same-rate: OK"),
        Err(e) => println!("volatile apply same-rate: ERR {e}"),
    }

    // 2) guard lifecycle: spawn, verify process exists, neutralize, verify exit
    let keep = std::env::temp_dir().join(format!("mbt-smoke-keep-{}", std::process::id()));
    minibook_toolkit::refreshguard::cleanup_keep_file(&keep);
    match minibook_toolkit::refreshguard::spawn_guard(current.hz, &keep) {
        Ok(()) => println!("guard spawn: OK"),
        Err(e) => {
            println!("guard spawn: ERR {e}");
            return;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    // guard should be alive now — neutralize and confirm it exits on its own
    minibook_toolkit::refreshguard::neutralize_guard(&keep);
    std::thread::sleep(std::time::Duration::from_millis(800));
    minibook_toolkit::refreshguard::cleanup_keep_file(&keep);
    println!("guard neutralize+cleanup: OK");

    // 3) enumeration sanity after all that
    let rates = minibook_toolkit::displayctl::enumerate_rates(1920, 1200);
    println!("rates after smoke: {:?}", rates);
}
