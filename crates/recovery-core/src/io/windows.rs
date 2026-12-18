use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
    GetVolumeInformationW, ReadFile, SetFilePointerEx, FILE_ATTRIBUTE_NORMAL, FILE_BEGIN,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, StorageDeviceTrimProperty,
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, DISK_GEOMETRY_EX,
    GET_LENGTH_INFORMATION, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_GET_LENGTH_INFO,
    IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

// CTL_CODE(IOCTL_VOLUME_BASE ('V' = 0x56), 0, METHOD_BUFFERED (0), FILE_ANY_ACCESS (0))
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{MediaType, VolumeInfo};

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide_null(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Checks if the current Windows process is running with Administrator elevation.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = zeroed();
        let mut out_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut out_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

struct HandleGuard {
    handle: HANDLE,
    scratch: Vec<u8>,
}

// Win32 file handles are safe to move across threads when synchronized by a Mutex.
unsafe impl Send for HandleGuard {}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_invalid() && self.handle != INVALID_HANDLE_VALUE {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Strictly READ-ONLY, sector-aligned raw reader for Windows volumes (`\\.\D:`) and physical disks.
pub struct WindowsRawReader {
    inner: Mutex<HandleGuard>,
    size: u64,
    sector_size: u32,
}

impl WindowsRawReader {
    pub fn open(device_path: &str) -> Result<Self> {
        let wide = to_wide_null(device_path);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };

        let handle = match handle {
            Ok(h) if !h.is_invalid() => h,
            Ok(_) | Err(_) => {
                let err = unsafe { GetLastError() };
                if err == ERROR_ACCESS_DENIED {
                    return Err(RecoveryError::AccessDenied {
                        path: device_path.to_string(),
                    });
                }
                return Err(RecoveryError::Io(std::io::Error::from_raw_os_error(
                    err.0 as i32,
                )));
            }
        };

        let (size, sector_size) = query_device_geometry(handle);
        Ok(Self {
            inner: Mutex::new(HandleGuard {
                handle,
                scratch: Vec::new(),
            }),
            size,
            sector_size: sector_size.max(512),
        })
    }
}

fn query_device_geometry(handle: HANDLE) -> (u64, u32) {
    let mut size = 0u64;
    let mut sector_size = 512u32;

    unsafe {
        let mut len_info: GET_LENGTH_INFORMATION = zeroed();
        let mut returned = 0u32;
        if DeviceIoControl(
            handle,
            IOCTL_DISK_GET_LENGTH_INFO,
            None,
            0,
            Some((&mut len_info as *mut GET_LENGTH_INFORMATION).cast()),
            size_of::<GET_LENGTH_INFORMATION>() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
        {
            if len_info.Length > 0 {
                size = len_info.Length as u64;
            }
        }

        let mut geom: DISK_GEOMETRY_EX = zeroed();
        let mut returned2 = 0u32;
        if DeviceIoControl(
            handle,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
            None,
            0,
            Some((&mut geom as *mut DISK_GEOMETRY_EX).cast()),
            size_of::<DISK_GEOMETRY_EX>() as u32,
            Some(&mut returned2),
            None,
        )
        .is_ok()
        {
            if geom.Geometry.BytesPerSector >= 512 {
                sector_size = geom.Geometry.BytesPerSector;
            }
            if size == 0 && geom.DiskSize > 0 {
                size = geom.DiskSize as u64;
            }
        }
    }

    (size, sector_size)
}

impl RawReader for WindowsRawReader {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.size > 0 && offset >= self.size {
            return Ok(0);
        }

        let sector = self.sector_size as u64;
        let max_wanted = if self.size > 0 {
            (self.size - offset).min(buf.len() as u64) as usize
        } else {
            buf.len()
        };
        if max_wanted == 0 {
            return Ok(0);
        }

        let mut guard = self.inner.lock().unwrap();
        let mut written_total = 0usize;
        const CHUNK_LIMIT: usize = 4 * 1024 * 1024; // 4 MiB aligned chunks

        while written_total < max_wanted {
            let cur_off = offset + written_total as u64;
            let remaining = max_wanted - written_total;
            let step = remaining.min(CHUNK_LIMIT);

            let aligned_start = (cur_off / sector) * sector;
            let head_skip = (cur_off - aligned_start) as usize;
            let aligned_end = ((cur_off + step as u64 + sector - 1) / sector) * sector;
            let aligned_len = (aligned_end - aligned_start) as usize;

            unsafe {
                let mut new_pos = 0i64;
                SetFilePointerEx(
                    guard.handle,
                    aligned_start as i64,
                    Some(&mut new_pos),
                    FILE_BEGIN,
                )
                .map_err(|e| RecoveryError::Io(std::io::Error::from_raw_os_error(e.code().0)))?;
            }

            let directly_aligned = head_skip == 0 && step == aligned_len;
            let bytes_read = if directly_aligned {
                let mut read_n = 0u32;
                unsafe {
                    ReadFile(
                        guard.handle,
                        Some(&mut buf[written_total..written_total + aligned_len]),
                        Some(&mut read_n),
                        None,
                    )
                    .map_err(|e| {
                        RecoveryError::Io(std::io::Error::from_raw_os_error(e.code().0))
                    })?;
                }
                read_n as usize
            } else {
                if guard.scratch.len() < aligned_len {
                    guard.scratch.resize(aligned_len, 0);
                }
                let mut read_n = 0u32;
                unsafe {
                    ReadFile(
                        guard.handle,
                        Some(&mut guard.scratch[..aligned_len]),
                        Some(&mut read_n),
                        None,
                    )
                    .map_err(|e| {
                        RecoveryError::Io(std::io::Error::from_raw_os_error(e.code().0))
                    })?;
                }
                let read_usize = read_n as usize;
                if read_usize <= head_skip {
                    break;
                }
                let avail = (read_usize - head_skip).min(step);
                buf[written_total..written_total + avail]
                    .copy_from_slice(&guard.scratch[head_skip..head_skip + avail]);
                avail
            };

            if bytes_read == 0 {
                break;
            }
            written_total += bytes_read;
            if bytes_read < step {
                break;
            }
        }

        Ok(written_total)
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn sector_size(&self) -> u32 {
        self.sector_size
    }
}

/// Probes SSD seek penalty, TRIM status, physical disk number, and sector size for a drive letter.
fn probe_volume_hardware(
    device_path: &str,
    drive_type: u32,
) -> (
    MediaType,
    Option<bool>,
    Option<u32>,
    u32,
    bool,
    Option<crate::io::bitlocker::BitLockerInfo>,
) {
    let wide = to_wide_null(device_path);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0, // Query metadata only — works even WITHOUT Administrator on modern Windows!
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    };

    let mut media_type = match drive_type {
        2 => MediaType::Removable,
        3 => MediaType::Unknown,
        _ => MediaType::Unknown,
    };
    let mut trim_enabled: Option<bool> = None;
    let mut disk_index: Option<u32> = None;
    let mut sector_size = 512u32;

    if let Ok(h) = handle {
        if !h.is_invalid() {
            unsafe {
                // 1. Seek penalty (false = SSD, true = HDD)
                let mut query: STORAGE_PROPERTY_QUERY = zeroed();
                query.PropertyId = StorageDeviceSeekPenaltyProperty;
                query.QueryType = PropertyStandardQuery;
                let mut seek_desc: DEVICE_SEEK_PENALTY_DESCRIPTOR = zeroed();
                let mut returned = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&query as *const STORAGE_PROPERTY_QUERY).cast()),
                    size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                    Some((&mut seek_desc as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast()),
                    size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_ok()
                {
                    if drive_type != 2 {
                        media_type = if seek_desc.IncursSeekPenalty.as_bool() {
                            MediaType::Hdd
                        } else {
                            MediaType::Ssd
                        };
                    }
                }

                // 2. TRIM enabled check
                let mut trim_query: STORAGE_PROPERTY_QUERY = zeroed();
                trim_query.PropertyId = StorageDeviceTrimProperty;
                trim_query.QueryType = PropertyStandardQuery;
                let mut trim_desc: DEVICE_TRIM_DESCRIPTOR = zeroed();
                let mut returned_trim = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&trim_query as *const STORAGE_PROPERTY_QUERY).cast()),
                    size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                    Some((&mut trim_desc as *mut DEVICE_TRIM_DESCRIPTOR).cast()),
                    size_of::<DEVICE_TRIM_DESCRIPTOR>() as u32,
                    Some(&mut returned_trim),
                    None,
                )
                .is_ok()
                {
                    trim_enabled = Some(trim_desc.TrimEnabled.as_bool());
                }

                // 3. Volume disk extent -> physical disk number
                let mut extents: VOLUME_DISK_EXTENTS = zeroed();
                let mut returned_ext = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                    None,
                    0,
                    Some((&mut extents as *mut VOLUME_DISK_EXTENTS).cast()),
                    size_of::<VOLUME_DISK_EXTENTS>() as u32,
                    Some(&mut returned_ext),
                    None,
                )
                .is_ok()
                {
                    if extents.NumberOfDiskExtents > 0 {
                        disk_index = Some(extents.Extents[0].DiskNumber);
                    }
                }

                let (_, sec) = query_device_geometry(h);
                if sec >= 512 {
                    sector_size = sec;
                }

                let _ = CloseHandle(h);
            }
        }
    }

    // Check whether GENERIC_READ succeeds (requires Admin for raw volume reads),
    // and if readable, probe sector 0 for BitLocker (-FVE-FS-) signature!
    let (requires_admin, bitlocker_info) = unsafe {
        match CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        ) {
            Ok(h) if !h.is_invalid() => {
                let mut boot = [0u8; 512];
                let mut read_n = 0u32;
                let bl = if ReadFile(h, Some(&mut boot), Some(&mut read_n), None).is_ok()
                    && read_n >= 512
                {
                    crate::io::bitlocker::detect_bitlocker_boot_sector(&boot)
                } else {
                    None
                };
                let _ = CloseHandle(h);
                (false, bl)
            }
            _ => (true, None),
        }
    };

    (
        media_type,
        trim_enabled,
        disk_index,
        sector_size,
        requires_admin,
        bitlocker_info,
    )
}

