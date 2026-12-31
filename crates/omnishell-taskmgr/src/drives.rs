use omnishell_core::config::OmniConfig;

#[derive(Debug, Clone)]
pub struct DriveCard {
    pub letter: String,
    pub label: String,
    pub filesystem: String,
    pub media_bus: String,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub ready: bool,
}

pub fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1000.0 {
        format!("{:.2} TB", gb / 1024.0)
    } else if gb >= 10.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{gb:.2} GB")
    }
}

pub fn usage_fraction(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// Classify a drive's media/bus badge from Win32 `GetDriveTypeW`, `STORAGE_BUS_TYPE`, and seek penalty.
/// BusType values match `winioctl.h`: 7 = USB, 17 = NVMe, 11 = SATA, 3 = ATA, 10 = SAS, 8 = RAID, 14 = Virtual, 15 = FileBackedVirtual.
pub fn classify_media_bus(
    drive_type: u32,
    bus_type: Option<u32>,
    seek_penalty: Option<bool>,
) -> &'static str {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const DRIVE_RAMDISK: u32 = 6;

    if drive_type == DRIVE_REMOTE {
        return "Network";
    }
    if drive_type == DRIVE_CDROM {
        return "Optical";
    }
    if drive_type == DRIVE_RAMDISK {
        return "RAMDisk";
    }

    match bus_type {
        Some(17) => return "NVMe",
        Some(7) => return "USB",
        _ => {}
    }

    match seek_penalty {
        Some(false) => "SSD",
        Some(true) => "HDD",
        None => {
            if drive_type == DRIVE_REMOVABLE {
                "USB"
            } else {
                "Fixed"
            }
        }
    }
}

#[cfg(windows)]
pub fn enumerate_drives() -> Vec<DriveCard> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    let mask = unsafe { GetLogicalDrives() };
    let mut cards = Vec::new();
    for idx in 0..26u8 {
        if (mask & (1 << idx)) == 0 {
            continue;
        }
        let ch = (b'A' + idx) as char;
        let root = format!("{ch}:\\");
        let root_w: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
        let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if dtype <= 1 {
            continue;
        }

        let mut vol_name = [0u16; 260];
        let mut fs_name = [0u16; 64];
        let vol_ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                vol_name.as_mut_ptr(),
                vol_name.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            ) != 0
        };

        let label = if vol_ok {
            let end = vol_name.iter().position(|&c| c == 0).unwrap_or(0);
            let s = String::from_utf16_lossy(&vol_name[..end]).trim().to_string();
            if s.is_empty() {
                "Local Disk".to_string()
            } else {
                s
            }
        } else {
            if dtype == 4 {
                "Network Share".to_string()
            } else {
                "Unformatted / Not Ready".to_string()
            }
        };

        let filesystem = if vol_ok {
            let end = fs_name.iter().position(|&c| c == 0).unwrap_or(0);
            let s = String::from_utf16_lossy(&fs_name[..end]).trim().to_string();
            if s.is_empty() { "RAW".to_string() } else { s }
        } else {
            "RAW".to_string()
        };

        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(
                root_w.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                &mut total_free,
            ) != 0
        };
        let ready = vol_ok && space_ok && total_bytes > 0;
        let used_bytes = total_bytes.saturating_sub(total_free);

        let media_bus = probe_media_bus(ch, dtype).to_string();

        cards.push(DriveCard {
            letter: root,
            label,
            filesystem,
            media_bus,
            used_bytes,
            free_bytes: total_free,
            total_bytes,
            ready,
        });
    }
    cards
}

#[cfg(not(windows))]
pub fn enumerate_drives() -> Vec<DriveCard> {
    Vec::new()
}

