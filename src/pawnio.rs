//! Independent user-mode client for the signed PawnIO device IOCTL interface.
//!
//! minibook-toolkit deliberately does **not** link or load PawnIOLib. The only
//! interaction with the GPL-licensed driver is through its documented device
//! IOCTL boundary, using independently implemented wire-format code here.
//!
//! This module is low-level plumbing, not an IPC surface. The privileged
//! backend exposes only named high-level operations and uses this client for
//! exactly two pinned upstream-signed modules: `LpcACPIEC.bin` and
//! `IntelMSR.bin`.

use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Path, PathBuf};

pub const PAWNIO_DEVICE_TYPE: u32 = 41_394;
pub const IOCTL_METHOD_BUFFERED: u32 = 0;
pub const FILE_ANY_ACCESS: u32 = 0;
pub const FN_NAME_LENGTH: usize = 32;
pub const MAX_MODULE_BLOB_BYTES: u64 = 1024 * 1024;
pub const MAX_EXECUTE_WORDS: usize = 64;

pub const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

pub const IOCTL_PIO_LOAD_BINARY: u32 = ctl_code(
    PAWNIO_DEVICE_TYPE,
    0x821,
    IOCTL_METHOD_BUFFERED,
    FILE_ANY_ACCESS,
);
pub const IOCTL_PIO_EXECUTE_FN: u32 = ctl_code(
    PAWNIO_DEVICE_TYPE,
    0x841,
    IOCTL_METHOD_BUFFERED,
    FILE_ANY_ACCESS,
);
pub const IOCTL_PIO_VERSION: u32 = ctl_code(
    PAWNIO_DEVICE_TYPE,
    0x861,
    IOCTL_METHOD_BUFFERED,
    FILE_ANY_ACCESS,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleValidationError {
    TooLarge { actual: u64, maximum: u64 },
    HashMismatch { expected: String, actual: String },
    Io { path: PathBuf, detail: String },
}

impl fmt::Display for ModuleValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { actual, maximum } => write!(
                f,
                "module blob is {actual} bytes, exceeding the fixed {maximum}-byte bound"
            ),
            Self::HashMismatch { expected, actual } => write!(
                f,
                "module SHA-256 mismatch: expected {expected}, got {actual}"
            ),
            Self::Io { path, detail } => {
                write!(f, "failed to read module {}: {detail}", path.display())
            }
        }
    }
}

impl std::error::Error for ModuleValidationError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedModuleSpec {
    pub file_name: &'static str,
    pub sha256: [u8; 32],
    pub upstream_version: &'static str,
}

pub const INTEL_MSR_MODULE: SignedModuleSpec = SignedModuleSpec {
    file_name: "IntelMSR.bin",
    sha256: [
        0x30, 0xa5, 0xa3, 0x02, 0x28, 0x3d, 0xe1, 0xe0,
        0x80, 0xdf, 0xee, 0x99, 0xe6, 0x86, 0xec, 0xa9,
        0x1d, 0x7e, 0x53, 0xe9, 0x11, 0x09, 0x5c, 0xb9,
        0x1a, 0x32, 0x0f, 0xb9, 0x61, 0xf1, 0xce, 0x12,
    ],
    upstream_version: "pawnio-modules-0.2.12",
};

