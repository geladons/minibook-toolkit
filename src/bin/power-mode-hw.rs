//! power-mode hardware broker executable.
//!
//! Normal users never run hardware operations through this binary directly.
//! The supported production shape is SCM service + ACL'd pipe. `--console` is
//! a development transport harness and still uses the same whitelist backend;
//! it is not a raw-hardware shell.

#[cfg(windows)]
fn print_usage() {
    eprintln!(
        "power-mode-hw <command>\n\
         commands:\n\
           --service     run as a Windows service (invoked by SCM)\n\
           --console     run the same ACL'd IPC broker in a console for development\n\
           --install     install the Windows service (elevated)\n\
           --uninstall   stop and delete the Windows service (elevated)\n\
           --start       start the installed service (elevated)\n\
           --stop        request service stop (elevated)\n\
           --deploy      install and start in one elevated step (idempotent)\n\
           --remove      stop and uninstall in one elevated step (idempotent)"
    );
}

#[cfg(windows)]
fn main() {
    let command = std::env::args().nth(1).unwrap_or_default();
    let result = match command.as_str() {
        "--service" => {
            // Earliest-possible lifecycle evidence: the round-2 SCM 1053
            // investigation needs to discriminate a process that never
            // started from one that reached the dispatcher slowly.
            power_mode::hwservice::service_log_line("service: process entry reached, entering SCM dispatcher");
            power_mode::hwservice::run_service().map_err(|error| error.to_string())
        }
        "--console" => power_mode::hwservice::run_console(),
        "--install" => power_mode::hwservice::install_service().map_err(|error| error.to_string()),
        "--uninstall" => power_mode::hwservice::uninstall_service().map_err(|error| error.to_string()),
        "--start" => power_mode::hwservice::start_service().map_err(|error| error.to_string()),
        "--stop" => power_mode::hwservice::stop_service().map_err(|error| error.to_string()),
        "--deploy" => power_mode::hwservice::deploy_service().map(|detail| {
            println!("{detail}");
        }),
        "--remove" => power_mode::hwservice::remove_service().map(|detail| {
            println!("{detail}");
        }),
        _ => {
            print_usage();
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("power-mode-hw: {error}");
        if matches!(command.as_str(), "--install" | "--uninstall" | "--start" | "--stop" | "--deploy" | "--remove") {
            eprintln!("service control operations require an elevated administrator console");
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("power-mode-hw is a Windows service executable; the hardware broker is unsupported on this platform");
    std::process::exit(1);
}
