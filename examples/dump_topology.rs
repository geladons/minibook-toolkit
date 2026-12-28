//! Read-only displayconfig topology dump: active paths, targets, rotation.
use windows::Win32::Devices::Display::{
    GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_TARGET,
    QDC_ONLY_ACTIVE_PATHS, QDC_DATABASE_CURRENT, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    GetDisplayConfigBufferSizes as GetSizes,
};
use windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER;

fn main() {
    unsafe {
        let mut paths = 0u32;
        let mut modes = 0u32;
        let _ = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes);
        println!("active paths={paths} modes={modes}");
        let mut path_vec = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_vec = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let r = QueryDisplayConfig(
            QDC_DATABASE_CURRENT,
            &mut paths,
            path_vec.as_mut_ptr(),
            &mut modes,
            mode_vec.as_mut_ptr(),
            None,
        );
        println!("query db: {:?} paths={paths}", r.0);
        for (i, p) in path_vec.iter().enumerate().take(paths as usize) {
            let rotation = p.targetInfo.rotation;
            let output = p.targetInfo.outputTechnology;
            let mut src_name = String::from("?");
            let mut hdr = DISPLAYCONFIG_DEVICE_INFO_HEADER::default();
            hdr.size = core::mem::size_of::<windows::Win32::Devices::Display::DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            hdr.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            hdr.id = p.sourceInfo.id;
            hdr.adapterId = p.sourceInfo.adapterId;
            let mut buf = windows::Win32::Devices::Display::DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            buf.header = hdr;
            if windows::Win32::Devices::Display::DisplayConfigGetDeviceInfo(&mut buf.header) == 0 {
                let end = buf.viewGdiDeviceName.iter().position(|&c| c == 0).unwrap_or(32);
                src_name = String::from_utf16_lossy(&buf.viewGdiDeviceName[..end]);
            }
            println!("path{i}: src={src_name} rotation={} output={} targetid={}",
                rotation.0, output.0, p.targetInfo.id);
        }
    }
}
