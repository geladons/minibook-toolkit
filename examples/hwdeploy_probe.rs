//! End-to-end validation probe for the consent-gated hardware deployment.
//!
//! Run only from a directory that also contains `minibook-toolkit-hw.exe`.
//! Unlike the preparation probe this intentionally triggers the normal UAC
//! prompt and may install/update the real machine-wide service. It exists for
//! controlled on-hardware validation, not for unattended use.

fn main() {
    let binary = minibook_toolkit::hwsetup::service_binary_path();
    println!("service binary beside probe: {binary:?}");
    let result = minibook_toolkit::hwsetup::deploy_with_elevation_progress(|progress| {
        println!("progress: {progress}");
    });
    match result {
        Ok(detail) => println!("deploy verified: {detail}"),
        Err(error) => {
            eprintln!("deploy failed/incomplete: {error}");
            std::process::exit(1);
        }
    }
}
