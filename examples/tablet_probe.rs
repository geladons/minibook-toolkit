//! Round-10 phase-4 tablet-mode probe: exhaustive evidence collection on
//! what orientation/hinge sensing this machine actually exposes, through
//! documented unprivileged APIs only. Read-only — no writes, no state
//! changes, safe to run any number of times.
//!
//! Evidence layers, strongest first:
//! 1. Win32 Sensor API enumeration — the ground truth of everything the
//!    sensor stack exposes, including HOW MANY accelerometers exist (the
//!    MEMSIC "Dual Accelerometer" PnP device hints at base+lid units,
//!    which is the physical prerequisite for hinge-angle computation).
//! 2. Per-accelerometer live readings — distinct gravity vectors prove
//!    physically separate units rather than one unit exposed twice.
//! 3. WinRT HingeAngleSensor — the purpose-built convertible API.
//! 4. WinRT Accelerometer / SimpleOrientationSensor — the generic layers.
//! 5. System tablet-mode state (SM_CONVERTIBLESLATEMODE) — what Windows
//!    currently believes, the "broken Windows logic" baseline.
//!
//! Run: `cargo run --example tablet_probe`

#[cfg(windows)]
fn main() {
    use std::future::IntoFuture;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    println!("=== tablet-mode sensor probe (read-only) ===\n");

    // Minimal block_on, same as syscontrol — needed for HingeAngleSensor's
    // async GetDefault.
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        struct ThreadWaker(std::thread::Thread);
        impl Wake for ThreadWaker {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
            fn wake_by_ref(self: &Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match Pin::as_mut(&mut future).poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

    // -- layer 1+2: Win32 sensor enumeration with live readings -------------
    println!("-- layer 1: Win32 sensor API enumeration");
    probe_win32_sensors();

    // -- layer 3: WinRT HingeAngleSensor --------------------------------------
    println!("\n-- layer 3: WinRT HingeAngleSensor");
    use windows::Devices::Sensors::HingeAngleSensor;
    match HingeAngleSensor::GetDefaultAsync() {
        Err(error) => println!("  GetDefaultAsync failed to start: {error}"),
        Ok(operation) => match block_on(operation.into_future()) {
            Err(error) => println!("  GetDefaultAsync completed with error: {error}"),
            Ok(sensor) => {
                // A null sensor object is the documented "no such sensor"
                // answer — check by trying to use it.
                match sensor.GetCurrentReadingAsync() {
                    Err(error) => {
                        // E_POINTER/null-object here means absent.
                        println!("  hinge sensor ABSENT or unreadable: {error}");
                    }
                    Ok(reading_operation) => match block_on(reading_operation.into_future()) {
                        Err(error) => println!("  hinge reading failed: {error}"),
                        Ok(reading) => {
                            let angle = reading.AngleInDegrees();
                            let ts = reading.Timestamp();
                            println!("  HINGE SENSOR PRESENT: angle={angle:?} timestamp={ts:?}");
                        }
                    },
                }
            }
        },
    }

    // -- layer 4: WinRT generic sensors ---------------------------------------
    println!("\n-- layer 4: WinRT generic orientation sensors");
    use windows::Devices::Sensors::{Accelerometer, SimpleOrientationSensor};
    match Accelerometer::GetDefault() {
        Err(error) => println!("  WinRT Accelerometer.GetDefault error: {error}"),
        Ok(accelerometer) => match accelerometer.GetCurrentReading() {
            Err(error) => println!("  WinRT accelerometer ABSENT/unreadable: {error}"),
            Ok(reading) => {
                let x = reading.AccelerationX().unwrap_or(f64::NAN);
                let y = reading.AccelerationY().unwrap_or(f64::NAN);
                let z = reading.AccelerationZ().unwrap_or(f64::NAN);
                println!("  WinRT default accelerometer reading: X={x:.3}g Y={y:.3}g Z={z:.3}g");
                println!(
                    "  magnitude: {:.3}g (1.0 = stationary gravity, sanity check)",
                    (x * x + y * y + z * z).sqrt()
                );
            }
        },
    }
    match SimpleOrientationSensor::GetDefault() {
        Err(error) => println!("  SimpleOrientationSensor.GetDefault error: {error}"),
        Ok(sensor) => match sensor.GetCurrentOrientation() {
            Err(error) => println!("  simple orientation ABSENT/unreadable: {error}"),
            Ok(orientation) => println!("  simple device orientation: {orientation:?}"),
        },
    }

    // -- layer 5: what Windows currently believes ------------------------------
    println!("\n-- layer 5: Windows tablet-mode belief");
    use windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics;
    // SM_CONVERTIBLESLATEMODE = 0x2003: 0 means tablet mode active.
    let slate_mode = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX(0x2003)) };
    println!(
        "  SM_CONVERTIBLESLATEMODE = {slate_mode} (0 = Windows believes TABLET mode, 1 = laptop mode)"
    );
    // SM_TABLETPC = 0x000E — legacy Tablet PC capability flag.
    let tablet_pc = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX(0x000E)) };
    println!("  SM_TABLETPC = {tablet_pc}");
    // SM_DIGITIZER = 0x005E — digitizer capability bits (touch/pen evidence).
    let digitizer = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX(0x005E)) };
    println!("  SM_DIGITIZER = {digitizer:#x} (bit 3 (0x8) = touch input present)");

    println!("\n=== probe complete ===");
}

