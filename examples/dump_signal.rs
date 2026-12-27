//! Read-only dump of the live scanout signal per active path: pixel rate,
//! totals, active size — the exact timing geometry the driver programs.
//! This is the factory-truth source for panel timing research: whatever
//! the VBT chose becomes measurable here without firmware extraction.
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, QDC_ONLY_ACTIVE_PATHS as QDC_FLAG,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, QDC_ONLY_ACTIVE_PATHS,
};

fn main() {
    unsafe {
        let mut npaths = 0u32;
        let mut nmodes = 0u32;
        let r0 = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut npaths, &mut nmodes);
        if r0.0 != 0 {
            println!("buffer sizes error {}", r0.0);
            return;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); npaths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nmodes as usize];
        let r = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut npaths,
            paths.as_mut_ptr(),
            &mut nmodes,
            modes.as_mut_ptr(),
            None,
        );
        if r.0 != 0 {
            println!("query error {}", r.0);
            return;
        }
        for i in 0..npaths as usize {
            let p = &paths[i];
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.size = core::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.id = p.sourceInfo.id;
            src.header.adapterId = p.sourceInfo.adapterId;
            let mut gname = String::from("?");
            if DisplayConfigGetDeviceInfo(&mut src.header) == 0 {
                let end = src.viewGdiDeviceName.iter().position(|&c| c == 0).unwrap_or(32);
                gname = String::from_utf16_lossy(&src.viewGdiDeviceName[..end]);
            }
            println!(
                "path{i}: {gname} rotation={} scaling={} outputTech={:#x}",
                p.targetInfo.rotation.0, p.targetInfo.scaling.0, p.targetInfo.outputTechnology.0
            );
        }
        for (i, m) in modes.iter().enumerate().take(nmodes as usize) {
            if m.infoType == windows::Win32::Devices::Display::DISPLAYCONFIG_MODE_INFO_TYPE_TARGET {
                let t = unsafe { m.Anonymous.targetMode };
                let v = t.targetVideoSignalInfo;
                let act = v.activeSize;
                let tot = v.totalSize;
                let vsync_hz = v.vSyncFreq.Numerator as f64 / v.vSyncFreq.Denominator.max(1) as f64;
                println!(
                    "mode{i}: {}x{} total {}x{} pixelrate={} vsync={vsync_hz:.2}Hz hblank={} vblank={}",
                    act.cx, act.cy, tot.cx, tot.cy, v.pixelRate,
                    tot.cx - act.cx, tot.cy - act.cy
                );
            } else if m.infoType == windows::Win32::Devices::Display::DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                let s = unsafe { m.Anonymous.sourceMode };
                println!("mode{i}: source {}x{}", s.width, s.height);
            }
        }
    }
}
