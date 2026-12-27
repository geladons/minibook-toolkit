//! The correct-by-construction EDID override ceremony driver: uses the
//! crate's own parent-side protocol implementation end to end, so job
//! format, result path derivation and launch arguments can never drift
//! from what the helper expects. Round-19 burned three UAC prompts on
//! hand-replicated protocol details being wrong in three different ways.
//!
//! Usage: unlock_ceremony [apply|remove]

use std::path::PathBuf;

fn main() {
    let operation = std::env::args().nth(1).unwrap_or_else(|| "apply".to_owned());
    let op = match operation.as_str() {
        "apply" => minibook_toolkit::displayunlock::OverrideOperation::Apply,
        "remove" => minibook_toolkit::displayunlock::OverrideOperation::Remove,
        other => {
            eprintln!("unknown operation {other}: use apply or remove");
            std::process::exit(2);
        }
    };
    let job_path = PathBuf::from(std::env::var("TEMP").unwrap_or_else(|_| ".".to_owned()))
        .join("mbt-unlock-job.txt");
    minibook_toolkit::displayunlock::cleanup_job(&job_path);
    let _ = std::fs::remove_file(job_path.with_extension("log"));

    if let Err(e) = minibook_toolkit::displayunlock::write_job_file(&job_path, op) {
        eprintln!("write job: {e}");
        std::process::exit(1);
    }
    println!("job written: {}", job_path.display());
    println!("launching elevated helper — accept the UAC prompt");
    if let Err(e) = minibook_toolkit::displayunlock::launch_elevated_helper(&job_path) {
        eprintln!("launch: {e}");
        std::process::exit(1);
    }
    println!("launched; polling result");
    for tick in 0..90u32 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if let Some(result) = minibook_toolkit::displayunlock::read_result(&job_path) {
            if result.status != "running" {
                println!("STATUS: {}", result.status);
                println!("DETAIL: {}", result.detail);
                let log_path = job_path.with_extension("log");
                if let Ok(log) = std::fs::read_to_string(&log_path) {
                    println!("--- helper stage log ---\n{log}");
                }
                std::process::exit(if result.status == "error" { 1 } else { 0 });
            }
        }
        if tick % 10 == 9 {
            println!("...{}s", tick + 1);
        }
    }
    eprintln!("timeout waiting for helper result");
    let log_path = job_path.with_extension("log");
    if let Ok(log) = std::fs::read_to_string(&log_path) {
        eprintln!("--- helper stage log at timeout ---\n{log}");
    }
    std::process::exit(1);
}
