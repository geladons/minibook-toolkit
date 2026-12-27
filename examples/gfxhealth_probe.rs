//! Live validation probe for the round-22 gfxhealth analysis — prints the
//! verdict the devices page will render, end-to-end on real machine state.

fn main() {
    println!("scanning devices (fast stage)...");
    let scan = match minibook_toolkit::devhealth::scan_fast() {
        Ok(s) => s,
        Err(e) => {
            println!("scan failed: {e}");
            std::process::exit(1);
        }
    };
    println!("enriching driver metadata...");
    let scan = minibook_toolkit::devhealth::enrich_drivers(scan);
    let report = minibook_toolkit::gfxhealth::analyze_live(&scan);
    println!("--- gfxhealth verdict ---");
    println!("panel class : {:?}", report.panel);
    println!("wu block    : {:?}", report.wu_block);
    println!("risk        : {:?}", report.risk);
    println!("driver age  : {:?} days", report.driver_age_days);
    match &report.facts {
        Some(f) => println!(
            "facts       : {} | {} | {} | {} | {}",
            f.version, f.date_raw, f.provider, f.inf, f.device_name
        ),
        None => println!("facts       : NONE — enrichment missing"),
    }
    println!("notes       : {:?}", report.notes);
}
