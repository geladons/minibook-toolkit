//! Hardware broker core: request routing and backend contract.
//!
//! This module contains no operating-system or driver I/O. Its important
//! property is centralization: every IPC operation is dispatched through one
//! whitelist match, so adding a transport feature can never accidentally add
//! a raw hardware operation.

use crate::hwproto::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError {
    pub code: HwErrorCode,
    pub detail: String,
}

impl BackendError {
    pub fn new(code: HwErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }

    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self::new(HwErrorCode::Unsupported, detail)
    }

    pub fn unavailable(detail: impl Into<String>) -> Self {
        Self::new(HwErrorCode::Unavailable, detail)
    }

    pub fn disabled(detail: impl Into<String>) -> Self {
        Self::new(HwErrorCode::Disabled, detail)
    }
}

pub type BackendResult<T> = Result<T, BackendError>;

/// Privileged backend contract. Implementations are serialized behind one
/// mutex by the service runtime. This is deliberate: multi-step EC and RAPL
/// read-modify-write sequences must never race even across independent IPC
/// clients.
pub trait HardwareBackend: Send {
    fn identity(&mut self) -> ServiceIdentity {
        ServiceIdentity {
            service_name: "minibook-toolkit-hw".to_owned(),
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: PROTOCOL_VERSION,
            hardware_profile: "unprobed".to_owned(),
        }
    }

    fn capabilities(&mut self) -> BackendResult<ServiceCapabilities>;
    fn telemetry(&mut self) -> BackendResult<HardwareTelemetry>;
    fn rapl_state(&mut self) -> BackendResult<RaplState>;
    fn apply_rapl_profile(
        &mut self,
        mode: HwMode,
        profile: RaplProfileWire,
    ) -> BackendResult<String>;
    fn reset_rapl_to_stock(&mut self) -> BackendResult<String>;
    fn fan_state(&mut self) -> BackendResult<FanState>;
    fn set_fan_mode(&mut self, mode: FanModeWire) -> BackendResult<String>;
    fn supervised_fan_recovery(&mut self) -> BackendResult<String>;

    /// Fast, direct power-transition hook. Implementations must bound their
    /// work independently of IPC ordering because service power events have a
    /// strict time budget. The default is correct for backends that never own
    /// manual hardware state.
    fn prepare_for_power_transition(&mut self) {}

    /// Post-resume maintenance hook for state the backend owns. Firmware may
    /// reset hardware registers across sleep; owned state is re-verified and,
    /// where the safety contract allows, restored. Implementations must stay
    /// within the power-event time budget: a handful of bounded register
    /// transactions, never retry storms.
    fn resumed_from_power_transition(&mut self) {}

    /// Last-chance release path for orderly service stop/shutdown. The marker
    /// contract requires this to be attempted before reporting stopped.
    fn release_on_shutdown(&mut self) {}

    /// Control-loop cadence hook, driven by the service runtime at a fixed
    /// rate (nominally 1 Hz). Fan curve evaluation, invariant verification
    /// and heartbeat evidence live here rather than inside IPC handlers so
    /// that supervision continues regardless of client behavior. The default
    /// is correct for backends without owned control loops.
    fn tick(&mut self) {}
}

/// Backend used before hardware qualification (and as a permanent degradation
/// path when PawnIO/modules are absent). It is intentionally truthful: local
/// telemetry succeeds with empty hardware fields, while control surfaces are
/// unavailable rather than silently pretending to work.
pub struct UnavailableHardwareBackend {
    pub reason: String,
}

impl UnavailableHardwareBackend {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }

    fn capability(&self) -> Capability {
        Capability::new(CapabilityState::Unavailable, self.reason.clone())
    }
}

impl HardwareBackend for UnavailableHardwareBackend {
    fn capabilities(&mut self) -> BackendResult<ServiceCapabilities> {
        let capability = self.capability();
        Ok(ServiceCapabilities {
            pawnio_device: capability.clone(),
            msr_module: capability.clone(),
            ec_module: capability.clone(),
            rapl_control: capability.clone(),
            fan_read: capability.clone(),
            fan_control: capability.clone(),
            keyboard_backlight: capability,
            throttlestop_active: false,
            conflicts: Vec::new(),
        })
    }

    fn telemetry(&mut self) -> BackendResult<HardwareTelemetry> {
        Ok(HardwareTelemetry {
            unix_ms: unix_ms_now(),
            ..HardwareTelemetry::default()
        })
    }

