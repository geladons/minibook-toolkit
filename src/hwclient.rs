//! Unprivileged client for the hardware broker's ACL'd named pipe.
//!
//! The implementation is intentionally small and blocking. It must therefore
//! be used from background UI/telemetry workers, never directly on an egui
//! render thread. The broker is local and trusted, but blocking transport is
//! still treated as an error boundary rather than as a reason to touch hardware
//! from the UI process.

use crate::hwproto::{self, HwErrorCode, HwRequest, HwResponse};
#[cfg(windows)]
use crate::hwproto::{HwRequestEnvelope, HwResponseEnvelope};
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum HwClientError {
    UnsupportedPlatform,
    Io(io::Error),
    Protocol(hwproto::ProtocolError),
    Service {
        code: HwErrorCode,
        detail: String,
    },
    UnexpectedResponse,
}

impl fmt::Display for HwClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPlatform => f.write_str("hardware service is unsupported on this platform"),
            Self::Io(error) => write!(f, "hardware service IPC I/O error: {error}"),
            Self::Protocol(error) => write!(f, "hardware service IPC protocol error: {error}"),
            Self::Service { code, detail } => {
                write!(f, "hardware service rejected operation ({code:?}): {detail}")
            }
            Self::UnexpectedResponse => f.write_str("hardware service returned the wrong response shape"),
        }
    }
}

impl std::error::Error for HwClientError {}

impl From<io::Error> for HwClientError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<hwproto::ProtocolError> for HwClientError {
    fn from(value: hwproto::ProtocolError) -> Self {
        Self::Protocol(value)
    }
}

#[cfg(windows)]
fn request_roundtrip(request: HwRequest) -> Result<HwResponse, HwClientError> {
    use std::io::{Read, Write};

    let envelope = HwRequestEnvelope::new(request);
    let frame = hwproto::encode_request(&envelope)?;
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(hwproto::PIPE_NAME)?;
    pipe.write_all(&frame)?;
    pipe.flush()?;

    let mut prefix = [0_u8; 4];
    pipe.read_exact(&mut prefix)?;
    let length = hwproto::parse_frame_length(prefix)
        .ok_or(hwproto::ProtocolError::TooLarge)?;
    let mut payload = vec![0_u8; length];
    pipe.read_exact(&mut payload)?;
    let response: HwResponseEnvelope = hwproto::decode_response_payload(&payload)?;
    Ok(response.response)
}

#[cfg(not(windows))]
fn request_roundtrip(_request: HwRequest) -> Result<HwResponse, HwClientError> {
    Err(HwClientError::UnsupportedPlatform)
}

/// Send one strict whitelist request. A service-shaped error is surfaced as
/// `Service` rather than being confused with transport failure.
pub fn request(request: HwRequest) -> Result<HwResponse, HwClientError> {
    match request_roundtrip(request)? {
        HwResponse::Error { code, detail } => Err(HwClientError::Service { code, detail }),
        response => Ok(response),
    }
}

pub fn identity() -> Result<crate::hwproto::ServiceIdentity, HwClientError> {
    match request(HwRequest::GetIdentity)? {
        HwResponse::Identity { identity } => Ok(identity),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn capabilities() -> Result<crate::hwproto::ServiceCapabilities, HwClientError> {
    match request(HwRequest::GetCapabilities)? {
        HwResponse::Capabilities { capabilities } => Ok(capabilities),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn telemetry() -> Result<crate::hwproto::HardwareTelemetry, HwClientError> {
    match request(HwRequest::GetTelemetry)? {
        HwResponse::Telemetry { telemetry } => Ok(telemetry),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn rapl_state() -> Result<crate::hwproto::RaplState, HwClientError> {
    match request(HwRequest::GetRaplState)? {
        HwResponse::RaplState { state } => Ok(state),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn fan_state() -> Result<crate::hwproto::FanState, HwClientError> {
    match request(HwRequest::GetFanState)? {
        HwResponse::FanState { state } => Ok(state),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn apply_rapl_profile(
    mode: crate::hwproto::HwMode,
    profile: crate::hwproto::RaplProfileWire,
) -> Result<String, HwClientError> {
    match request(HwRequest::ApplyRaplProfile { mode, profile })? {
        HwResponse::OperationOk { detail } => Ok(detail),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn reset_rapl_to_stock() -> Result<String, HwClientError> {
    match request(HwRequest::ResetRaplToStock)? {
        HwResponse::OperationOk { detail } => Ok(detail),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

pub fn set_fan_mode(mode: crate::hwproto::FanModeWire) -> Result<String, HwClientError> {
    match request(HwRequest::SetFanMode { mode })? {
        HwResponse::OperationOk { detail } => Ok(detail),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

/// Supervised fan recovery is deliberately a separate, explicit operation —
/// the UI must never couple it to a casual click. It is the only path that
/// may clear foreign or unknown manual ownership, and only after the user
/// has confirmed no other fan tool is active.
pub fn supervised_fan_recovery() -> Result<String, HwClientError> {
    match request(HwRequest::RequestSupervisedFanRecovery)? {
        HwResponse::OperationOk { detail } => Ok(detail),
        _ => Err(HwClientError::UnexpectedResponse),
    }
}

/// Cheap reachability probe. It still uses the strict versioned protocol;
/// there is no unversioned side channel even for ping-like behavior.
pub fn reachable() -> bool {
    identity().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_platform_is_distinct_on_this_test_host_when_not_windows() {
        if cfg!(not(windows)) {
            assert!(matches!(
                request_roundtrip(HwRequest::GetIdentity),
                Err(HwClientError::UnsupportedPlatform)
            ));
        }
    }
}
