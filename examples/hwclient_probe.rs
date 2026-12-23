//! Strict-IPC smoke probe for the hardware broker.
//!
//! This example is intentionally read-only: it asks for identity,
//! capabilities and telemetry through the public whitelist protocol. It never
//! opens PawnIO or any hardware resource itself.

use power_mode::hwclient;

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
}
