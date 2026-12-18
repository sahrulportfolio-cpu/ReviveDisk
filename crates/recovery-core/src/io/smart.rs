use serde::{Deserialize, Serialize};

use crate::types::MediaType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskHealthLevel {
    Healthy,
    Caution,
    Critical,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartAttribute {
    pub id: u8,
    pub name: String,
    pub current: u8,
    pub worst: u8,
    pub raw_value: u64,
    /// "ok" | "warning" | "critical"
    pub status: String,
    pub display_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskSmartReport {
    pub physical_disk_index: u32,
    pub device_path: String,
    pub drive_letters: Vec<String>,
    pub model: String,
    pub serial_number: String,
    pub firmware_revision: String,
    pub bus_type: String,
    pub media_type: MediaType,
    pub total_bytes: u64,
    pub health_level: DiskHealthLevel,
    pub health_score: u8,
    pub predict_failure: bool,
    pub temperature_celsius: Option<i32>,
    pub temperature_warning_c: Option<i32>,
    pub temperature_critical_c: Option<i32>,
    pub wear_level_percent: Option<u8>,
    pub available_spare_percent: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub uncorrectable_errors: Option<u64>,
    pub media_errors: Option<u64>,
    pub data_written_bytes: Option<u64>,
    pub data_read_bytes: Option<u64>,
    pub recommend_backup: bool,
    pub warnings: Vec<String>,
    pub attributes: Vec<SmartAttribute>,
    pub requires_admin: bool,
    pub protocol_source: String,
}

/// Parsed fields from an NVMe Health / SMART Information Log Page (Log Page 0x02, 512 bytes).
#[derive(Debug, Clone, Default)]
pub struct ParsedNvmeHealth {
    pub critical_warning: u8,
    pub temperature_celsius: i32,
    pub available_spare: u8,
    pub available_spare_threshold: u8,
    pub percentage_used: u8,
    pub data_read_bytes: u64,
    pub data_written_bytes: u64,
    pub power_cycles: u64,
    pub power_on_hours: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
    pub attributes: Vec<SmartAttribute>,
}

/// Parses a standard 512-byte NVMe SMART / Health Information Log (Log Page ID 0x02).
pub fn parse_nvme_health_log(buf: &[u8]) -> Option<ParsedNvmeHealth> {
    if buf.len() < 192 {
        return None;
    }

    let critical_warning = buf[0];
    let temp_kelvin = u16::from_le_bytes([buf[1], buf[2]]);
    // Basic sanity check: valid NVMe composite temp in Kelvin (200K .. 420K => -73°C .. 147°C)
    if temp_kelvin < 200 || temp_kelvin > 420 {
        return None;
    }
    let temp_c = (temp_kelvin as i32) - 273;
    let available_spare = buf[3];
    let available_spare_threshold = buf[4];
    let percentage_used = buf[5];

    let read_u128_clamped = |off: usize| -> u64 {
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&buf[off..off + 16]);
        let val = u128::from_le_bytes(raw);
        val.min(u64::MAX as u128) as u64
    };

    // NVMe Data Units are reported in thousands of 512-byte units (1 unit = 512,000 bytes)
    let data_units_read = read_u128_clamped(32);
    let data_units_written = read_u128_clamped(48);
    let power_cycles = read_u128_clamped(112);
    let power_on_hours = read_u128_clamped(128);
    let unsafe_shutdowns = read_u128_clamped(144);
    let media_errors = read_u128_clamped(160);

    let data_read_bytes = data_units_read.saturating_mul(512_000);
    let data_written_bytes = data_units_written.saturating_mul(512_000);

    let mut attrs = Vec::new();
    attrs.push(SmartAttribute {
        id: 0x01,
        name: "NVMe Critical Warning".into(),
        current: if critical_warning == 0 { 100 } else { 0 },
        worst: if critical_warning == 0 { 100 } else { 0 },
        raw_value: critical_warning as u64,
        status: if critical_warning == 0 { "ok" } else { "critical" }.into(),
        display_value: format!("0x{critical_warning:02X}"),
    });
    attrs.push(SmartAttribute {
        id: 0xC2,
        name: "Suhu Komposit NVMe".into(),
        current: (100i32 - temp_c).clamp(0, 100) as u8,
        worst: (100i32 - temp_c).clamp(0, 100) as u8,
        raw_value: temp_c.max(0) as u64,
        status: if temp_c >= 70 {
            "critical"
        } else if temp_c >= 58 {
            "warning"
        } else {
            "ok"
        }
        .into(),
        display_value: format!("{temp_c} °C"),
    });
    attrs.push(SmartAttribute {
        id: 0x03,
        name: "Available Spare (Cadangan Blok)".into(),
        current: available_spare,
        worst: available_spare,
        raw_value: available_spare as u64,
        status: if available_spare <= available_spare_threshold {
            "critical"
        } else if available_spare < 25 {
            "warning"
        } else {
            "ok"
        }
        .into(),
        display_value: format!("{available_spare}% (batas {available_spare_threshold}%)"),
    });
    attrs.push(SmartAttribute {
        id: 0xE7,
        name: "Keausan SSD (Percentage Used)".into(),
        current: 100u8.saturating_sub(percentage_used.min(100)),
        worst: 100u8.saturating_sub(percentage_used.min(100)),
        raw_value: percentage_used as u64,
        status: if percentage_used >= 95 {
            "critical"
        } else if percentage_used >= 80 {
            "warning"
        } else {
            "ok"
        }
        .into(),
        display_value: format!("{percentage_used}% terpakai"),
    });
    attrs.push(SmartAttribute {
        id: 0x09,
        name: "Jam Pemakaian (Power-On Hours)".into(),
        current: 100,
        worst: 100,
        raw_value: power_on_hours,
        status: "ok".into(),
        display_value: format!("{power_on_hours} jam"),
    });
    attrs.push(SmartAttribute {
        id: 0x0C,
        name: "Jumlah Siklus Daya (Power Cycles)".into(),
        current: 100,
        worst: 100,
        raw_value: power_cycles,
        status: "ok".into(),
        display_value: format!("{power_cycles}x"),
    });
    attrs.push(SmartAttribute {
        id: 0xAE,
        name: "Unsafe Shutdowns".into(),
        current: 100,
        worst: 100,
        raw_value: unsafe_shutdowns,
        status: if unsafe_shutdowns > 200 {
            "warning"
        } else {
            "ok"
        }
        .into(),
        display_value: format!("{unsafe_shutdowns}x"),
    });
    attrs.push(SmartAttribute {
        id: 0xBB,
        name: "Media & Data Integrity Errors".into(),
        current: if media_errors == 0 { 100 } else { 1 },
        worst: if media_errors == 0 { 100 } else { 1 },
        raw_value: media_errors,
        status: if media_errors > 0 { "critical" } else { "ok" }.into(),
        display_value: format!("{media_errors}"),
    });
    attrs.push(SmartAttribute {
        id: 0xF1,
        name: "Total Data Ditulis (Host Writes)".into(),
        current: 100,
        worst: 100,
        raw_value: data_written_bytes,
        status: "ok".into(),
        display_value: format!("{:.2} TB", data_written_bytes as f64 / 1e12),
    });

    Some(ParsedNvmeHealth {
        critical_warning,
        temperature_celsius: temp_c,
        available_spare,
        available_spare_threshold,
        percentage_used,
        data_read_bytes,
        data_written_bytes,
        power_cycles,
        power_on_hours,
        unsafe_shutdowns,
        media_errors,
        attributes: attrs,
    })
}

/// Parsed summary from an ATA S.M.A.R.T. 512-byte attribute page (`IOCTL_STORAGE_PREDICT_FAILURE` VendorSpecific).
#[derive(Debug, Clone, Default)]
pub struct ParsedAtaSmart {
    pub temperature_celsius: Option<i32>,
    pub wear_level_percent: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub uncorrectable_errors: Option<u64>,
    pub attributes: Vec<SmartAttribute>,
}

/// Parses the 30-entry ATA S.M.A.R.T. attribute table stored at bytes `[2..362]` of the 512-byte page.
pub fn parse_ata_smart_table(raw_512: &[u8]) -> ParsedAtaSmart {
    let mut out = ParsedAtaSmart::default();
    if raw_512.len() < 362 {
        return out;
    }

    for idx in 0..30 {
        let base = 2 + idx * 12;
        let id = raw_512[base];
        if id == 0 {
            continue;
        }
        let current = raw_512[base + 3];
        let worst = raw_512[base + 4];
        let mut raw_le = [0u8; 8];
        raw_le[0..6].copy_from_slice(&raw_512[base + 5..base + 11]);
        let raw_val = u64::from_le_bytes(raw_le);

        let name = ata_attribute_name(id);
        let mut status = "ok".to_string();
        let mut display = raw_val.to_string();

        match id {
            0x05 => {
                // Reallocated Sectors Count
                let cnt = raw_val & 0xFFFF_FFFF;
                out.reallocated_sectors = Some(cnt);
                if cnt > 20 {
                    status = "critical".into();
                } else if cnt > 0 {
                    status = "warning".into();
                }
                display = format!("{cnt} sektor");
            }
            0x09 => {
                let hrs = raw_val & 0xFFFF_FFFF;
                out.power_on_hours = Some(hrs);
                display = format!("{hrs} jam");
            }
            0x0C => {
                let cyc = raw_val & 0xFFFF_FFFF;
                out.power_cycles = Some(cyc);
                display = format!("{cyc}x");
            }
            0xBB => {
                // Reported Uncorrectable Errors
                let errs = raw_val & 0xFFFF_FFFF;
                out.uncorrectable_errors = Some(errs);
                if errs > 0 {
                    status = "critical".into();
                }
            }
            0xBE | 0xC2 => {
                // Airflow / Disk Temperature (low byte is current °C)
                let t = (raw_val & 0xFF) as i8 as i32;
                if (5..=110).contains(&t) {
                    if out.temperature_celsius.is_none() || id == 0xC2 {
                        out.temperature_celsius = Some(t);
                    }
                    if t >= 60 {
                        status = "critical".into();
                    } else if t >= 50 {
                        status = "warning".into();
                    }
                    display = format!("{t} °C");
                }
            }
            0xC5 => {
                // Current Pending Sector Count
                let cnt = raw_val & 0xFFFF_FFFF;
                out.pending_sectors = Some(cnt);
                if cnt > 0 {
                    status = "critical".into();
                }
                display = format!("{cnt} sektor");
            }
            0xC6 => {
                // Offline Uncorrectable Sector Count
                let cnt = raw_val & 0xFFFF_FFFF;
                out.uncorrectable_errors = Some(out.uncorrectable_errors.unwrap_or(0) + cnt);
                if cnt > 0 {
                    status = "critical".into();
                }
                display = format!("{cnt} sektor");
            }
            0xE7 | 0xAD | 0xB1 => {
                // SSD Life Left / Wear Leveling Count (Current normalized is typically life remaining 0..100)
                if current <= 100 && out.wear_level_percent.is_none() {
                    let used = 100u8.saturating_sub(current);
                    out.wear_level_percent = Some(used);
                    if used >= 90 {
                        status = "critical".into();
                    } else if used >= 75 {
                        status = "warning".into();
                    }
                    display = format!("{current}% tersisa");
                }
            }
            _ => {}
        }

        out.attributes.push(SmartAttribute {
            id,
            name: name.to_string(),
            current,
            worst,
            raw_value: raw_val,
            status,
            display_value: display,
        });
    }

    out
}

fn ata_attribute_name(id: u8) -> &'static str {
    match id {
        0x01 => "Read Error Rate",
        0x03 => "Spin-Up Time",
        0x04 => "Start/Stop Count",
        0x05 => "Reallocated Sectors Count",
        0x07 => "Seek Error Rate",
        0x09 => "Power-On Hours",
        0x0A => "Spin Retry Count",
        0x0C => "Power Cycle Count",
        0xA8 => "SATA PHY Error Count",
        0xAD => "SSD Wear Leveling Count",
        0xAE => "Unexpected Power Loss",
        0xB1 => "Wear Range Delta",
        0xB7 => "SATA Downshift Count",
        0xB8 => "End-to-End Error",
        0xBB => "Reported Uncorrectable Errors",
        0xBC => "Command Timeout",
        0xBE => "Airflow Temperature",
        0xBF => "G-Sense Error Rate",
        0xC0 => "Power-Off Retract Count",
        0xC1 => "Load/Unload Cycle Count",
        0xC2 => "Temperature",
        0xC4 => "Reallocation Event Count",
        0xC5 => "Current Pending Sector Count",
        0xC6 => "Offline Uncorrectable Sectors",
        0xC7 => "UltraDMA CRC Error Count",
        0xE7 => "SSD Life Left",
        0xF1 => "Total LBAs Written",
        0xF2 => "Total LBAs Read",
        _ => "Vendor Attribute",
    }
}