/// Enumerates all local Windows drives (`C:\`, `D:\`, USB flash drives, etc.).
pub fn enumerate_volumes() -> Vec<VolumeInfo> {
    let mut volumes = Vec::new();
    let sys_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_string())
        .to_ascii_uppercase();

    let mut raw_buf = vec![0u16; 512];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut raw_buf)) } as usize;
    if len == 0 {
        return volumes;
    }

    let mut start = 0;
    while start < len {
        let end = raw_buf[start..len]
            .iter()
            .position(|&c| c == 0)
            .map(|p| start + p)
            .unwrap_or(len);
        if end == start {
            break;
        }
        let mount = String::from_utf16_lossy(&raw_buf[start..end]);
        start = end + 1;

        let wide_mount = to_wide_null(&mount);
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide_mount.as_ptr())) };
        // Include only Removable (2) and Fixed (3) drives
        if drive_type != 2 && drive_type != 3 {
            continue;
        }

        let letter_prefix = mount.trim_end_matches('\\'); // e.g. "C:"
        let device_path = format!(r"\\.\{letter_prefix}");

        let mut label_buf = [0u16; 260];
        let mut fs_buf = [0u16; 64];
        let vol_ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide_mount.as_ptr()),
                Some(&mut label_buf),
                None,
                None,
                None,
                Some(&mut fs_buf),
            )
            .is_ok()
        };

        let label = if vol_ok {
            from_wide_null(&label_buf)
        } else {
            String::new()
        };
        let file_system = if vol_ok {
            let fs = from_wide_null(&fs_buf);
            if fs.is_empty() {
                "RAW".to_string()
            } else {
                fs
            }
        } else {
            "RAW / Unmounted".to_string()
        };

        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        unsafe {
            let _ = GetDiskFreeSpaceExW(
                PCWSTR(wide_mount.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total_bytes),
                Some(&mut total_free),
            );
        }

        let (
            media_type,
            trim_enabled,
            physical_disk_index,
            sector_size,
            requires_admin,
            bitlocker_opt,
        ) = probe_volume_hardware(&device_path, drive_type);

        let is_bitlocker = bitlocker_opt.is_some();
        let effective_fs = if is_bitlocker && (file_system.starts_with("RAW") || file_system.is_empty()) {
            "BitLocker".to_string()
        } else {
            file_system
        };

        let is_system_drive = letter_prefix.eq_ignore_ascii_case(&sys_drive);
        let display_name = if label.is_empty() {
            format!("Local Disk ({letter_prefix})")
        } else {
            format!("{label} ({letter_prefix})")
        };

        volumes.push(VolumeInfo {
            id: format!("vol:{}", letter_prefix.to_ascii_uppercase()),
            display_name,
            device_path,
            mount_point: Some(mount),
            label,
            file_system: effective_fs,
            total_bytes,
            free_bytes: total_free,
            media_type,
            trim_enabled,
            is_system_drive,
            requires_admin,
            physical_disk_index,
            sector_size,
            is_bitlocker,
            bitlocker_info: bitlocker_opt.map(|b| b.description),
        });
    }

    volumes
}

/// Relaunches the current executable with UAC Administrator elevation using Win32 `ShellExecuteW("runas")`.
pub fn relaunch_elevated() -> Result<()> {
    let exe = std::env::current_exe()?;
    let verb = to_wide_null("runas");
    let file = to_wide_null(&exe.to_string_lossy());
    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) <= 32 {
        return Err(RecoveryError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Permintaan UAC Administrator dibatalkan atau gagal diluncurkan",
        )));
    }
    Ok(())
}
