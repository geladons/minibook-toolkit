//! Validation-only immediate hibernation trigger using the product's
//! `sleepcontrol` path. Keeping this as a separate example lets escalation
//! tests choose hibernation without the extra wake timers embedded in the
//! earlier wake-timer probe.

fn main() {
    match minibook_toolkit::sleepcontrol::hibernate_now() {
        Ok(()) => println!("hibernate_now returned successfully"),
        Err(err) => {
            eprintln!("hibernate_now failed: {err}");
            std::process::exit(1);
        }
    }
}