pub const LPC_ACPI_EC_MODULE: SignedModuleSpec = SignedModuleSpec {
    file_name: "LpcACPIEC.bin",
    sha256: [
        0xc3, 0x8f, 0xd1, 0x16, 0xe7, 0xaf, 0xf4, 0xd1,
        0xfd, 0xb0, 0xa4, 0x94, 0xe2, 0x96, 0xbe, 0x0a,
        0x67, 0x08, 0xe5, 0xa2, 0x2f, 0xc7, 0x2f, 0x14,
        0x58, 0x74, 0x42, 0xfb, 0x7f, 0x8f, 0x79, 0x06,
    ],
    upstream_version: "pawnio-modules-0.2.12",
};

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn hex_bytes(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn validate_module_blob(
    spec: SignedModuleSpec,
    blob: &[u8],
) -> Result<(), ModuleValidationError> {
    if blob.len() as u64 > MAX_MODULE_BLOB_BYTES {
        return Err(ModuleValidationError::TooLarge {
            actual: blob.len() as u64,
            maximum: MAX_MODULE_BLOB_BYTES,
        });
    }
    let digest = Sha256::digest(blob);
    if digest.as_slice() != spec.sha256 {
        return Err(ModuleValidationError::HashMismatch {
            expected: hex_bytes(&spec.sha256),
            actual: sha256_hex(blob),
        });
    }
    Ok(())
}

/// Read and hash-pin one upstream-signed module. The driver still performs
/// its own signature enforcement; this pin prevents accidentally deploying a
/// different upstream revision or a corrupted/local modified blob.
pub fn read_validated_module(
    directory: &Path,
    spec: SignedModuleSpec,
) -> Result<Vec<u8>, ModuleValidationError> {
    let path = directory.join(spec.file_name);
    let metadata = std::fs::metadata(&path).map_err(|error| ModuleValidationError::Io {
        path: path.clone(),
        detail: error.to_string(),
    })?;
    if metadata.len() > MAX_MODULE_BLOB_BYTES {
        return Err(ModuleValidationError::TooLarge {
            actual: metadata.len(),
            maximum: MAX_MODULE_BLOB_BYTES,
        });
    }
    let blob = std::fs::read(&path).map_err(|error| ModuleValidationError::Io {
        path: path.clone(),
        detail: error.to_string(),
    })?;
    validate_module_blob(spec, &blob)?;
    Ok(blob)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecuteInputError {
    NameTooLong,
    TooManyInputWords,
}

/// Build the exact execute-input frame: a zero-padded 32-byte ASCII function
/// name followed by little-endian u64 input cells. This is a wire-format fact
/// of the device interface, implemented independently in Rust.
pub fn build_execute_input(name: &str, inputs: &[u64]) -> Result<Vec<u8>, ExecuteInputError> {
    if name.len() >= FN_NAME_LENGTH || !name.is_ascii() {
        return Err(ExecuteInputError::NameTooLong);
    }
    if inputs.len() > MAX_EXECUTE_WORDS {
        return Err(ExecuteInputError::TooManyInputWords);
    }
    let mut frame = vec![0_u8; FN_NAME_LENGTH + inputs.len() * 8];
    frame[..name.len()].copy_from_slice(name.as_bytes());
    for (index, value) in inputs.iter().enumerate() {
        let start = FN_NAME_LENGTH + index * 8;
        frame[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    Ok(frame)
}

pub fn decode_execute_output(bytes: &[u8]) -> Option<Vec<u64>> {
    if bytes.len() % 8 != 0 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(8)
            .map(|chunk| u64::from_le_bytes(chunk.try_into().expect("chunks_exact u64")))
            .collect(),
    )
}

#[cfg(windows)]
mod windows_imp {
    use super::*;
    use std::ffi::c_void;
    use std::fmt;
    use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows::Wdk::Storage::FileSystem::{NtCreateEvent, NtOpenFile};
    use windows::Wdk::System::IO::NtDeviceIoControlFile;
    use windows::Wdk::System::Threading::NtWaitForSingleObject;
    use windows::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, GENERIC_READ, GENERIC_WRITE,
        HANDLE, NTSTATUS, STATUS_PENDING, UNICODE_STRING,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    use windows::Win32::System::Kernel::NotificationEvent;
    use windows::Win32::System::Threading::{GetCurrentProcess, EVENT_ALL_ACCESS};
    use windows::core::PWSTR;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NtStatusError {
        pub operation: &'static str,
        pub status: i32,
    }

    impl fmt::Display for NtStatusError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                f,
                "{} failed with NTSTATUS 0x{:08X}",
                self.operation, self.status
            )
        }
    }

    impl std::error::Error for NtStatusError {}

    fn nt_error(operation: &'static str, status: NTSTATUS) -> NtStatusError {
        NtStatusError {
            operation,
            status: status.0,
        }
    }

    fn nt_success(status: NTSTATUS) -> bool {
        status.0 >= 0
    }

    struct KernelHandle(HANDLE);

    impl Drop for KernelHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    /// One PawnIO executor handle. The driver binds one loaded VM/module to
    /// each open file object, so IntelMSR and LpcACPIEC require separate opens.
    pub struct PawnIoDevice {
        handle: KernelHandle,
    }

    // A Windows kernel file handle is an owning process resource rather than a
    // borrowed memory pointer. The backend additionally serializes all use.
    unsafe impl Send for PawnIoDevice {}

    impl PawnIoDevice {
        pub fn open() -> Result<Self, NtStatusError> {
            let device_path = "\\Device\\PawnIO";
            let mut wide: Vec<u16> = device_path
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let byte_len = ((wide.len() - 1) * 2) as u16;
            let object_name = UNICODE_STRING {
                Length: byte_len,
                MaximumLength: byte_len + 2,
                Buffer: PWSTR(wide.as_mut_ptr()),
            };
            let attributes = OBJECT_ATTRIBUTES {
                Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: HANDLE::default(),
                ObjectName: &object_name,
                Attributes: windows::Win32::Foundation::OBJECT_ATTRIBUTE_FLAGS(0),
                SecurityDescriptor: std::ptr::null(),
                SecurityQualityOfService: std::ptr::null(),
            };
            let mut handle = HANDLE::default();
            let mut iosb = IO_STATUS_BLOCK::default();
            let status = unsafe {
                NtOpenFile(
                    &mut handle,
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    &attributes,
                    &mut iosb,
                    (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
                    0,
                )
            };
            if !nt_success(status) {
                return Err(nt_error("NtOpenFile(\\Device\\PawnIO)", status));
            }
            Ok(Self {
                handle: KernelHandle(handle),
            })
        }

        fn synchronous_ioctl(
            &self,
            control_code: u32,
            input: Option<&[u8]>,
            output: Option<&mut [u8]>,
        ) -> Result<usize, NtStatusError> {
            let mut raw_event = HANDLE::default();
            let event_status = unsafe {
                NtCreateEvent(
                    &mut raw_event,
                    EVENT_ALL_ACCESS.0,
                    None,
                    NotificationEvent,
                    false,
                )
            };
            if !nt_success(event_status) {
                return Err(nt_error("NtCreateEvent", event_status));
            }
            let event = KernelHandle(raw_event);
            let mut iosb = IO_STATUS_BLOCK::default();
            let input_len = input.map_or(0, |bytes| bytes.len());
            let output_len = output.as_ref().map_or(0, |bytes| bytes.len());
            if input_len > u32::MAX as usize || output_len > u32::MAX as usize {
                return Err(NtStatusError {
                    operation: "IOCTL size validation",
                    status: -1,
                });
            }
            let input_ptr = input.map_or(std::ptr::null(), |bytes| {
                bytes.as_ptr() as *const c_void
            });
            let output_ptr = output.as_ref().map_or(std::ptr::null_mut(), |bytes| {
                bytes.as_ptr() as *mut c_void
            });
            let mut status = unsafe {
                NtDeviceIoControlFile(
                    self.handle.0,
                    Some(event.0),
                    None,
                    None,
                    &mut iosb,
                    control_code,
                    (input_len != 0).then_some(input_ptr),
                    input_len as u32,
                    (output_len != 0).then_some(output_ptr),
                    output_len as u32,
                )
            };
            if status == STATUS_PENDING {
                let wait_status = unsafe {
                    NtWaitForSingleObject(event.0, false, std::ptr::null_mut())
                };
                if nt_success(wait_status) {
                    status = unsafe { iosb.Anonymous.Status };
                } else {
                    return Err(nt_error("NtWaitForSingleObject(PawnIO ioctl)", wait_status));
                }
            }
            if !nt_success(status) {
                return Err(nt_error("PawnIO device IOCTL", status));
            }
            Ok(iosb.Information)
        }

        pub fn driver_version(&self) -> Result<u32, NtStatusError> {
            let mut out = [0_u8; 4];
            let written = self.synchronous_ioctl(IOCTL_PIO_VERSION, None, Some(&mut out))?;
            if written != 4 {
                return Err(NtStatusError {
                    operation: "PawnIO version output validation",
                    status: -2,
                });
            }
            Ok(u32::from_le_bytes(out))
        }

        pub fn load_module(&self, blob: &[u8]) -> Result<(), NtStatusError> {
            self.synchronous_ioctl(IOCTL_PIO_LOAD_BINARY, Some(blob), None)?;
            Ok(())
        }

        /// Duplicate the handle within this process. Both clones reference
        /// the SAME underlying file object — and therefore the same loaded
        /// module binding — so no module reload occurs and no second driver-
        /// side VM instance appears. Used to give independent bounded
        /// consumers (fan control vs telemetry) their own handle lifetime
        /// without violating the one-module-per-open-file-object driver model.
        /// Concurrent use remains serialized by the backend-wide mutex.
        pub fn try_clone(&self) -> Result<Self, NtStatusError> {
            let mut target = HANDLE::default();
            unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    self.handle.0,
                    GetCurrentProcess(),
                    &mut target,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                )
            }
            .map_err(|_| NtStatusError {
                operation: "DuplicateHandle(PawnIO device)",
                status: -7,
            })?;
            Ok(Self {
                handle: KernelHandle(target),
            })
        }

        pub fn execute(
            &self,
            name: &str,
            inputs: &[u64],
            output_words: usize,
        ) -> Result<Vec<u64>, NtStatusError> {
            if output_words > MAX_EXECUTE_WORDS {
                return Err(NtStatusError {
                    operation: "execute output bound validation",
                    status: -3,
                });
            }
            let input = build_execute_input(name, inputs).map_err(|_| NtStatusError {
                operation: "execute input validation",
                status: -4,
            })?;
            let mut output = vec![0_u8; output_words * 8];
            let written = self.synchronous_ioctl(
                IOCTL_PIO_EXECUTE_FN,
                Some(&input),
                Some(&mut output),
            )?;
            if written % 8 != 0 || written > output.len() {
                return Err(NtStatusError {
                    operation: "execute output size validation",
                    status: -5,
                });
            }
            output.truncate(written);
            decode_execute_output(&output).ok_or(NtStatusError {
                operation: "execute output decode",
                status: -6,
            })
        }
    }
}

