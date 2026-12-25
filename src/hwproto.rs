//! Strict, versioned hardware-service IPC schema.
//!
//! This module is deliberately platform-independent and contains no hardware
//! I/O. It is the security boundary between the unprivileged UI and the
//! privileged broker: operations are named high-level actions, never raw EC,
//! MSR, port, SMBus, memory, device-path or shell operations. Serde's strict
//! shape validation is only the first layer; every decoded value additionally
//! passes bounded semantic validation before service dispatch or UI use.

use serde::{Deserialize, Serialize};
use std::fmt;

pub const PROTOCOL_VERSION: u16 = 1;
pub const PIPE_NAME: &str = r"\\.\pipe\minibook-toolkit-hw";
pub const MAX_FRAME_PAYLOAD: usize = 16 * 1024;
pub const MAX_TEXT_CHARS: usize = 512;
pub const MAX_LIST_ITEMS: usize = 16;

/// Stable machine-facing minibook-toolkit identity used by IPC. This intentionally
/// duplicates the tiny mode identity rather than serializing UI types across
/// a privilege boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HwMode {
    Eco,
    Normal,
    Max,
}

impl HwMode {
    pub fn as_mode(self) -> crate::mode::Mode {
        match self {
            Self::Eco => crate::mode::Mode::Eco,
            Self::Normal => crate::mode::Mode::Normal,
            Self::Max => crate::mode::Mode::Max,
        }
    }

    pub fn from_mode(mode: crate::mode::Mode) -> Self {
        match mode {
            crate::mode::Mode::Eco => Self::Eco,
            crate::mode::Mode::Normal => Self::Normal,
            crate::mode::Mode::Max => Self::Max,
        }
    }
}

/// User-configurable high-level RAPL request, in ordinary integer units.
/// The service is responsible for exact hardware-unit encoding and readback.
/// No raw MSR index/value exists anywhere in this schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplProfileWire {
    pub pl1_mw: u32,
    pub pl2_mw: u32,
    pub pl1_tau_ms: u32,
    pub pl2_tau_ms: u32,
}

impl RaplProfileWire {
    pub const MIN_PL_MW: u32 = 1_000;
    pub const MAX_PL1_MW: u32 = 45_000;
    pub const MAX_PL2_MW: u32 = 60_000;
    pub const MIN_TAU_MS: u32 = 1;
    pub const MAX_TAU_MS: u32 = 120_000;

    pub fn validate(&self) -> Result<(), ProtocolError> {
        if !(Self::MIN_PL_MW..=Self::MAX_PL1_MW).contains(&self.pl1_mw) {
            return Err(ProtocolError::Validation("pl1_mw outside supported safe range"));
        }
        if !(Self::MIN_PL_MW..=Self::MAX_PL2_MW).contains(&self.pl2_mw) {
            return Err(ProtocolError::Validation("pl2_mw outside supported safe range"));
        }
        if self.pl1_mw > self.pl2_mw {
            return Err(ProtocolError::Validation("pl1_mw must not exceed pl2_mw"));
        }
        if !(Self::MIN_TAU_MS..=Self::MAX_TAU_MS).contains(&self.pl1_tau_ms)
            || !(Self::MIN_TAU_MS..=Self::MAX_TAU_MS).contains(&self.pl2_tau_ms)
        {
            return Err(ProtocolError::Validation("tau outside supported range"));
        }
        Ok(())
    }
}

