//! Boot-layer dead-man's switch for the EDID override — the final piece of
//! the round-17 safety redesign.
//!
//! The round-16 incident proved the circular dependency at the heart of the
//! naive design: the mechanism for undoing a broken EDID override depended
//! on the display path that the broken override destroys. Session-layer
//! self-rollback (displayunlock's verify_or_rollback) covers the driver
//! restart inside the session where the override is written. This module
//! covers the remaining window: a BOOT that happens with an unproven
//! override in place — driver init paths differ between runtime restart
//! and cold boot, so an override that survived the session can still break
//! the boot.
//!
//! The hardware service starts as SYSTEM at every boot. The rule here is
//! deliberately simple and needs no confirmation flags:
//!
//!   if an EDID override exists AND no display is attached to the desktop
//!   a settling delay after boot → the override is display-breaking garbage
//!   regardless of how it got there → remove it and restart the adapter.
//!
//! There is no legitimate reason to keep an override under whose presence
//! the machine cannot show anything. A transiently-broken-unrelated driver
//! could in theory trigger a false positive; the cost is one re-apply of
//! the unlock (two clicks), against the cost of a false negative being the
//! user's Safe-Mode nightmare. The asymmetry is intentional.

/// Delay before judging display health after service start. The display
/// stack binds within seconds on a healthy boot; the generous margin covers
/// slow driver initialization without ever approaching the minutes a user
/// would spend staring at a black screen.
pub const BOOT_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(75);

/// One evaluation of the dead-man's rule. Returns a human-readable log line
/// describing what was found and done. Elevated context is required for the
/// remediation half; the check half is read-only anywhere.
#[cfg(windows)]
pub fn evaluate_boot_health() -> String {
    let status = crate::displayunlock::status();
    if !status.override_present {
        return "displayguard: no override present — nothing to judge".to_owned();
    }
    // Same health signal the incident taught: enumeration is not enough,
    // attachment is the truth.
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
        DISPLAY_DEVICE_STATE_FLAGS,
    };
    let mut attached = false;
    for index in 0..16u32 {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, index, &mut dd, 0) };
        if !ok.as_bool() {
            break;
        }
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != DISPLAY_DEVICE_STATE_FLAGS(0) {
            attached = true;
            break;
        }
    }
    if attached {
        return "displayguard: override present and display attached — healthy".to_owned();
    }
    // Broken state: override present and nothing attached. Remove the poison
    // and restart the adapter — the service is SYSTEM, no consent needed.
    // The removal reuses the exact registry shape the helper writes.
    let Some(instance) = status.panel_instance.as_deref() else {
        return "displayguard: override present but panel instance unknown — cannot remediate".to_owned();
    };
    let params_path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    let removal = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
        .and_then(|params| {
            params
                .delete_subkey_all("EDID_OVERRIDE")
                .or_else(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
        });
    match removal {
        Ok(()) => {
            // Restart the adapter so the stock EDID path binds in this same
            // boot — no second reboot needed. PowerShell PnpDevice cmdlets,
            // same mechanism as the helper.
            let script = "Get-PnpDevice -Class Display -ErrorAction SilentlyContinue | ForEach-Object { Disable-PnpDevice -InstanceId $_.InstanceId -Confirm:$false -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 800; Enable-PnpDevice -InstanceId $_.InstanceId -Confirm:$false -ErrorAction SilentlyContinue }";
            let restarted = std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            format!(
                "displayguard: display detached under override — override REMOVED, adapter restart {}",
                if restarted { "issued" } else { "failed to launch" }
            )
        }
        Err(e) => format!(
            "displayguard: display detached under override but removal failed: {e}"
        ),
    }
}

#[cfg(not(windows))]
pub fn evaluate_boot_health() -> String {
    "displayguard: windows-only".to_owned()
}

/// Arm the boot watchdog: sleep through the settling window, then judge.
/// Intended to run on its own thread inside the hardware service.
pub fn boot_watchdog_thread(log: impl Fn(&str) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(BOOT_CHECK_DELAY);
        let line = evaluate_boot_health();
        log(&line);
    })
}
