//! Live read-only validation of the round-10 driver hub scan path.
//! Prints the real machine truth: counts, problem devices, curated role
//! verdicts — the exact data the Driver Hub UI renders. No writes of any
//! kind; WMI queries are read-only by nature.

fn main() {
    println!("=== minibook-toolkit device scan probe (round 10) ===");
    let started = std::time::Instant::now();
    let scan = match minibook_toolkit::devhealth::scan_fast() {
        Ok(scan) => scan,
        Err(error) => {
            println!("scan_fast failed: {error}");
            std::process::exit(1);
        }
    };
    let fast_ms = started.elapsed().as_millis();
    println!("fast scan: {fast_ms} ms");
    println!(
        "machine: {} {} | {} build {} | bios {}",
        scan.machine.manufacturer,
        scan.machine.model,
        scan.machine.os_caption,
        scan.machine.os_build,
        scan.machine.bios_version
    );
    println!(
        "devices: {} total, {} working, {} problems, {} disabled, {} phantom",
        scan.devices.len(),
        scan.working_count(),
        scan.problem_devices().count(),
        scan.disabled_devices().count(),
        scan.phantom_count()
    );

    let enrich_start = std::time::Instant::now();
    let scan = minibook_toolkit::devhealth::enrich_drivers(scan);
    println!("enrichment: {} ms, {} driver rows", enrich_start.elapsed().as_millis(), scan.driver_rows);
    for note in &scan.notes {
        println!("note: {note}");
    }

    println!("\n--- problem devices ---");
    for device in scan.problem_devices() {
        println!(
            "[{}] CM{} service='{}'\n    id={}",
            device.name, device.problem_code, device.service, device.device_id
        );
        if let Some(driver) = &device.driver {
            println!("    driver: {} {} by {}", driver.version, driver.date, driver.provider);
        }
    }

    println!("\n--- curated role verdicts ---");
    for verdict in minibook_toolkit::driverdb::evaluate(&scan) {
        let status = match &verdict.status {
            minibook_toolkit::driverdb::RoleStatus::Working => "working".to_owned(),
            minibook_toolkit::driverdb::RoleStatus::Problem(code) => format!("PROBLEM CM{code}"),
            minibook_toolkit::driverdb::RoleStatus::Disabled => "disabled".to_owned(),
            minibook_toolkit::driverdb::RoleStatus::NotFound => "not found".to_owned(),
        };
        println!("{:<14} {:<14} {}", verdict.role.slug, status, verdict.device_name);
    }

    println!("\n--- sample driver versions (wifi/audio/graphics) ---");
    for device in &scan.devices {
        if let Some(driver) = &device.driver {
            let interesting = device.device_id.contains("DEV_51F1")
                || device.device_id.contains("VEN_10EC")
                || device.device_id.contains("DEV_A7A9")
                || device.device_id.contains("MDA6655")
                || device.device_id.contains("AMR1217");
            if interesting {
                println!("{}: v{} {} by {} (signed: {:?})", device.name, driver.version, driver.date, driver.provider, driver.signed);
            }
        }
    }
}