#[cfg(windows)]
fn probe_media_bus(drive: char, drive_type: u32) -> &'static str {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
        STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
    };
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    if matches!(drive_type, 4 | 5 | 6) {
        return classify_media_bus(drive_type, None, None);
    }

    let open_dev = |path: &str| {
        let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(h)
        }
    };

    let query_handle = |h: windows_sys::Win32::Foundation::HANDLE| -> (Option<u32>, Option<bool>) {
        let mut bus_type = None;
        let mut seek_penalty = None;

        let q_dev = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut dev_buf = [0u8; 512];
        let mut n = 0u32;
        if unsafe {
            DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &q_dev as *const _ as *const _,
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                dev_buf.as_mut_ptr() as *mut _,
                dev_buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            ) != 0
        } && (n as usize) >= std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>()
        {
            let desc = unsafe { &*(dev_buf.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
            bus_type = Some(desc.BusType as u32);
        }

        let q_seek = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut seek_desc: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let mut ns = 0u32;
        if unsafe {
            DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &q_seek as *const _ as *const _,
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                &mut seek_desc as *mut _ as *mut _,
                std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                &mut ns,
                std::ptr::null_mut(),
            ) != 0
        } && (ns as usize) >= std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()
        {
            seek_penalty = Some(seek_desc.IncursSeekPenalty != 0);
        }

        (bus_type, seek_penalty)
    };

    let vol_path = format!("\\\\.\\{drive}:");
    let Some(vh) = open_dev(&vol_path) else {
        return classify_media_bus(drive_type, None, None);
    };

    let mut ext_buf = [0u8; 256];
    let mut ext_n = 0u32;
    let phys_num = unsafe {
        let ok = DeviceIoControl(
            vh,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            std::ptr::null(),
            0,
            ext_buf.as_mut_ptr() as *mut _,
            ext_buf.len() as u32,
            &mut ext_n,
            std::ptr::null_mut(),
        ) != 0;
        if ok && (ext_n as usize) >= std::mem::size_of::<VOLUME_DISK_EXTENTS>() {
            let ext = &*(ext_buf.as_ptr() as *const VOLUME_DISK_EXTENTS);
            if ext.NumberOfDiskExtents >= 1 {
                Some(ext.Extents[0].DiskNumber)
            } else {
                None
            }
        } else {
            None
        }
    };

    let (bus, seek) = if let Some(n) = phys_num {
        if let Some(ph) = open_dev(&format!("\\\\.\\PhysicalDrive{n}")) {
            let res = query_handle(ph);
            unsafe { CloseHandle(ph) };
            res
        } else {
            query_handle(vh)
        }
    } else {
        query_handle(vh)
    };

    unsafe { CloseHandle(vh) };
    classify_media_bus(drive_type, bus, seek)
}

#[cfg(windows)]
pub fn launch_files_at(path: &str, disk_map: bool) -> Result<(), String> {
    let files_exe = OmniConfig::tools_exe_path("omnishell-files");
    if files_exe.exists() {
        let mut cmd = std::process::Command::new(files_exe);
        if disk_map {
            cmd.arg("--diskmap").arg(path);
        } else {
            cmd.arg("--path").arg(path);
        }
        cmd.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    if !disk_map {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    Err("omnishell-files.exe not found in tools\\".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_drive_formatting_and_media_classification() {
        assert_eq!(format_gb(512 * 1024 * 1024), "0.50 GB");
        assert_eq!(format_gb(256 * 1024 * 1024 * 1024), "256.0 GB");
        assert_eq!(format_gb(2 * 1024 * 1024 * 1024 * 1024), "2.00 TB");
        assert_eq!(usage_fraction(0, 0), 0.0);
        assert!((usage_fraction(50, 100) - 0.5).abs() < 0.001);

        assert_eq!(classify_media_bus(3, Some(17), Some(false)), "NVMe");
        assert_eq!(classify_media_bus(3, Some(11), Some(false)), "SSD");
        assert_eq!(classify_media_bus(3, Some(11), Some(true)), "HDD");
        assert_eq!(classify_media_bus(2, Some(7), Some(false)), "USB");
        assert_eq!(classify_media_bus(4, None, None), "Network");
        assert_eq!(classify_media_bus(5, None, None), "Optical");
    }
}