/// Named fan policy classes. Raw duty cannot be supplied over IPC; duty
/// mapping and ramping are service-internal policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanModeWire {
    Auto,
    Quiet,
    Balanced,
    Performance,
    /// Round-12 advanced control: a user-shaped two-anchor linear curve,
    /// validated against the same write whitelist and temperature sanity
    /// band as the named presets before it ever reaches hardware. The
    /// controller's safety machinery (ramping, readback verification,
    /// thermal-emergency override, fail-closed release) applies unchanged —
    /// custom shape, identical contract.
    Custom {
        low_temp_centic: i32,
        low_duty: u8,
        high_temp_centic: i32,
        high_duty: u8,
    },
    /// Round-12 advanced control: a fixed duty hold. Represented as a
    /// degenerate flat curve so every invariant of the curve pipeline
    /// holds; the emergency override still wins above the thermal
    /// threshold — manual never means unsafe.
    Manual { duty: u8 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum HwRequest {
    GetIdentity,
    GetCapabilities,
    GetTelemetry,
    GetRaplState,
    ApplyRaplProfile {
        mode: HwMode,
        profile: RaplProfileWire,
    },
    ResetRaplToStock,
    GetFanState,
    SetFanMode {
        mode: FanModeWire,
    },
    /// Explicitly user-initiated recovery path for a recognized stale/owned
    /// manual-fan marker. This is not a general "force EC write" operation:
    /// the service still validates hardware profile and attribution and only
    /// clears the one documented manual bit after read-modify-write checks.
    RequestSupervisedFanRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityState {
    Available,
    Unavailable,
    Disabled,
    NotProbed,
    Error,
}

impl Default for CapabilityState {
    fn default() -> Self {
        Self::NotProbed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub state: CapabilityState,
    pub detail: String,
}

impl Capability {
    pub fn new(state: CapabilityState, detail: impl Into<String>) -> Self {
        Self {
            state,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceIdentity {
    pub service_name: String,
    pub service_version: String,
    pub protocol_version: u16,
    pub hardware_profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ServiceCapabilities {
    pub pawnio_device: Capability,
    pub msr_module: Capability,
    pub ec_module: Capability,
    pub rapl_control: Capability,
    pub fan_read: Capability,
    pub fan_control: Capability,
    pub keyboard_backlight: Capability,
    pub throttlestop_active: bool,
    pub conflicts: Vec<String>,
}

/// Integer telemetry keeps the protocol exact. UI code converts centi-degrees
/// or milliwatts to display units and never has to infer precision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct HardwareTelemetry {
    pub unix_ms: i64,
    pub cpu_package_centic: Option<i32>,
    pub ec_cpu_c: Option<u8>,
    pub fan_rpm: Option<u32>,
    pub fan_duty_raw: Option<u8>,
    pub package_power_mw: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplDecodedLimit {
    pub enabled: bool,
    pub clamping: bool,
    pub limit_mw: u32,
    pub tau_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplState {
    /// Raw hardware scaling is exposed as shifts, not as an invitation to
    /// write raw values. It is required to interpret vendor tooling honestly.
    pub power_unit_shift: u8,
    pub time_unit_shift: u8,
    pub pl1: Option<RaplDecodedLimit>,
    pub pl2: Option<RaplDecodedLimit>,
    pub locked: bool,
    pub stock_captured: bool,
    pub active_mode: Option<HwMode>,
    pub applied_profile: Option<RaplProfileWire>,
    pub readback_matches: Option<bool>,
    pub conflict_detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanControlState {
    Automatic,
    OwnedManual,
    ForeignOrUnknownManual,
    RecoveryPending,
    Unsupported,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FanState {
    pub control_state: FanControlState,
    pub requested_mode: FanModeWire,
    pub duty_raw: Option<u8>,
    pub rpm: Option<u32>,
    pub temperature_centic: Option<i32>,
    pub heartbeat_age_ms: Option<u32>,
    pub marker_present: bool,
    pub marker_is_ours: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HwErrorCode {
    UnsupportedVersion,
    MalformedRequest,
    ValidationFailed,
    Unsupported,
    Disabled,
    Unavailable,
    HardwareAbsent,
    Conflict,
    Busy,
    Timeout,
    Io,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum HwResponse {
    Identity {
        identity: ServiceIdentity,
    },
    Capabilities {
        capabilities: ServiceCapabilities,
    },
    Telemetry {
        telemetry: HardwareTelemetry,
    },
    RaplState {
        state: RaplState,
    },
    FanState {
        state: FanState,
    },
    OperationOk {
        detail: String,
    },
    Error {
        code: HwErrorCode,
        detail: String,
    },
}

impl HwResponse {
    pub fn error(code: HwErrorCode, detail: impl Into<String>) -> Self {
        Self::Error {
            code,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HwRequestEnvelope {
    pub version: u16,
    pub request: HwRequest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HwResponseEnvelope {
    pub version: u16,
    pub response: HwResponse,
}

impl HwRequestEnvelope {
    pub fn new(request: HwRequest) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request,
        }
    }
}

impl HwResponseEnvelope {
    pub fn new(response: HwResponse) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            response,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    TooLarge,
    Malformed,
    UnsupportedVersion(u16),
    Validation(&'static str),
    Serialize,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("frame exceeds protocol size bound"),
            Self::Malformed => f.write_str("frame does not match the strict IPC schema"),
            Self::UnsupportedVersion(version) => write!(f, "unsupported IPC version {version}"),
            Self::Validation(reason) => f.write_str(reason),
            Self::Serialize => f.write_str("failed to serialize IPC message"),
        }
    }
}

impl std::error::Error for ProtocolError {}

pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtocolError> {
    let payload = serde_json::to_vec(value).map_err(|_| ProtocolError::Serialize)?;
    if payload.len() > MAX_FRAME_PAYLOAD || payload.len() > u32::MAX as usize {
        return Err(ProtocolError::TooLarge);
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

fn decode_json<T: for<'de> Deserialize<'de>>(payload: &[u8]) -> Result<T, ProtocolError> {
    if payload.len() > MAX_FRAME_PAYLOAD {
        return Err(ProtocolError::TooLarge);
    }
    serde_json::from_slice(payload).map_err(|_| ProtocolError::Malformed)
}

fn bounded_text(value: &str) -> Result<(), ProtocolError> {
    if value.chars().count() > MAX_TEXT_CHARS {
        Err(ProtocolError::Validation("IPC text field exceeds bound"))
    } else {
        Ok(())
    }
}

fn bounded_list(values: &[String]) -> Result<(), ProtocolError> {
    if values.len() > MAX_LIST_ITEMS {
        return Err(ProtocolError::Validation("IPC list exceeds bound"));
    }
    for value in values {
        bounded_text(value)?;
    }
    Ok(())
}

fn validate_capability(capability: &Capability) -> Result<(), ProtocolError> {
    bounded_text(&capability.detail)
}

pub fn validate_request(envelope: &HwRequestEnvelope) -> Result<(), ProtocolError> {
    if envelope.version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(envelope.version));
    }
    match &envelope.request {
        HwRequest::ApplyRaplProfile { profile, .. } => profile.validate()?,
        _ => {}
    }
    Ok(())
}

pub fn validate_response(envelope: &HwResponseEnvelope) -> Result<(), ProtocolError> {
    if envelope.version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(envelope.version));
    }
    match &envelope.response {
        HwResponse::Identity { identity } => {
            bounded_text(&identity.service_name)?;
            bounded_text(&identity.service_version)?;
            bounded_text(&identity.hardware_profile)?;
            if identity.protocol_version != PROTOCOL_VERSION {
                return Err(ProtocolError::Validation("identity protocol mismatch"));
            }
        }
        HwResponse::Capabilities { capabilities } => {
            validate_capability(&capabilities.pawnio_device)?;
            validate_capability(&capabilities.msr_module)?;
            validate_capability(&capabilities.ec_module)?;
            validate_capability(&capabilities.rapl_control)?;
            validate_capability(&capabilities.fan_read)?;
            validate_capability(&capabilities.fan_control)?;
            validate_capability(&capabilities.keyboard_backlight)?;
            bounded_list(&capabilities.conflicts)?;
        }
        HwResponse::Telemetry { telemetry } => {
            if let Some(temp) = telemetry.cpu_package_centic {
                if !(-40_000..=150_000).contains(&temp) {
                    return Err(ProtocolError::Validation("CPU temperature outside sanity bound"));
                }
            }
            // fan_duty_raw is u8 feedback telemetry, not a write request.
            // Firmware automatic duties below the validated manual minimum are
            // possible and must be reported honestly rather than rejected as
            // if telemetry itself were a bounded write value.
        }
        HwResponse::RaplState { state } => {
            if let Some(profile) = state.applied_profile {
                profile.validate()?;
            }
            bounded_text(&state.conflict_detail)?;
        }
        HwResponse::FanState { state } => {
            // Raw duty feedback is u8 telemetry. The write whitelist is
            // enforced in the backend's named control operations; automatic
            // firmware feedback outside that write range must remain visible.
            bounded_text(&state.detail)?;
        }
        HwResponse::OperationOk { detail } | HwResponse::Error { detail, .. } => {
            bounded_text(detail)?;
        }
    }
    Ok(())
}

pub fn decode_request_payload(payload: &[u8]) -> Result<HwRequestEnvelope, ProtocolError> {
    let envelope: HwRequestEnvelope = decode_json(payload)?;
    validate_request(&envelope)?;
    Ok(envelope)
}

pub fn encode_request(envelope: &HwRequestEnvelope) -> Result<Vec<u8>, ProtocolError> {
    validate_request(envelope)?;
    encode_frame(envelope)
}

pub fn decode_response_payload(payload: &[u8]) -> Result<HwResponseEnvelope, ProtocolError> {
    let envelope: HwResponseEnvelope = decode_json(payload)?;
    validate_response(&envelope)?;
    Ok(envelope)
}

pub fn encode_response(envelope: &HwResponseEnvelope) -> Result<Vec<u8>, ProtocolError> {
    validate_response(envelope)?;
    encode_frame(envelope)
}

/// Parse the fixed little-endian frame length. Returning Option keeps transport
/// code explicit instead of hiding malformed lengths inside IO errors.
pub fn parse_frame_length(prefix: [u8; 4]) -> Option<usize> {
    let length = u32::from_le_bytes(prefix) as usize;
    if length == 0 || length > MAX_FRAME_PAYLOAD {
        None
    } else {
        Some(length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> RaplProfileWire {
        RaplProfileWire {
            pl1_mw: 8_000,
            pl2_mw: 15_000,
            pl1_tau_ms: 28_000,
            pl2_tau_ms: 10,
        }
    }

    #[test]
    fn request_roundtrip_and_shape_are_stable() {
        let envelope = HwRequestEnvelope::new(HwRequest::GetTelemetry);
        let frame = encode_request(&envelope).unwrap();
        let length = parse_frame_length(frame[..4].try_into().unwrap()).unwrap();
        assert_eq!(length + 4, frame.len());
        let decoded = decode_request_payload(&frame[4..]).unwrap();
        assert_eq!(decoded, envelope);
        let json = serde_json::to_string(&envelope).unwrap();
        assert_eq!(json, r#"{"version":1,"request":{"op":"get_telemetry"}}"#);
    }

    #[test]
    fn unknown_or_arbitrary_hardware_operation_is_schema_impossible() {
        let malicious = br#"{"version":1,"request":{"op":"write_ec","offset":75,"value":0}}"#;
        assert_eq!(
            decode_request_payload(malicious),
            Err(ProtocolError::Malformed)
        );
        let raw_msr = br#"{"version":1,"request":{"op":"write_msr","msr":1552,"value":1}}"#;
        assert_eq!(
            decode_request_payload(raw_msr),
            Err(ProtocolError::Malformed)
        );
    }

    #[test]
    fn extra_fields_are_rejected_not_ignored() {
        let payload = br#"{"version":1,"request":{"op":"get_telemetry"},"unexpected":1}"#;
        assert_eq!(
            decode_request_payload(payload),
            Err(ProtocolError::Malformed)
        );
        let payload = br#"{"version":1,"request":{"op":"set_fan_mode","mode":"quiet","duty":32}}"#;
        assert_eq!(
            decode_request_payload(payload),
            Err(ProtocolError::Malformed)
        );
    }

    #[test]
    fn version_mismatch_is_explicit() {
        let payload = br#"{"version":99,"request":{"op":"get_telemetry"}}"#;
        assert_eq!(
            decode_request_payload(payload),
            Err(ProtocolError::UnsupportedVersion(99))
        );
    }

    #[test]
    fn rapl_profile_validation_is_strict() {
        assert!(profile().validate().is_ok());
        let mut inverted = profile();
        inverted.pl1_mw = inverted.pl2_mw + 1;
        assert!(inverted.validate().is_err());
        let mut too_small = profile();
        too_small.pl1_mw = 999;
        assert!(too_small.validate().is_err());
        let mut huge_tau = profile();
        huge_tau.pl1_tau_ms = RaplProfileWire::MAX_TAU_MS + 1;
        assert!(huge_tau.validate().is_err());
    }

    #[test]
    fn apply_profile_roundtrips() {
        let envelope = HwRequestEnvelope::new(HwRequest::ApplyRaplProfile {
            mode: HwMode::Eco,
            profile: profile(),
        });
        let frame = encode_request(&envelope).unwrap();
        let decoded = decode_request_payload(&frame[4..]).unwrap();
        assert_eq!(decoded, envelope);
    }

    #[test]
    fn low_automatic_fan_duty_feedback_is_valid_telemetry_not_a_write() {
        let state = FanState {
            control_state: FanControlState::Automatic,
            requested_mode: FanModeWire::Auto,
            duty_raw: Some(20),
            rpm: None,
            temperature_centic: None,
            heartbeat_age_ms: None,
            marker_present: false,
            marker_is_ours: false,
            detail: String::new(),
        };
        let envelope = HwResponseEnvelope::new(HwResponse::FanState { state });
        assert!(validate_response(&envelope).is_ok());

        let telemetry = HardwareTelemetry {
            fan_duty_raw: Some(20),
            ..HardwareTelemetry::default()
        };
        let envelope = HwResponseEnvelope::new(HwResponse::Telemetry { telemetry });
        assert!(validate_response(&envelope).is_ok());
    }

    #[test]
    fn frame_length_bound_rejects_zero_and_oversize() {
        assert_eq!(parse_frame_length(0_u32.to_le_bytes()), None);
        assert_eq!(
            parse_frame_length((MAX_FRAME_PAYLOAD as u32 + 1).to_le_bytes()),
            None
        );
        assert_eq!(
            parse_frame_length((MAX_FRAME_PAYLOAD as u32).to_le_bytes()),
            Some(MAX_FRAME_PAYLOAD)
        );
    }

    #[test]
    fn oversized_error_text_is_rejected() {
        let envelope = HwResponseEnvelope::new(HwResponse::error(
            HwErrorCode::Internal,
            "x".repeat(MAX_TEXT_CHARS + 1),
        ));
        assert!(matches!(validate_response(&envelope), Err(_)));
    }
}
