//! Read-only-to-the-system diagnostic for sleep event import.
//!
//! The journal file is written under the OS temp directory (or a path passed
//! as argv[1]), never into the production config directory. Run it twice to
//! inspect composite dedupe behavior on a live machine.

use minibook_toolkit::sleepjournal::SleepJournal;

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("minibook-toolkit-sleepimport-probe.jsonl"));
    let mut journal = match SleepJournal::load(&path) {
        Ok(journal) => journal,
        Err(err) => {
            eprintln!("journal load failed: {err}");
            std::process::exit(2);
        }
    };
    match minibook_toolkit::sleepevents::import_recent_sessions(&mut journal, 5) {
        Ok(report) => {
            println!("path: {}", journal.path().display());
            println!("report: {:?}", report);
            println!("records: {}", journal.records().len());
            println!("malformed_lines: {}", journal.malformed_lines());
            let sessions = journal.sessions();
            println!("sessions: {}", sessions.len());
            for session in sessions.iter().rev().take(3) {
                println!(
                    "session sleep={} wake={} duration_ms={} provenance={:?} wake_type={:?} wake_text={:?}",
                    session.sleep_unix_ms,
                    session.wake_unix_ms,
                    session.duration_ms(),
                    session.provenance,
                    session.wake_source_type,
                    session.wake_source_text
                );
            }
        }
        Err(err) => {
            eprintln!("import failed: {err}");
            std::process::exit(1);
        }
    }
}
