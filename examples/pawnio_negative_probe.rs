//! Elevated PawnIO signature-enforcement probe (negative qualification test).
//!
//! This probe is part of phase-1 qualification and must run elevated because
//! the PawnIO device object is ACL'd to SYSTEM/Administrators. It performs
//! **no hardware access at all**: loading a module only instantiates the
//! signed driver's VM, and upstream module `main()` bodies are empty
//! status returns. No `ioctl_*` function is ever executed here, so no port,
//! MSR or EC transaction occurs.
//!
//! What it proves or disproves, with exact NTSTATUS evidence:
//!
//! 1. a random garbage blob is rejected (format and/or signature);
//! 2. a pristine upstream-signed blob loads successfully (positive control,
//!    proving rejection above is not a broken-loader artifact);
//! 3. the same signed blob with one payload bit flipped is rejected, which
//!    is the strongest available evidence that the RSA signature is actually
//!    enforced over the whole blob rather than only the format being checked.

#[cfg(windows)]
fn run() -> Result<String, String> {
    use minibook_toolkit::pawnio::{LPC_ACPI_EC_MODULE, PawnIoDevice, read_validated_module};

    let mut lines = Vec::new();

    let version_device = PawnIoDevice::open().map_err(|error| {
        format!("cannot open PawnIO device (is this probe elevated and the driver running?): {error}")
    })?;
    let version = version_device
        .driver_version()
        .map_err(|error| format!("driver version query failed: {error}"))?;
    lines.push(format!("driver_version=0x{version:06X}"));
    drop(version_device);

    // 1. Garbage blob must be rejected. Deterministic content, no randomness.
    let garbage: Vec<u8> = (0_u32..512).map(|i| (i % 251) as u8 ^ 0x5A).collect();
    let garbage_device = PawnIoDevice::open().map_err(|error| error.to_string())?;
    match garbage_device.load_module(&garbage) {
        Ok(()) => lines.push("garbage_blob_load=ACCEPTED (unexpected; signature enforcement absent)".to_owned()),
        Err(error) => lines.push(format!("garbage_blob_load=rejected ({error})")),
    }

    // Locate the pinned signed module exactly as the backend does.
    let module_dir = minibook_toolkit::hwbackend::default_module_directory();
    let blob = read_validated_module(&module_dir, LPC_ACPI_EC_MODULE)
        .map_err(|error| format!("pinned module unreadable in {}: {error}", module_dir.display()))?;

    // 2. Positive control: the pristine signed blob must load.
    let signed_device = PawnIoDevice::open().map_err(|error| error.to_string())?;
    match signed_device.load_module(&blob) {
        Ok(()) => lines.push("pristine_signed_blob_load=accepted (positive control)".to_owned()),
        Err(error) => lines.push(format!(
            "pristine_signed_blob_load=REJECTED ({error}); driver/installation is not usable"
        )),
    }

    // 3. One flipped bit deep inside the signed blob must be rejected.
    let mut corrupted = blob.clone();
    let midpoint = corrupted.len() / 2;
    corrupted[midpoint] ^= 0x01;
    let corrupted_device = PawnIoDevice::open().map_err(|error| error.to_string())?;
    match corrupted_device.load_module(&corrupted) {
        Ok(()) => lines.push(
            "bitflipped_signed_blob_load=ACCEPTED (CRITICAL: signature is not enforced over the blob)"
                .to_owned(),
        ),
        Err(error) => lines.push(format!("bitflipped_signed_blob_load=rejected ({error})")),
    }

    Ok(lines.join("\n"))
}

#[cfg(not(windows))]
fn run() -> Result<String, String> {
    Err("pawnio_negative_probe is a Windows-only qualification tool".to_owned())
}

fn main() {
    match run() {
        Ok(report) => println!("{report}"),
        Err(error) => {
            println!("probe_error={error}");
            std::process::exit(1);
        }
    }
}