#[cfg(windows)]
pub use windows_imp::{NtStatusError, PawnIoDevice};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers_match_device_interface_facts() {
        assert_eq!(IOCTL_PIO_LOAD_BINARY, 0xA1B2_2084);
        assert_eq!(IOCTL_PIO_EXECUTE_FN, 0xA1B2_2104);
        assert_eq!(IOCTL_PIO_VERSION, 0xA1B2_2184);
    }

    #[test]
    fn execute_input_is_zero_padded_ascii_name_plus_le_cells() {
        let frame = build_execute_input("ioctl_pio_read", &[0x62, 0x1122_3344_5566_7788]).unwrap();
        assert_eq!(frame.len(), 48);
        assert_eq!(&frame[..14], b"ioctl_pio_read");
        assert_eq!(frame[14..32], [0_u8; 18]);
        assert_eq!(&frame[32..40], &0x62_u64.to_le_bytes());
        assert_eq!(
            &frame[40..48],
            &0x1122_3344_5566_7788_u64.to_le_bytes()
        );
    }

    #[test]
    fn execute_input_rejects_long_or_nonascii_names() {
        assert_eq!(
            build_execute_input(&"x".repeat(32), &[]),
            Err(ExecuteInputError::NameTooLong)
        );
        assert_eq!(
            build_execute_input("ioctl_€", &[]),
            Err(ExecuteInputError::NameTooLong)
        );
    }

    #[test]
    fn output_decoder_requires_whole_u64_cells() {
        assert_eq!(decode_execute_output(&1_u64.to_le_bytes()), Some(vec![1]));
        assert_eq!(decode_execute_output(&[0, 1, 2]), None);
    }

    #[test]
    fn module_hash_pin_rejects_corruption() {
        let mut blob = vec![0_u8; 64];
        blob[0] = 1;
        assert!(matches!(
            validate_module_blob(LPC_ACPI_EC_MODULE, &blob),
            Err(ModuleValidationError::HashMismatch { .. })
        ));
    }
}