/// Extract an f64 from a PROPVARIANT expected to be VT_R8. Raw layout read:
/// the variant type tag sits at offset 0, the value payload at offset 8.
/// Only used inside this probe, on values the sensor stack itself produced.
#[cfg(windows)]
unsafe fn propvariant_f64(value: &windows::Win32::System::Com::StructuredStorage::PROPVARIANT) -> Option<f64> {
    let raw = value as *const _ as *const u8;
    let vt = unsafe { std::ptr::read_unaligned(raw as *const u16) };
    // VT_R8 = 5, VT_R4 = 4 — accept both, sensors use R8 in practice.
    match vt {
        5 => Some(unsafe { std::ptr::read_unaligned(raw.add(8) as *const f64) }),
        4 => Some(unsafe { std::ptr::read_unaligned(raw.add(8) as *const f32) } as f64),
        _ => None,
    }
}

#[cfg(windows)]
fn probe_win32_sensors() {
    use windows::Win32::Devices::Sensors::{
        ISensor, ISensorManager, SENSOR_CATEGORY_ALL, SENSOR_TYPE_ACCELEROMETER_3D, SensorManager,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

    unsafe {
        let manager: ISensorManager = match CoCreateInstance(&SensorManager, None, CLSCTX_INPROC_SERVER) {
            Ok(manager) => manager,
            Err(error) => {
                println!("  SensorManager creation failed: {error}");
                return;
            }
        };
        let collection = match manager.GetSensorsByCategory(&SENSOR_CATEGORY_ALL) {
            Ok(collection) => collection,
            Err(error) => {
                println!("  GetSensorsByCategory failed: {error}");
                return;
            }
        };
        // ISensorCollection Count is a vtable method — but the crate exposes
        // it via GetAt indexing; try increasing indexes until failure.
        let mut sensors: Vec<ISensor> = Vec::new();
        for index in 0..64u32 {
            match collection.GetAt(index) {
                Ok(sensor) => sensors.push(sensor),
                Err(_) => break,
            }
        }
        println!("  total sensors enumerated: {}", sensors.len());

        let mut accelerometer_count = 0;
        for sensor in &sensors {
            let sensor_type = sensor.GetType().unwrap_or_default();
            let name = sensor
                .GetFriendlyName()
                .map(|bstr| bstr.to_string())
                .unwrap_or_else(|_| "unnamed".to_owned());
            let state = sensor.GetState().map(|s| s.0).unwrap_or(-1);
            let kind = if sensor_type == SENSOR_TYPE_ACCELEROMETER_3D {
                accelerometer_count += 1;
                "ACCELEROMETER-3D"
            } else {
                "other"
            };
            println!("  sensor: type={sensor_type:?} name=\"{name}\" state={state} [{kind}]");

            // Live reading for accelerometers — distinct vectors across two
            // units are the physical proof of base+lid separation.
            if sensor_type == SENSOR_TYPE_ACCELEROMETER_3D {
                match sensor.GetData() {
                    Err(error) => println!("    reading failed: {error}"),
                    Ok(report) => {
                        use windows::Win32::Devices::Sensors::{
                            SENSOR_DATA_TYPE_ACCELERATION_X_G, SENSOR_DATA_TYPE_ACCELERATION_Y_G,
                            SENSOR_DATA_TYPE_ACCELERATION_Z_G,
                        };
                        let read = |key| {
                            report
                                .GetSensorValue(key)
                                .ok()
                                .and_then(|value| propvariant_f64(&value))
                        };
                        let x = read(&SENSOR_DATA_TYPE_ACCELERATION_X_G);
                        let y = read(&SENSOR_DATA_TYPE_ACCELERATION_Y_G);
                        let z = read(&SENSOR_DATA_TYPE_ACCELERATION_Z_G);
                        println!("    reading: X={x:?} Y={y:?} Z={z:?} (units: g)");
                    }
                }
            }
        }
        println!("  ACCELEROMETER COUNT: {accelerometer_count}");
        if accelerometer_count >= 2 {
            println!("  => dual-accelerometer hinge geometry is physically possible");
        } else {
            println!("  => no second accelerometer: hinge geometry impossible via accel pair");
        }
    }
}

#[cfg(not(windows))]
fn main() {
    println!("tablet probe is Windows-only");
}
