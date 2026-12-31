//! minibook-toolkit hardware broker executable.
//!
//! Normal users never run hardware operations through this binary directly.
//! The supported production shape is SCM service + ACL'd pipe. `--console` is
//! a development transport harness and still uses the same whitelist backend;
//! it is not a raw-hardware shell.

#[cfg(windows)]
fn print_usage() {
    eprintln!(
        "minibook-toolkit-hw <command>\n\
         commands:\n\
           --service     run as a Windows service (invoked by SCM)\n\
           --console     run the same ACL'd IPC broker in a console for development\n\
           --install     install the Windows service (elevated)\n\
           --uninstall   stop and delete the Windows service (elevated)\n\
           --start       start the installed service (elevated)\n\
           --stop        request service stop (elevated)\n\
           --deploy      install and start in one elevated step (idempotent)\n\
           --remove      stop and uninstall in one elevated step (idempotent)\n\
           --provision-deploy <staging-dir> <token>\n\
                         provision verified PawnIO prerequisites, then deploy"
    );
}

#[cfg(windows)]
fn main() {
    let mut args = std::env::args();
    let _program = args.next();
    let command = args.next().unwrap_or_default();
    if command == "--provision-deploy" {
        let (staging, token, extra) = (args.next(), args.next(), args.next());
        match (staging, token, extra) {
            (Some(staging), Some(token), None) => {
                std::process::exit(minibook_toolkit::hwbootstrap::run_provision_deploy_cli(
                    std::path::Path::new(&staging),
                    &token,
                ));
            }
            _ => {
                eprintln!("usage: minibook-toolkit-hw --provision-deploy <staging-dir> <token>");
                std::process::exit(2);
            }
        }
    }
    let result = match command.as_str() {
        "--service" => {
            // Earliest-possible lifecycle evidence: the round-2 SCM 1053
            // investigation needs to discriminate a process that never
            // started from one that reached the dispatcher slowly.
            minibook_toolkit::hwservice::service_log_line("service: process entry reached, entering SCM dispatcher");
            minibook_toolkit::hwservice::run_service().map_err(|error| error.to_string())
        }
        "--console" => minibook_toolkit::hwservice::run_console(),
        "--install" => minibook_toolkit::hwservice::install_service().map_err(|error| error.to_string()),
        "--uninstall" => minibook_toolkit::hwservice::uninstall_service().map_err(|error| error.to_string()),
        "--start" => minibook_toolkit::hwservice::start_service().map_err(|error| error.to_string()),
        "--stop" => minibook_toolkit::hwservice::stop_service().map_err(|error| error.to_string()),
        "--deploy" => minibook_toolkit::hwservice::deploy_service().map(|detail| {
            println!("{detail}");
        }),
        "--remove" => minibook_toolkit::hwservice::remove_service().map(|detail| {
            println!("{detail}");
        }),
        _ => {
            print_usage();
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("minibook-toolkit-hw: {error}");
        if matches!(command.as_str(), "--install" | "--uninstall" | "--start" | "--stop" | "--deploy" | "--remove") {
            eprintln!("service control operations require an elevated administrator console");
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("minibook-toolkit-hw is a Windows service executable; the hardware broker is unsupported on this platform");
    std::process::exit(1);
}
