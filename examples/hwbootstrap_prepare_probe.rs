//! Unprivileged validation probe for the PawnIO bootstrap preparation stage.
//!
//! This intentionally performs network access when the exact pinned artifacts
//! are not already cached. It never elevates, installs, or writes machine-wide
//! state; its end product is a validated user-local staging directory.

fn main() {
    let mut events = Vec::new();
    let result = minibook_toolkit::hwbootstrap::prepare_bootstrap(|progress| {
        println!("progress: {progress}");
        events.push(format!("{progress}"));
    });
    match result {
        Ok(staging) => {
            println!("prepared: {}", staging.display());
            println!("events: {}", events.len());
        }
        Err(error) => {
            eprintln!("prepare failed: {error}");
            std::process::exit(1);
        }
    }
}
