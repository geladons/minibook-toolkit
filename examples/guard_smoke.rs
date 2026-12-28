//! Zero-visual-risk smoke test of the trial machinery: read the live
//! signal, spawn the guard, prove its readiness handshake, neutralize.
//! No display mode is ever applied — the guard is stood down by marker
//! long before its deadline.
//!
//! The first block duplicates the guard's CLI dispatch from main.rs:
//! spawn_guard re-executes THIS binary, so without the dispatch the child
//! would re-run this smoke test's main and recursively spawn its own
//! guards — linear self-replication, measured the hard way in round 16.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(minibook_toolkit::refreshguard::guard_cli_arg()) {
        std::process::exit(minibook_toolkit::refreshguard::run_guard_cli(&args));
    }

    // 1) dry read of the live signal — no modeset of any kind.
    match minibook_toolkit::displayctl::panel_signal() {
        Ok(sig) => println!(
            "panel signal: {}x{} @ {} Hz across {} active path(s)",
            sig.width, sig.height, sig.hz, sig.active_paths
        ),
        Err(e) => println!("panel signal: ERR {e}"),
    }

    // 2) guard lifecycle: spawn (spawn itself waits for the guard's own
    // readiness token), neutralize, let the guard consume the marker.
    let keep = minibook_toolkit::refreshguard::keep_marker_path(
        minibook_toolkit::refreshguard::next_id(),
    );
    match minibook_toolkit::refreshguard::spawn_guard(50, &keep) {
        Ok(()) => println!("guard spawn + readiness handshake: OK"),
        Err(e) => {
            println!("guard spawn: ERR {e}");
            return;
        }
    }
    minibook_toolkit::refreshguard::neutralize_guard(&keep).expect("signal guard");
    std::thread::sleep(std::time::Duration::from_millis(800));
    let consumed = !keep.exists();
    let ready_gone = !keep.with_extension("ready").exists();
    println!("guard consumed marker: {consumed}, ready removed: {ready_gone}");

    // 3) enumeration sanity after all that
    let rates = minibook_toolkit::displayctl::enumerate_rates(1920, 1200);
    println!("rates after smoke: {:?}", rates);
}
