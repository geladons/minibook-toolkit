//! Live probe: resolve this machine's serial through the CHUWI portal
//! end-to-end and print the factory download URLs. Read-only — nothing
//! is downloaded or installed. The serial is discovered from the machine
//! itself, never hardcoded — a probe committed to the repo must not carry
//! any unit's identity.

fn main() {
    #[cfg(windows)]
    {
        use minibook_toolkit::chuwiportal::live::PortalClient;
        match minibook_toolkit::chuwiportal::machine_serial()
            .and_then(|serial| {
                println!("serial discovered: <redacted len={}>", serial.len());
                PortalClient::new().and_then(|c| c.factory_downloads(&serial))
            }) {
            Ok(items) => {
                println!("portal entries resolved: {}", items.len());
                for (entry, file) in items {
                    println!("  {} -> {}", entry.name, file.url());
                }
            }
            Err(e) => println!("probe failed: {e}"),
        }
    }
    #[cfg(not(windows))]
    println!("windows-only probe");
}