/// Evaluates health score (0..100), severity level, and actionable Indonesian warnings.
pub fn evaluate_disk_health(report: &mut DiskSmartReport) {
    let mut score: i32 = 100;
    let mut warnings = Vec::new();
    let mut critical = false;
    let mut caution = false;

    if report.predict_failure {
        score -= 60;
        critical = true;
        warnings.push(
            "Drive melaporkan prediksi kegagalan S.M.A.R.T.! Segera buat Backup Disk Byte-to-Byte (.img) sebelum memindai."
                .into(),
        );
    }

    if let Some(pending) = report.pending_sectors {
        if pending > 0 {
            score -= (pending.min(40) * 2) as i32;
            critical = true;
            warnings.push(format!(
                "Terdeteksi {pending} Current Pending Sector (sektor tidak stabil). Disarankan membuat Backup (.img) terlebih dahulu."
            ));
        }
    }

    if let Some(realloc) = report.reallocated_sectors {
        if realloc > 20 {
            score -= 35;
            critical = true;
            warnings.push(format!(
                "Terdeteksi {realloc} Reallocated Sectors (bad sector permanen). Drive berisiko rusak."
            ));
        } else if realloc > 0 {
            score -= 15;
            caution = true;
            warnings.push(format!(
                "Terdapat {realloc} Reallocated Sector pada disk. Pantau terus & pertimbangkan backup."
            ));
        }
    }

    if let Some(uncorr) = report.uncorrectable_errors {
        if uncorr > 0 {
            score -= 30;
            critical = true;
            warnings.push(format!(
                "Tercatat {uncorr} kesalahan baca tidak terkoreksi (Uncorrectable Errors)."
            ));
        }
    }

    if let Some(media_err) = report.media_errors {
        if media_err > 0 {
            score -= 35;
            critical = true;
            warnings.push(format!(
                "NVMe mencatat {media_err} Media & Data Integrity Errors. Segera cadangkan data Anda."
            ));
        }
    }

    if let Some(wear) = report.wear_level_percent {
        if wear >= 95 {
            score -= 40;
            critical = true;
            warnings.push(format!(
                "Keausan SSD mencapai {wear}% — mendekati batas akhir umur tulis NAND."
            ));
        } else if wear >= 80 {
            score -= 15;
            caution = true;
            warnings.push(format!(
                "Keausan SSD sudah {wear}%. Pertimbangkan persiapan migrasi ke SSD baru."
            ));
        }
    }

    if let Some(spare) = report.available_spare_percent {
        if spare <= 10 {
            score -= 35;
            critical = true;
            warnings.push(format!(
                "Cadangan blok SSD (Available Spare) tinggal {spare}%."
            ));
        }
    }

    if let Some(temp) = report.temperature_celsius {
        let crit_t = report.temperature_critical_c.unwrap_or(68);
        let warn_t = report.temperature_warning_c.unwrap_or(55);
        if temp >= crit_t {
            score -= 25;
            critical = true;
            warnings.push(format!(
                "Suhu disk terlalu tinggi ({temp} °C, batas kritis {crit_t} °C)! Dinginkan perangkat sebelum Deep Scan panjang."
            ));
        } else if temp >= warn_t {
            score -= 10;
            caution = true;
            warnings.push(format!(
                "Suhu disk cukup hangat ({temp} °C). Pastikan ventilasi baik saat memindai."
            ));
        }
    }

    let has_any_telemetry = report.temperature_celsius.is_some()
        || report.wear_level_percent.is_some()
        || report.power_on_hours.is_some()
        || report.reallocated_sectors.is_some()
        || report.media_errors.is_some()
        || !report.attributes.is_empty();

    report.health_score = score.clamp(0, 100) as u8;
    report.warnings = warnings;
    report.recommend_backup = critical || report.health_score < 70;
    report.health_level = if critical {
        DiskHealthLevel::Critical
    } else if caution {
        DiskHealthLevel::Caution
    } else if has_any_telemetry {
        DiskHealthLevel::Healthy
    } else {
        DiskHealthLevel::Unknown
    };
}

