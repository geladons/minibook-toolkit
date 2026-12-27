//! Final targeting validation: what the production resolution logic picks.

fn main() {
    let instances = minibook_toolkit::displayunlock::find_panel_instances();
    println!("edid-bearing instances: {instances:?}");
    let active = minibook_toolkit::displayunlock::active_panel_instance();
    println!("resolved target: {active:?}");
    match &active {
        Some(a) if a.eq_ignore_ascii_case(r"MS_0000\4&370263ed&0&UID8388713") => {
            println!("CORRECT: real internal panel, ghost excluded")
        }
        Some(other) => println!("WRONG TARGET: {other}"),
        None => println!("FAILED: no target"),
    }
}
