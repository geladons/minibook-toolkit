//! Live validation of the round-23 catalog client against the real Microsoft
//! Update Catalog: search -> pick -> resolve -> report. Downloads nothing;
//! the payload step is validated separately by the hash-verified machinery.

fn main() {
    println!("creating wininet session...");
    let client = match minibook_toolkit::driverfetch::CatalogClient::new() {
        Ok(c) => c,
        Err(e) => {
            println!("FATAL session: {e}");
            std::process::exit(1);
        }
    };
    let query = format!("\"{}\"", minibook_toolkit::driverfetch::STABLE_GFX_VERSION);
    println!("searching {query}...");
    let entries = match client.search(&query) {
        Ok(e) => e,
        Err(e) => {
            println!("FATAL search: {e}");
            std::process::exit(1);
        }
    };
    println!("{} entries parsed", entries.len());
    for e in entries.iter().take(4) {
        println!("  {} | {} | {}", &e.guid[..8], &e.title[..e.title.len().min(60)], e.size_raw);
    }
    let picked = match minibook_toolkit::driverfetch::pick_display_entry(
        &entries,
        minibook_toolkit::driverfetch::STABLE_GFX_VERSION,
    ) {
        Some(p) => p,
        None => {
            println!("FATAL: no display row picked");
            std::process::exit(1);
        }
    };
    println!("picked: {} ({})", picked.title, picked.guid);
    println!("resolving download...");
    let infos = match client.resolve_download(&picked.guid) {
        Ok(i) => i,
        Err(e) => {
            println!("FATAL resolve: {e}");
            std::process::exit(1);
        }
    };
    for i in &infos {
        println!("payload: {}", i.file_name);
        println!("  url: {}...", &i.url[..i.url.len().min(90)]);
        println!("  sha256: {:?}", i.sha256_base64);
    }
    println!("LIVE CHAIN OK");
}
