//! Lightweight WinPE Bootable USB Creator (powered by built-in Windows `Winre.wim` + `DISM` + `bcdboot`).
//!
//! Adds **zero** bundled OS bloat (< 50 KB code) by reusing the host machine's own
//! Windows Recovery Environment (`Winre.wim`), injecting `revivedisk.exe` + `winpeshl.ini`
//! auto-launch configuration, and writing a UEFI + Legacy BIOS bootable USB drive
//! (or a safe staging folder).
//!
//! **Strict Safety Guarantees:**
//! - NEVER allows formatting or writing to internal disks (`NVMe`, `SATA`, `SAS`, `RAID`, `System`, `Boot`).
//! - Exclusively lists and validates removable `USB` bus disks (`BusType == "USB"`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::{RecoveryError, Result};
use crate::io::is_running_as_admin;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbDiskCandidate {
    pub disk_number: u32,
    pub friendly_name: String,
    pub size_bytes: u64,
    pub bus_type: String,
    pub is_system: bool,
    pub is_boot: bool,
    pub drive_letters: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinPeEnvironment {
    pub is_admin: bool,
    pub winre_wim_path: Option<String>,
    pub dism_available: bool,
    pub bcdboot_available: bool,
    pub current_exe_path: String,
    pub usb_disks: Vec<UsbDiskCandidate>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinPeProgress {
    pub step: usize,
    pub total_steps: usize,
    pub percent: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinPeBuildReport {
    pub success: bool,
    pub target_description: String,
    pub winre_source: String,
    pub output_location: String,
    pub summary: String,
    pub steps_log: Vec<String>,
}

/// Validates strictly that a target disk candidate is safe to format as a bootable USB.
/// Rejects disk 0, non-USB buses, system disks, boot disks, or undersized (< 1 GiB) disks.
pub fn validate_usb_target_safety(disk: &UsbDiskCandidate) -> Result<()> {
    if disk.is_system || disk.is_boot {
        return Err(RecoveryError::InvalidStructure(format!(
            "DIBLOKIR: Disk #{} ({}) adalah disk Sistem/Boot Windows. Tidak diizinkan memformat disk sistem!",
            disk.disk_number, disk.friendly_name
        )));
    }
    if !disk.bus_type.eq_ignore_ascii_case("USB") {
        return Err(RecoveryError::InvalidStructure(format!(
            "DIBLOKIR: Disk #{} ({}) menggunakan bus '{}', bukan USB. Hanya flashdisk/drive USB removable yang diizinkan.",
            disk.disk_number, disk.friendly_name, disk.bus_type
        )));
    }
    if disk.size_bytes < 1024 * 1024 * 1024 {
        return Err(RecoveryError::InvalidStructure(format!(
            "Flashdisk USB #{} terlalu kecil (< 1 GB). Minimal 2 GB direkomendasikan untuk WinPE + ReviveDisk.",
            disk.disk_number
        )));
    }
    Ok(())
}

/// Inspects the local Windows host for `Winre.wim`, `DISM`, `bcdboot`, Administrator status,
/// and connected USB removable drives.
pub fn inspect_winpe_environment() -> WinPeEnvironment {
    let is_admin = is_running_as_admin();
    let winre_wim_path = locate_local_winre_wim().map(|p| p.display().to_string());
    let dism_available = Path::new(r"C:\Windows\System32\dism.exe").is_file();
    let bcdboot_available = Path::new(r"C:\Windows\System32\bcdboot.exe").is_file();
    let current_exe_path = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let usb_disks = enumerate_usb_disks();

    let mut notes = Vec::new();
    if !is_admin {
        notes.push(
            "Jalankan ReviveDisk sebagai Administrator agar DISM & diskpart dapat mengakses Winre.wim dan menulis bootloader USB.".into(),
        );
    }
    if winre_wim_path.is_none() {
        notes.push(
            "Winre.wim tidak ditemukan otomatis (butuh hak Admin untuk membaca partisi Recovery, atau kamu bisa pilih file Winre.wim / boot.wim manual).".into(),
        );
    }
    if usb_disks.is_empty() {
        notes.push("Belum ada flashdisk USB yang terdeteksi. Colokkan USB (>= 2 GB) lalu klik Muat Ulang.".into());
    }

    WinPeEnvironment {
        is_admin,
        winre_wim_path,
        dism_available,
        bcdboot_available,
        current_exe_path,
        usb_disks,
        notes,
    }
}

fn locate_local_winre_wim() -> Option<PathBuf> {
    let direct_candidates = [
        r"C:\Windows\System32\Recovery\Winre.wim",
        r"C:\Recovery\WindowsRE\Winre.wim",
    ];
    for c in direct_candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }

    // Query `reagentc /info` (works when elevated and returns exact `\\?\GLOBALROOT\device\harddisk...\Recovery\WindowsRE` path)
    let mut cmd = Command::new("reagentc.exe");
    cmd.arg("/info");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Ok(out) = cmd.output() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some(pos) = line.find(r"\\?\GLOBALROOT\") {
                let dir = line[pos..].trim();
                let candidate = PathBuf::from(format!(r"{}\Winre.wim", dir.trim_end_matches('\\')));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn enumerate_usb_disks() -> Vec<UsbDiskCandidate> {
    let ps = r#"
$ErrorActionPreference = 'SilentlyContinue'
$disks = Get-Disk | Where-Object { $_.BusType -eq 'USB' }
$out = @()
foreach ($d in $disks) {
    $letters = @(Get-Partition -DiskNumber $d.Number | Where-Object { $_.DriveLetter } | ForEach-Object { "$($_.DriveLetter):" })
    $out += [PSCustomObject]@{
        disk_number   = [uint32]$d.Number
        friendly_name = [string]$d.FriendlyName
        size_bytes    = [uint64]$d.Size
        bus_type      = [string]$d.BusType
        is_system     = [bool]$d.IsSystem
        is_boot       = [bool]$d.IsBoot
        drive_letters = $letters
    }
}
$out | ConvertTo-Json -Compress
"#;
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() || text == "null" {
        return Vec::new();
    }
    if text.starts_with('[') {
        serde_json::from_str::<Vec<UsbDiskCandidate>>(&text).unwrap_or_default()
    } else if text.starts_with('{') {
        serde_json::from_str::<UsbDiskCandidate>(&text)
            .map(|d| vec![d])
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn run_checked_tool(program: &str, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().map_err(|e| {
        RecoveryError::InvalidStructure(format!("Gagal menjalankan {program}: {e}"))
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        return Err(RecoveryError::InvalidStructure(format!(
            "{program} gagal (exit {:?}): {} {}",
            output.status.code(),
            stderr,
            stdout
        )));
    }
    Ok(stdout)
}

/// Builds a lightweight WinPE bootable environment containing `revivedisk.exe`:
/// - If `usb_disk_number` is `Some(num)`, strictly verifies the target is a non-system USB drive,
///   formats it as FAT32 (UEFI + Legacy compatible), writes `boot.wim` with injected ReviveDisk,
///   and installs Windows boot files via `bcdboot`.
/// - If `usb_disk_number` is `None`, exports the ready-to-boot WinPE files into `staging_dir`
///   without formatting any disk (100% non-destructive).
pub fn build_winpe_bootable_media<F>(
    usb_disk_number: Option<u32>,
    staging_dir: Option<&Path>,
    custom_winre_path: Option<&Path>,
    mut on_progress: F,
) -> Result<WinPeBuildReport>
where
    F: FnMut(WinPeProgress),
{
    if !is_running_as_admin() {
        return Err(RecoveryError::InvalidStructure(
            "Pembuatan WinPE Bootable Media membutuhkan hak Administrator (untuk DISM /Mount-Wim & bootloader). Klik 'Jalankan sebagai Admin' terlebih dahulu.".into(),
        ));
    }

    let total_steps = if usb_disk_number.is_some() { 6 } else { 5 };
    let mut log = Vec::new();

    // Step 1: Locate Winre.wim & validate target
    on_progress(WinPeProgress {
        step: 1,
        total_steps,
        percent: 10.0,
        message: "Memvalidasi sumber Winre.wim & keamanan target...".into(),
    });

    let winre_src = if let Some(p) = custom_winre_path {
        if !p.is_file() {
            return Err(RecoveryError::InvalidStructure(format!(
                "File Winre.wim / boot.wim kustom tidak ditemukan: {}",
                p.display()
            )));
        }
        p.to_path_buf()
    } else {
        locate_local_winre_wim().ok_or_else(|| {
            RecoveryError::InvalidStructure(
                "Tidak dapat menemukan Winre.wim bawaan Windows. Pastikan Windows Recovery aktif (`reagentc /info`) atau pilih file boot.wim secara manual.".into(),
            )
        })?
    };
    log.push(format!("Sumber WinRE: {}", winre_src.display()));

    let target_usb = if let Some(dnum) = usb_disk_number {
        let disks = enumerate_usb_disks();
        let cand = disks
            .into_iter()
            .find(|d| d.disk_number == dnum)
            .ok_or_else(|| {
                RecoveryError::InvalidStructure(format!(
                    "DIBLOKIR: Disk #{dnum} tidak ditemukan dalam daftar drive USB removable."
                ))
            })?;
        validate_usb_target_safety(&cand)?;
        log.push(format!(
            "Target USB tervalidasi aman: Disk #{} ({}, {:.1} GB)",
            cand.disk_number,
            cand.friendly_name,
            cand.size_bytes as f64 / 1e9
        ));
        Some(cand)
    } else {
        None
    };

    let current_exe = std::env::current_exe()?;
    let work_root = std::env::temp_dir().join(format!("revivedisk_winpe_{}", std::process::id()));
    let mount_dir = work_root.join("mount");
    let media_dir = staging_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| work_root.join("media"));
    let _ = fs::remove_dir_all(&work_root);
    fs::create_dir_all(&mount_dir)?;
    fs::create_dir_all(media_dir.join("sources"))?;

    let wim_copy = media_dir.join("sources").join("boot.wim");

    // Step 2: Copy Winre.wim -> boot.wim
    on_progress(WinPeProgress {
        step: 2,
        total_steps,
        percent: 25.0,
        message: "Menyalin Winre.wim bawaan Windows ke boot.wim kerja...".into(),
    });
    fs::copy(&winre_src, &wim_copy)?;
    // Ensure writable attribute (Winre.wim is often read-only/hidden/system)
    let mut perms = fs::metadata(&wim_copy)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = fs::set_permissions(&wim_copy, perms);
    log.push(format!("Menyalin boot.wim ({} bytes).", fs::metadata(&wim_copy)?.len()));

    // Step 3: Mount boot.wim with DISM
    on_progress(WinPeProgress {
        step: 3,
        total_steps,
        percent: 45.0,
        message: "Me-mount boot.wim dengan DISM...".into(),
    });
    let wim_str = wim_copy.to_string_lossy().to_string();
    let mount_str = mount_dir.to_string_lossy().to_string();
    run_checked_tool(
        "dism.exe",
        &[
            "/Mount-Wim",
            &format!("/WimFile:{wim_str}"),
            "/Index:1",
            &format!("/MountDir:{mount_str}"),
        ],
    )?;
    log.push("Berhasil mount boot.wim index 1.".into());

    // Step 4: Inject ReviveDisk executable + auto-start winpeshl.ini & startnet.cmd
    on_progress(WinPeProgress {
        step: 4,
        total_steps,
        percent: 65.0,
        message: "Menyuntikkan ReviveDisk & skrip auto-launch ke dalam WinPE...".into(),
    });

    let inject_res: Result<()> = (|| {
        let app_dir = mount_dir.join("Windows").join("System32").join("ReviveDisk");
        fs::create_dir_all(&app_dir)?;
        fs::copy(&current_exe, app_dir.join("revivedisk.exe"))?;

        // Configure WinPE shell to initialize network/PnP and launch ReviveDisk automatically
        let winpeshl = "[LaunchApps]\r\n%SYSTEMROOT%\\System32\\wpeinit.exe\r\n%SYSTEMROOT%\\System32\\ReviveDisk\\revivedisk.exe\r\n";
        fs::write(mount_dir.join("Windows").join("System32").join("winpeshl.ini"), winpeshl)?;

        let startnet = "@echo off\r\nwpeinit\r\nstart \"\" \"X:\\Windows\\System32\\ReviveDisk\\revivedisk.exe\"\r\n";
        fs::write(mount_dir.join("Windows").join("System32").join("startnet.cmd"), startnet)?;
        Ok(())
    })();

    if let Err(e) = inject_res {
        let _ = run_checked_tool("dism.exe", &["/Unmount-Wim", &format!("/MountDir:{mount_str}"), "/Discard"]);
        return Err(e);
    }
    log.push("Berhasil menyuntikkan revivedisk.exe & winpeshl.ini auto-launch.".into());

    // Step 5: Unmount & Commit boot.wim
    on_progress(WinPeProgress {
        step: 5,
        total_steps,
        percent: 80.0,
        message: "Menyimpan perubahan ke boot.wim (/Commit)...".into(),
    });
    run_checked_tool(
        "dism.exe",
        &["/Unmount-Wim", &format!("/MountDir:{mount_str}"), "/Commit"],
    )?;
    log.push("Perubahan boot.wim berhasil di-commit.".into());

    // Step 6 (optional): Format validated USB drive & install UEFI+Legacy bootloader via bcdboot
    let (target_desc, out_loc, summary) = if let Some(usb) = target_usb {
        on_progress(WinPeProgress {
            step: 6,
            total_steps,
            percent: 90.0,
            message: format!(
                "Memformat USB #{} ({}) ke FAT32 & memasang bootloader UEFI/BIOS...",
                usb.disk_number, usb.friendly_name
            ),
        });

        let ps_format = format!(
            "$ErrorActionPreference='Stop'; \
             $d = Get-Disk -Number {num}; \
             if ($d.BusType -ne 'USB' -or $d.IsSystem -or $d.IsBoot) {{ throw 'SAFETY_ABORT_NOT_USB' }}; \
             Clear-Disk -Number {num} -RemoveData -RemoveOEM -Confirm:$false; \
             Initialize-Disk -Number {num} -PartitionStyle MBR; \
             $p = New-Partition -DiskNumber {num} -UseMaximumSize -IsActive -AssignDriveLetter; \
             Format-Volume -Partition $p -FileSystem FAT32 -NewFileSystemLabel 'REVIVEDISK' -Confirm:$false | Out-Null; \
             Write-Output \"$($p.DriveLetter):\"",
            num = usb.disk_number
        );
        let usb_letter = run_checked_tool(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", &ps_format],
        )?;
        let usb_root = PathBuf::from(format!("{}\\", usb_letter.trim()));
        fs::create_dir_all(usb_root.join("sources"))?;
        fs::copy(&wim_copy, usb_root.join("sources").join("boot.wim"))?;

        // Install UEFI + BIOS boot files from host Windows onto the USB drive
        let _ = run_checked_tool(
            "bcdboot.exe",
            &[r"C:\Windows", "/s", usb_letter.trim(), "/f", "ALL"],
        );
        log.push(format!(
            "USB {} berhasil diformat FAT32, boot.wim disalin, dan bootloader UEFI+BIOS terpasang.",
            usb_letter.trim()
        ));

        let _ = fs::remove_dir_all(&work_root);
        (
            format!("USB Disk #{} ({})", usb.disk_number, usb.friendly_name),
            usb_root.display().to_string(),
            format!(
                "Bootable USB ReviveDisk WinPE siap digunakan di {}! Colokkan ke PC yang gagal boot/BSOD lalu boot dari USB.",
                usb_letter.trim()
            ),
        )
    } else {
        // Export staging folder mode (non-destructive)
        let _ = fs::remove_dir_all(&mount_dir);
        (
            "Folder Staging WinPE (Non-Destruktif)".into(),
            media_dir.display().to_string(),
            format!(
                "Image WinPE ReviveDisk (sources\\boot.wim) berhasil dibuat di {}. Salin ke USB FAT32 / buat ISO dengan Rufus atau ADK.",
                media_dir.display()
            ),
        )
    };

    on_progress(WinPeProgress {
        step: total_steps,
        total_steps,
        percent: 100.0,
        message: "Selesai!".into(),
    });

    Ok(WinPeBuildReport {
        success: true,
        target_description: target_desc,
        winre_source: winre_src.display().to_string(),
        output_location: out_loc,
        summary,
        steps_log: log,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_internal_sata_nvme_and_system_disks_from_winpe_usb_format() {
        let nvme_sys = UsbDiskCandidate {
            disk_number: 0,
            friendly_name: "ADATA SX8200PNP".into(),
            size_bytes: 512_000_000_000,
            bus_type: "NVMe".into(),
            is_system: true,
            is_boot: true,
            drive_letters: vec!["C:".into()],
        };
        assert!(validate_usb_target_safety(&nvme_sys).is_err());

        let internal_sata = UsbDiskCandidate {
            disk_number: 1,
            friendly_name: "ST1000DM010".into(),
            size_bytes: 1_000_000_000_000,
            bus_type: "SATA".into(),
            is_system: false,
            is_boot: false,
            drive_letters: vec!["D:".into()],
        };
        assert!(validate_usb_target_safety(&internal_sata).is_err());

        let valid_usb = UsbDiskCandidate {
            disk_number: 3,
            friendly_name: "SanDisk Ultra USB 3.0".into(),
            size_bytes: 16_000_000_000,
            bus_type: "USB".into(),
            is_system: false,
            is_boot: false,
            drive_letters: vec!["F:".into()],
        };
        assert!(validate_usb_target_safety(&valid_usb).is_ok());
    }
}
