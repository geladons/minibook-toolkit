//! Strict-IPC smoke probe for the hardware broker.
//!
//! This example is intentionally read-only: it asks for identity,
//! capabilities, telemetry, RAPL state and fan state through the public
//! whitelist protocol. It never opens PawnIO or any hardware resource
//! itself, and it never issues a control operation.

use minibook_toolkit::hwclient;

fn main() {
    match hwclient::identity() {
        Ok(identity) => println!("identity={identity:?}"),
        Err(error) => println!("identity_error={error}"),
    }
    match hwclient::capabilities() {
        Ok(capabilities) => println!("capabilities={capabilities:?}"),
        Err(error) => println!("capabilities_error={error}"),
    }
    match hwclient::telemetry() {
        Ok(telemetry) => println!("telemetry={telemetry:?}"),
        Err(error) => println!("telemetry_error={error}"),
    }
    match hwclient::rapl_state() {
        Ok(state) => println!("rapl_state={state:?}"),
        Err(error) => println!("rapl_state_error={error}"),
    }
    match hwclient::fan_state() {
        Ok(state) => println!("fan_state={state:?}"),
        Err(error) => println!("fan_state_error={error}"),
    }
}