    fn rapl_state(&mut self) -> BackendResult<RaplState> {
        Err(BackendError::unavailable(self.reason.clone()))
    }

    fn apply_rapl_profile(
        &mut self,
        _mode: HwMode,
        _profile: RaplProfileWire,
    ) -> BackendResult<String> {
        Err(BackendError::unavailable(self.reason.clone()))
    }

    fn reset_rapl_to_stock(&mut self) -> BackendResult<String> {
        Err(BackendError::unavailable(self.reason.clone()))
    }

    fn fan_state(&mut self) -> BackendResult<FanState> {
        Err(BackendError::unavailable(self.reason.clone()))
    }

    fn set_fan_mode(&mut self, _mode: FanModeWire) -> BackendResult<String> {
        Err(BackendError::unavailable(self.reason.clone()))
    }

    fn supervised_fan_recovery(&mut self) -> BackendResult<String> {
        Err(BackendError::unavailable(self.reason.clone()))
    }
}

pub fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// One and only one whitelist dispatch point. Unknown operations are already
/// impossible at the schema layer; this match is intentionally exhaustive and
/// must remain so when the protocol evolves.
pub fn dispatch_request(
    backend: &mut dyn HardwareBackend,
    request: HwRequest,
) -> HwResponse {
    let result = match request {
        HwRequest::GetIdentity => Ok(HwResponse::Identity {
            identity: backend.identity(),
        }),
        HwRequest::GetCapabilities => backend
            .capabilities()
            .map(|capabilities| HwResponse::Capabilities { capabilities }),
        HwRequest::GetTelemetry => backend
            .telemetry()
            .map(|telemetry| HwResponse::Telemetry { telemetry }),
        HwRequest::GetRaplState => backend
            .rapl_state()
            .map(|state| HwResponse::RaplState { state }),
        HwRequest::ApplyRaplProfile { mode, profile } => backend
            .apply_rapl_profile(mode, profile)
            .map(|detail| HwResponse::OperationOk { detail }),
        HwRequest::ResetRaplToStock => backend
            .reset_rapl_to_stock()
            .map(|detail| HwResponse::OperationOk { detail }),
        HwRequest::GetFanState => backend
            .fan_state()
            .map(|state| HwResponse::FanState { state }),
        HwRequest::SetFanMode { mode } => backend
            .set_fan_mode(mode)
            .map(|detail| HwResponse::OperationOk { detail }),
        HwRequest::RequestSupervisedFanRecovery => backend
            .supervised_fan_recovery()
            .map(|detail| HwResponse::OperationOk { detail }),
    };
    result.unwrap_or_else(|error| HwResponse::error(error.code, error.detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_never_confuses_backend_error_with_transport_error() {
        let mut backend = UnavailableHardwareBackend::new("test unavailable");
        let response = dispatch_request(&mut backend, HwRequest::GetRaplState);
        match response {
            HwResponse::Error { code, detail } => {
                assert_eq!(code, HwErrorCode::Unavailable);
                assert!(detail.contains("test unavailable"));
            }
            other => panic!("unexpected response {other:?}"),
        }
    }

    #[test]
    fn unavailable_backend_still_reports_service_identity_and_empty_telemetry() {
        let mut backend = UnavailableHardwareBackend::new("test unavailable");
        let identity = dispatch_request(&mut backend, HwRequest::GetIdentity);
        assert!(matches!(identity, HwResponse::Identity { .. }));
        let telemetry = dispatch_request(&mut backend, HwRequest::GetTelemetry);
        match telemetry {
            HwResponse::Telemetry { telemetry } => {
                assert!(telemetry.cpu_package_centic.is_none());
                assert!(telemetry.unix_ms >= 0);
            }
            other => panic!("unexpected response {other:?}"),
        }
    }

    #[test]
    fn dispatch_is_explicit_for_control_operations() {
        let mut backend = UnavailableHardwareBackend::new("test unavailable");
        for request in [
            HwRequest::ResetRaplToStock,
            HwRequest::SetFanMode {
                mode: FanModeWire::Quiet,
            },
            HwRequest::RequestSupervisedFanRecovery,
        ] {
            assert!(matches!(
                dispatch_request(&mut backend, request),
                HwResponse::Error {
                    code: HwErrorCode::Unavailable,
                    ..
                }
            ));
        }
    }
}