/// Lists S.M.A.R.T. health reports for all detected physical disks on the host machine.
pub fn list_disk_smart_reports() -> Vec<DiskSmartReport> {
    #[cfg(windows)]
    {
        windows_smart::collect_all_disk_smart()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
mod windows_smart {
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::{
        GET_LENGTH_INFORMATION, IOCTL_DISK_GET_LENGTH_INFO, IOCTL_STORAGE_QUERY_PROPERTY,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    use super::*;
    use crate::io::windows::enumerate_volumes;

    // Win32 IOCTL & Storage Property constants (from winioctl.h)
    const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x002D_1100;
    const PROP_STORAGE_DEVICE_PROPERTY: u32 = 0;
    const PROP_STORAGE_DEVICE_SEEK_PENALTY: u32 = 7;
    const PROP_STORAGE_DEVICE_PROTOCOL_SPECIFIC: u32 = 50;
    const PROP_STORAGE_DEVICE_TEMPERATURE: u32 = 52;
    const QUERY_STANDARD: u32 = 0;
    const PROTOCOL_TYPE_NVME: u32 = 3;
    const NVME_DATA_TYPE_LOG_PAGE: u32 = 2;
    const NVME_LOG_PAGE_HEALTH_INFO: u32 = 2;

    #[repr(C)]
    struct StoragePropertyQueryRaw {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 4],
    }

    #[repr(C)]
    struct StorageProtocolSpecificData {
        protocol_type: u32,
        data_type: u32,
        protocol_data_request_value: u32,
        protocol_data_request_sub_value: u32,
        protocol_data_offset: u32,
        protocol_data_length: u32,
        fixed_protocol_return_data: u32,
        protocol_data_request_sub_value2: u32,
        protocol_data_request_sub_value3: u32,
        protocol_data_request_sub_value4: u32,
    }

    #[repr(C)]
    struct NvmeHealthQueryBuffer {
        property_id: u32,
        query_type: u32,
        protocol_data: StorageProtocolSpecificData,
        health_log: [u8; 512],
    }

    #[repr(C)]
    struct StoragePredictFailureRaw {
        predict_failure: u32,
        vendor_specific: [u8; 512],
    }

    #[repr(C)]
    struct StorageTemperatureInfo {
        index: u16,
        temperature: i16,
        over_threshold: i16,
        under_threshold: i16,
        over_threshold_changeable: u8,
        under_threshold_changeable: u8,
        event_generated: u8,
        reserved0: u8,
        reserved1: u32,
    }

    #[repr(C)]
    struct StorageTemperatureDataDescriptor {
        version: u32,
        size: u32,
        critical_temperature: i16,
        warning_temperature: i16,
        info_count: u16,
        reserved0: [u8; 2],
        reserved1: [u32; 2],
        temperature_info: [StorageTemperatureInfo; 4],
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn extract_cstr(buf: &[u8], offset: usize) -> String {
        if offset == 0 || offset >= buf.len() {
            return String::new();
        }
        let end = buf[offset..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| offset + p)
            .unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[offset..end])
            .trim()
            .to_string()
    }

    fn bus_type_name(bus: u8) -> &'static str {
        match bus {
            1 => "SCSI",
            3 => "ATA",
            7 => "USB",
            8 => "RAID",
            10 => "SAS",
            11 => "SATA",
            12 => "SD",
            13 => "MMC",
            17 => "NVMe",
            _ => "Unknown",
        }
    }

    fn open_physical_disk(path: &str, access: u32) -> Option<HANDLE> {
        let wide = to_wide_null(path);
        unsafe {
            match CreateFileW(
                PCWSTR(wide.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) {
                Ok(h) if !h.is_invalid() => Some(h),
                _ => None,
            }
        }
    }

    pub fn collect_all_disk_smart() -> Vec<DiskSmartReport> {
        // Group logical drive letters by their physical disk index
        let volumes = enumerate_volumes();
        let mut disk_map: BTreeMap<u32, (Vec<String>, MediaType, u64)> = BTreeMap::new();
        for v in &volumes {
            if let Some(idx) = v.physical_disk_index {
                let entry = disk_map
                    .entry(idx)
                    .or_insert_with(|| (Vec::new(), v.media_type, 0));
                if let Some(mp) = &v.mount_point {
                    let letter = mp.trim_end_matches('\\').to_string();
                    if !entry.0.contains(&letter) {
                        entry.0.push(letter);
                    }
                }
                entry.2 = entry.2.saturating_add(v.total_bytes);
            }
        }

        // Also probe PhysicalDrive0..7 in case an unmounted or raw disk has no drive letter
        for idx in 0..8u32 {
            if disk_map.contains_key(&idx) {
                continue;
            }
            let dev_path = format!(r"\\.\PhysicalDrive{idx}");
            if let Some(h) = open_physical_disk(&dev_path, 0) {
                unsafe {
                    let _ = CloseHandle(h);
                }
                disk_map.insert(idx, (Vec::new(), MediaType::Unknown, 0));
            }
        }

        let mut reports = Vec::new();
        for (idx, (letters, hint_media, fallback_bytes)) in disk_map {
            reports.push(query_single_physical_disk(
                idx,
                letters,
                hint_media,
                fallback_bytes,
            ));
        }

        reports
    }

    fn query_single_physical_disk(
        disk_index: u32,
        drive_letters: Vec<String>,
        hint_media: MediaType,
        fallback_bytes: u64,
    ) -> DiskSmartReport {
        let device_path = format!(r"\\.\PhysicalDrive{disk_index}");

        // Prefer GENERIC_READ (strictly read-only), fallback to metadata-only handle (access = 0)
        let (handle_opt, has_read_access) =
            if let Some(h) = open_physical_disk(&device_path, GENERIC_READ.0) {
                (Some(h), true)
            } else {
                (open_physical_disk(&device_path, 0), false)
            };

        let mut report = DiskSmartReport {
            physical_disk_index: disk_index,
            device_path: device_path.clone(),
            drive_letters,
            model: format!("Physical Drive {disk_index}"),
            serial_number: String::new(),
            firmware_revision: String::new(),
            bus_type: "Unknown".into(),
            media_type: hint_media,
            total_bytes: fallback_bytes,
            health_level: DiskHealthLevel::Unknown,
            health_score: 100,
            predict_failure: false,
            temperature_celsius: None,
            temperature_warning_c: None,
            temperature_critical_c: None,
            wear_level_percent: None,
            available_spare_percent: None,
            power_on_hours: None,
            power_cycles: None,
            reallocated_sectors: None,
            pending_sectors: None,
            uncorrectable_errors: None,
            media_errors: None,
            data_written_bytes: None,
            data_read_bytes: None,
            recommend_backup: false,
            warnings: Vec::new(),
            attributes: Vec::new(),
            requires_admin: !has_read_access,
            protocol_source: "Metadata Only".into(),
        };

        let Some(h) = handle_opt else {
            report.requires_admin = true;
            evaluate_disk_health(&mut report);
            return report;
        };

        unsafe {
            // 1. Total physical disk length
            let mut len_info: GET_LENGTH_INFORMATION = zeroed();
            let mut returned = 0u32;
            if DeviceIoControl(
                h,
                IOCTL_DISK_GET_LENGTH_INFO,
                None,
                0,
                Some((&mut len_info as *mut GET_LENGTH_INFORMATION).cast()),
                size_of::<GET_LENGTH_INFORMATION>() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
                && len_info.Length > 0
            {
                report.total_bytes = len_info.Length as u64;
            }

            // 2. StorageDeviceProperty -> model, serial, firmware, bus type
            let query = StoragePropertyQueryRaw {
                property_id: PROP_STORAGE_DEVICE_PROPERTY,
                query_type: QUERY_STANDARD,
                additional_parameters: [0; 4],
            };
            let mut desc_buf = vec![0u8; 1024];
            let mut out_len = 0u32;
            if DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&query as *const StoragePropertyQueryRaw).cast()),
                size_of::<StoragePropertyQueryRaw>() as u32,
                Some(desc_buf.as_mut_ptr().cast()),
                desc_buf.len() as u32,
                Some(&mut out_len),
                None,
            )
            .is_ok()
                && out_len >= 36
            {
                let vendor_off = u32::from_le_bytes(desc_buf[12..16].try_into().unwrap()) as usize;
                let prod_off = u32::from_le_bytes(desc_buf[16..20].try_into().unwrap()) as usize;
                let rev_off = u32::from_le_bytes(desc_buf[20..24].try_into().unwrap()) as usize;
                let ser_off = u32::from_le_bytes(desc_buf[24..28].try_into().unwrap()) as usize;
                let bus = desc_buf[28];

                let vendor = extract_cstr(&desc_buf, vendor_off);
                let prod = extract_cstr(&desc_buf, prod_off);
                let model = if !vendor.is_empty() && !prod.to_ascii_lowercase().starts_with(&vendor.to_ascii_lowercase()) {
                    format!("{vendor} {prod}").trim().to_string()
                } else {
                    prod
                };
                if !model.is_empty() {
                    report.model = model;
                }
                report.firmware_revision = extract_cstr(&desc_buf, rev_off);
                report.serial_number = extract_cstr(&desc_buf, ser_off);
                report.bus_type = bus_type_name(bus).to_string();
                if bus == 17 {
                    report.media_type = MediaType::Ssd;
                } else if bus == 7 && report.media_type == MediaType::Unknown {
                    report.media_type = MediaType::Removable;
                }
            }

            // 3. Seek penalty if media_type is still Unknown
            if report.media_type == MediaType::Unknown {
                let sp_query = StoragePropertyQueryRaw {
                    property_id: PROP_STORAGE_DEVICE_SEEK_PENALTY,
                    query_type: QUERY_STANDARD,
                    additional_parameters: [0; 4],
                };
                let mut sp_out = [0u8; 16];
                let mut sp_len = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&sp_query as *const StoragePropertyQueryRaw).cast()),
                    size_of::<StoragePropertyQueryRaw>() as u32,
                    Some(sp_out.as_mut_ptr().cast()),
                    sp_out.len() as u32,
                    Some(&mut sp_len),
                    None,
                )
                .is_ok()
                    && sp_len >= 12
                {
                    report.media_type = if sp_out[8] != 0 {
                        MediaType::Hdd
                    } else {
                        MediaType::Ssd
                    };
                }
            }

            // 4. StorageDeviceTemperatureProperty (modern Windows 10/11 native temperature sensor)
            let temp_query = StoragePropertyQueryRaw {
                property_id: PROP_STORAGE_DEVICE_TEMPERATURE,
                query_type: QUERY_STANDARD,
                additional_parameters: [0; 4],
            };
            let mut temp_desc: StorageTemperatureDataDescriptor = zeroed();
            let mut temp_len = 0u32;
            if DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&temp_query as *const StoragePropertyQueryRaw).cast()),
                size_of::<StoragePropertyQueryRaw>() as u32,
                Some((&mut temp_desc as *mut StorageTemperatureDataDescriptor).cast()),
                size_of::<StorageTemperatureDataDescriptor>() as u32,
                Some(&mut temp_len),
                None,
            )
            .is_ok()
                && temp_desc.info_count > 0
            {
                let t = temp_desc.temperature_info[0].temperature as i32;
                if (-10..=120).contains(&t) && t != 0 {
                    report.temperature_celsius = Some(t);
                    report.protocol_source = "Storage Temperature API".into();
                }
                if temp_desc.warning_temperature > 0 && temp_desc.warning_temperature < 150 {
                    report.temperature_warning_c = Some(temp_desc.warning_temperature as i32);
                }
                if temp_desc.critical_temperature > 0 && temp_desc.critical_temperature < 150 {
                    report.temperature_critical_c = Some(temp_desc.critical_temperature as i32);
                }
            }

            // 5. NVMe SMART / Health Information Log Page (0x02)
            let mut nvme_got = false;
            if report.bus_type == "NVMe" || report.media_type == MediaType::Ssd {
                let mut nvme_buf: NvmeHealthQueryBuffer = zeroed();
                nvme_buf.property_id = PROP_STORAGE_DEVICE_PROTOCOL_SPECIFIC;
                nvme_buf.query_type = QUERY_STANDARD;
                nvme_buf.protocol_data.protocol_type = PROTOCOL_TYPE_NVME;
                nvme_buf.protocol_data.data_type = NVME_DATA_TYPE_LOG_PAGE;
                nvme_buf.protocol_data.protocol_data_request_value = NVME_LOG_PAGE_HEALTH_INFO;
                nvme_buf.protocol_data.protocol_data_offset =
                    size_of::<StorageProtocolSpecificData>() as u32;
                nvme_buf.protocol_data.protocol_data_length = 512;

                let mut nvme_out_len = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&nvme_buf as *const NvmeHealthQueryBuffer).cast()),
                    size_of::<NvmeHealthQueryBuffer>() as u32,
                    Some((&mut nvme_buf as *mut NvmeHealthQueryBuffer).cast()),
                    size_of::<NvmeHealthQueryBuffer>() as u32,
                    Some(&mut nvme_out_len),
                    None,
                )
                .is_ok()
                {
                    if let Some(parsed) = parse_nvme_health_log(&nvme_buf.health_log) {
                        nvme_got = true;
                        report.protocol_source = "NVMe Health Log (0x02)".into();
                        report.temperature_celsius = Some(parsed.temperature_celsius);
                        report.available_spare_percent = Some(parsed.available_spare);
                        report.wear_level_percent = Some(parsed.percentage_used);
                        report.power_on_hours = Some(parsed.power_on_hours);
                        report.power_cycles = Some(parsed.power_cycles);
                        report.media_errors = Some(parsed.media_errors);
                        report.data_read_bytes = Some(parsed.data_read_bytes);
                        report.data_written_bytes = Some(parsed.data_written_bytes);
                        if parsed.critical_warning != 0 {
                            report.predict_failure = true;
                        }
                        report.attributes = parsed.attributes;
                    }
                }
            }

            // 6. ATA / SATA S.M.A.R.T. via IOCTL_STORAGE_PREDICT_FAILURE
            if !nvme_got && has_read_access {
                let mut predict: StoragePredictFailureRaw = zeroed();
                let mut pred_len = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_PREDICT_FAILURE,
                    None,
                    0,
                    Some((&mut predict as *mut StoragePredictFailureRaw).cast()),
                    size_of::<StoragePredictFailureRaw>() as u32,
                    Some(&mut pred_len),
                    None,
                )
                .is_ok()
                {
                    report.predict_failure = predict.predict_failure != 0;
                    let ata = parse_ata_smart_table(&predict.vendor_specific);
                    if !ata.attributes.is_empty() {
                        report.protocol_source = "ATA S.M.A.R.T.".into();
                        if ata.temperature_celsius.is_some() {
                            report.temperature_celsius = ata.temperature_celsius;
                        }
                        report.wear_level_percent = ata.wear_level_percent;
                        report.power_on_hours = ata.power_on_hours;
                        report.power_cycles = ata.power_cycles;
                        report.reallocated_sectors = ata.reallocated_sectors;
                        report.pending_sectors = ata.pending_sectors;
                        report.uncorrectable_errors = ata.uncorrectable_errors;
                        report.attributes = ata.attributes;
                    }
                }
            }

            let _ = CloseHandle(h);
        }

        evaluate_disk_health(&mut report);
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvme_health_log_and_evaluates_wear_and_errors() {
        let mut log = [0u8; 512];
        log[0] = 0x00; // critical warning = 0
        let kelvin: u16 = 315; // 42 C
        log[1..3].copy_from_slice(&kelvin.to_le_bytes());
        log[3] = 98; // available spare 98%
        log[4] = 10; // spare threshold 10%
        log[5] = 14; // percentage used 14%
        log[48..56].copy_from_slice(&20_000_000u64.to_le_bytes()); // ~10.24 TB written
        log[112..120].copy_from_slice(&450u64.to_le_bytes()); // power cycles
        log[128..136].copy_from_slice(&1234u64.to_le_bytes()); // power-on hours
        log[160..168].copy_from_slice(&0u64.to_le_bytes()); // 0 media errors

        let parsed = parse_nvme_health_log(&log).expect("NVMe parse failed");
        assert_eq!(parsed.temperature_celsius, 42);
        assert_eq!(parsed.available_spare, 98);
        assert_eq!(parsed.percentage_used, 14);
        assert_eq!(parsed.power_on_hours, 1234);
        assert_eq!(parsed.media_errors, 0);
        assert!(parsed.attributes.len() >= 8);
    }

    #[test]
    fn parses_ata_smart_and_flags_pending_sectors_as_critical_backup_recommended() {
        let mut page = [0u8; 512];
        // Entry 0: Reallocated Sectors (0x05) = 3
        page[2] = 0x05;
        page[5] = 98;
        page[6] = 98;
        page[7..11].copy_from_slice(&3u32.to_le_bytes());

        // Entry 1: Pending Sectors (0xC5) = 5 -> CRITICAL!
        let e1 = 2 + 12;
        page[e1] = 0xC5;
        page[e1 + 3] = 95;
        page[e1 + 4] = 95;
        page[e1 + 5..e1 + 9].copy_from_slice(&5u32.to_le_bytes());

        // Entry 2: Temperature (0xC2) = 44 C
        let e2 = 2 + 24;
        page[e2] = 0xC2;
        page[e2 + 3] = 56;
        page[e2 + 4] = 40;
        page[e2 + 5] = 44;

        let ata = parse_ata_smart_table(&page);
        assert_eq!(ata.reallocated_sectors, Some(3));
        assert_eq!(ata.pending_sectors, Some(5));
        assert_eq!(ata.temperature_celsius, Some(44));

        let mut report = DiskSmartReport {
            physical_disk_index: 1,
            device_path: r"\\.\PhysicalDrive1".into(),
            drive_letters: vec!["D:".into()],
            model: "Test HDD".into(),
            serial_number: "TEST123".into(),
            firmware_revision: "1.0".into(),
            bus_type: "SATA".into(),
            media_type: MediaType::Hdd,
            total_bytes: 1_000_000_000_000,
            health_level: DiskHealthLevel::Unknown,
            health_score: 100,
            predict_failure: false,
            temperature_celsius: ata.temperature_celsius,
            temperature_warning_c: None,
            temperature_critical_c: None,
            wear_level_percent: None,
            available_spare_percent: None,
            power_on_hours: None,
            power_cycles: None,
            reallocated_sectors: ata.reallocated_sectors,
            pending_sectors: ata.pending_sectors,
            uncorrectable_errors: None,
            media_errors: None,
            data_written_bytes: None,
            data_read_bytes: None,
            recommend_backup: false,
            warnings: Vec::new(),
            attributes: ata.attributes,
            requires_admin: false,
            protocol_source: "ATA S.M.A.R.T.".into(),
        };
        evaluate_disk_health(&mut report);
        assert_eq!(report.health_level, DiskHealthLevel::Critical);
        assert!(report.recommend_backup);
        assert!(report.health_score < 80);
        assert!(!report.warnings.is_empty());
    }
}
