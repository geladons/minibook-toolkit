//! Final targeting validation: what the production resolution logic picks.

fn main() {
    let instances = minibook_toolkit::displayunlock::find_panel_instances();
    println!("edid-bearing instances: {instances:?}");
    let active = minibook_toolkit::displayunlock::active_panel_instance();
    println!(
        "unique present internal panel resolved: {}",
        active.is_some()
    );
}
