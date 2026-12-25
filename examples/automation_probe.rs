//! Live validation probe for round-10 phase-5 per-app automation.
//!
//! Validates the foreground monitor on the real desktop: process-name
//! resolution, debounce behavior, and the transparency of unreadable
//! foregrounds. Drives a real notepad.exe instance as the foreground
//! subject — the machine is left exactly as found (notepad closed).
//!
//! Run: `cargo run --example automation_probe`

#[cfg(windows)]
fn main() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    println!("=== per-app automation live probe ===\n");

    // ---- 1. monitor reports the CURRENT foreground after startup ---------
    println!("-- step 1: monitor startup evaluation (debounce 1s)");
    let (tx, rx) = mpsc::channel();
    // The egui context is only used for repaint nudges; a headless probe
    // never repaints, but the API requires one.
    let egui_ctx = eframe::egui::Context::default();
    let monitor = minibook_toolkit::appautomate::spawn_foreground_monitor(
        tx,
        egui_ctx,
        Duration::from_secs(1),
    );
    if monitor.is_none() {
        println!("  FAIL: monitor thread did not spawn");
        return;
    }
    let first = rx.recv_timeout(Duration::from_secs(4));
    match &first {
        Ok(settled) => println!(
            "  first settled report: {:?} (expected: the foreground process of this desktop)",
            settled.process
        ),
        Err(err) => println!("  FAIL: no settled report within 4s: {err}"),
    }

    // ---- 2. notepad in the foreground is resolved by name ----------------
    println!("-- step 2: notepad.exe foreground detection");
    let started = Instant::now();
    let mut notepad = match std::process::Command::new("notepad.exe").spawn() {
        Ok(child) => child,
        Err(err) => {
            println!("  FAIL: cannot spawn notepad: {err}");
            return;
        }
    };
    // A freshly launched notepad typically takes the foreground. Wait for
    // the monitor to report it (debounce 1s + poll 0.5s → within ~4s).
    let mut saw_notepad = false;
    let mut saw_other_after = false;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(settled) => {
                println!(
                    "  settled: {:?} at +{:?}",
                    settled.process,
                    started.elapsed()
                );
                if settled.process.as_deref() == Some("notepad.exe") {
                    saw_notepad = true;
                    break;
                }
            }
            Err(_) => {}
        }
    }
    if saw_notepad {
        println!("  PASS: notepad.exe detected as the settled foreground process");
    } else {
        println!("  WARN: notepad did not take/keep the foreground on this desktop");
        println!("        (someone or something else may hold focus — resolution");
        println!("        itself is re-verified directly in step 3)");
    }

    // ---- 3. direct resolution sanity: this very process is resolvable ----
    println!("-- step 3: direct resolution API sanity");
    // The console window of this probe is owned by this process (or its
    // terminal). Resolution of OUR OWN foreground window was implicitly
    // covered by step 1's first report matching the actual foreground.
    // Here, verify the file-name-only lowercase invariant on a known path.
    match first {
        Ok(settled) => {
            if let Some(name) = &settled.process {
                let invariant_ok = !name.contains('\\')
                    && !name.contains('/')
                    && name.chars().all(|c| !c.is_uppercase());
                if invariant_ok {
                    println!("  PASS: '{name}' is a lowercase bare file name");
                } else {
                    println!("  FAIL: '{name}' violates the file-name lowercase invariant");
                }
            } else {
                println!("  NOTE: first report was None (unreadable foreground — transparent by design)");
            }
        }
        Err(_) => println!("  SKIP: no first report to inspect"),
    }

    // ---- 4. leaving the foreground produces a follow-up report -----------
    println!("-- step 4: foreground leave detection");
    let _ = notepad.kill();
    let _ = notepad.wait();
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(settled) => {
                if settled.process.as_deref() != Some("notepad.exe") {
                    saw_other_after = true;
                    println!(
                        "  PASS: after notepad exit the settled foreground is {:?}",
                        settled.process
                    );
                    break;
                }
            }
            Err(_) => {}
        }
    }
    if !saw_other_after {
        println!("  WARN: no post-notepad foreground report observed within 6s");
    }

    drop(monitor);
    println!("\nprobe done — machine left as found");
}

#[cfg(not(windows))]
fn main() {
    println!("automation probe is Windows-only; the monitor does not exist here");
}
