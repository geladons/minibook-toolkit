//! One-shot displayconfig-layer rotation repair: any ACTIVE path whose
//! target mode is landscape-shaped but whose rotation is non-identity is
//! a scrambled-database artifact (round-21 incident). The internal panel
//! is portrait-native and rotation-4 there is the factory design — the
//! shape discriminator is exactly what protects it.
use windows::Win32::Devices::Display::{
    GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, QDC_ONLY_ACTIVE_PATHS,
    SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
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
        let mut touched = 0u32;
        for i in 0..npaths as usize {
            // Find this path's target mode: target paths index the mode
            // array through the targetInfo modeInfoIdx.
            let idx = unsafe { paths[i].targetInfo.Anonymous.modeInfoIdx } as usize;
            if idx >= nmodes as usize {
                continue;
            }
            let m = &modes[idx];
            if m.infoType != windows::Win32::Devices::Display::DISPLAYCONFIG_MODE_INFO_TYPE_TARGET {
                continue;
            }
            let t = m.Anonymous.targetMode;
            let v = t.targetVideoSignalInfo;
            let w = v.activeSize.cx;
            let h = v.activeSize.cy;
            let rot = paths[i].targetInfo.rotation.0;
            println!("path{i}: target {w}x{h} rotation={rot}");
            if w > h && rot != 1 {
                println!("path{i}: landscape target rotated — fixing to identity");
                paths[i].targetInfo.rotation = windows::Win32::Devices::Display::DISPLAYCONFIG_ROTATION(1);
                touched += 1;
            }
        }
        if touched == 0 {
            println!("nothing to fix");
            return;
        }
        let r = SetDisplayConfig(
            Some(&paths[..npaths as usize]),
            Some(&modes[..nmodes as usize]),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE,
        );
        println!("SetDisplayConfig -> {r} (0 = success)");
    }
}
