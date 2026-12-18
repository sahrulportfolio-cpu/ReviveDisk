use serde::{Deserialize, Serialize};

use crate::error::{RecoveryError, Result};
use crate::io::RawReader;

/// Result of attempting to unlock a BitLocker-encrypted Windows volume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitLockerUnlockResult {
    pub success: bool,
    pub drive_letter: String,
    pub message: String,
}

/// Validates and canonicalizes a 48-digit Windows BitLocker Recovery Password.
///
/// Per Microsoft's BitLocker specification, a recovery password consists of 8 groups of
/// 6 decimal digits where each 6-digit group `g` satisfies:
/// - `g % 11 == 0` (built-in modulo-11 checksum), and
/// - `g / 11 <= 65535` (encodes a 16-bit chunk of the 128-bit intermediate key).
pub fn validate_bitlocker_recovery_key(raw: &str) -> Result<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 48 {
        return Err(RecoveryError::InvalidStructure(format!(
            "BitLocker Recovery Key harus terdiri dari tepat 48 digit angka (terdeteksi {} digit).",
            digits.len()
        )));
    }

    let mut groups = Vec::with_capacity(8);
    for idx in 0..8 {
        let g = &digits[idx * 6..(idx + 1) * 6];
        let val: u32 = g.parse().map_err(|_| {
            RecoveryError::InvalidStructure("Format digit BitLocker Recovery Key tidak valid.".into())
        })?;
        if val % 11 != 0 || (val / 11) > 65535 {
            return Err(RecoveryError::InvalidStructure(format!(
                "Grup ke-{} ({g}) gagal verifikasi checksum BitLocker (modulo-11). Periksa kembali kemungkinan salah ketik.",
                idx + 1
            )));
        }
        groups.push(g);
    }

    Ok(groups.join("-"))
}

/// Unlocks a BitLocker-encrypted Windows volume using a 48-digit Recovery Key (or Password)
/// via Windows' native `manage-bde.exe` (requires Administrator privileges).
/// Strictly does NOT modify user data; only mounts the decrypted volume interface in Windows.
pub fn unlock_bitlocker_volume(
    drive_letter: &str,
    secret: &str,
    use_password: bool,
) -> Result<BitLockerUnlockResult> {
    let clean_drive = drive_letter.trim().trim_end_matches('\\').to_ascii_uppercase();
    if clean_drive.len() != 2
        || !clean_drive.as_bytes()[0].is_ascii_alphabetic()
        || clean_drive.as_bytes()[1] != b':'
    {
        return Err(RecoveryError::InvalidStructure(format!(
            "Huruf drive tidak valid untuk BitLocker unlock: \"{drive_letter}\" (contoh: D:)."
        )));
    }

    let normalized_secret = if use_password {
        if secret.is_empty() {
            return Err(RecoveryError::InvalidStructure(
                "Kata sandi BitLocker tidak boleh kosong.".into(),
            ));
        }
        secret.to_string()
    } else {
        validate_bitlocker_recovery_key(secret)?
    };

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let flag = if use_password {
            "-Password"
        } else {
            "-RecoveryPassword"
        };

        let output = Command::new("manage-bde.exe")
            .args(["-unlock", &clean_drive, flag, &normalized_secret])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| {
                RecoveryError::Io(std::io::Error::new(
                    e.kind(),
                    format!("Gagal menjalankan manage-bde.exe: {e}"),
                ))
            })?;

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let combined = if stderr.is_empty() {
            stdout
        } else if stdout.is_empty() {
            stderr
        } else {
            format!("{stdout}\n{stderr}")
        };

        if output.status.success() {
            Ok(BitLockerUnlockResult {
                success: true,
                drive_letter: clean_drive.clone(),
                message: format!(
                    "Volume {clean_drive} berhasil dibuka kuncinya. Anda sekarang dapat memindai partisi secara normal."
                ),
            })
        } else {
            let hint = if combined.to_ascii_lowercase().contains("access")
                || combined.to_ascii_lowercase().contains("elevat")
            {
                "Jalankan ReviveDisk sebagai Administrator terlebih dahulu untuk membuka kunci BitLocker."
            } else if combined.is_empty() {
                "Kunci pemulihan/kata sandi tidak cocok atau volume sudah terbuka."
            } else {
                combined.as_str()
            };
            Ok(BitLockerUnlockResult {
                success: false,
                drive_letter: clean_drive,
                message: hint.to_string(),
            })
        }
    }

    #[cfg(not(windows))]
    {
        let _ = normalized_secret;
        Err(RecoveryError::UnsupportedFileSystem {
            details: "BitLocker unlock hanya didukung pada sistem operasi Windows.".into(),
        })
    }
}

/// Detailed metadata extracted from a Windows BitLocker (FVE) encrypted volume header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitLockerInfo {
    pub is_encrypted: bool,
    pub version: String,
    pub fve_metadata_offset: Option<u64>,
    pub volume_guid: Option<String>,
    pub description: String,
}

/// Checks whether a 512-byte volume boot sector contains the Windows BitLocker (`-FVE-FS-`) signature.
pub fn detect_bitlocker_boot_sector(boot: &[u8]) -> Option<BitLockerInfo> {
    if boot.len() < 512 {
        return None;
    }
    if &boot[3..11] != b"-FVE-FS-" {
        return None;
    }

    // Standard BitLocker Windows 7/8/10/11 stores the Volume GUID at 0xA0..0xB0
    // and up to 3 FVE metadata block offsets (u64 LE) at 0xB0, 0xB8, 0xC0.
    let mut guid_str = None;
    let mut meta_off = None;

    if boot.len() >= 0xC8 {
        let guid = &boot[0xA0..0xB0];
        if !guid.iter().all(|&b| b == 0) {
            guid_str = Some(format_guid_le(guid));
        }

        for off_pos in [0xB0usize, 0xB8, 0xC0] {
            let candidate = u64::from_le_bytes(boot[off_pos..off_pos + 8].try_into().unwrap());
            if candidate >= 512 && candidate < (1u64 << 50) {
                meta_off = Some(candidate);
                break;
            }
        }
    }

    // Also check BitLocker Vista metadata offset at 0x1C0 if Win7+ offsets are zero
    if meta_off.is_none() && boot.len() >= 0x1C8 {
        let vista_cand = u64::from_le_bytes(boot[0x1C0..0x1C8].try_into().unwrap());
        if vista_cand >= 512 && vista_cand < (1u64 << 50) {
            meta_off = Some(vista_cand);
        }
    }

    // BitLocker To Go (FAT/exFAT) often uses OEM signature "-FVE-FS-" with FAT BPB fields
    let is_to_go = boot.len() >= 90 && (&boot[82..90] == b"FAT32   " || &boot[54..62] == b"FAT16   ");
    let version = if is_to_go {
        "BitLocker To Go".to_string()
    } else {
        "BitLocker (FVE)".to_string()
    };

    Some(BitLockerInfo {
        is_encrypted: true,
        version: version.clone(),
        fve_metadata_offset: meta_off,
        volume_guid: guid_str,
        description: format!(
            "Volume terenkripsi {version}. Buka kunci BitLocker terlebih dahulu di Windows Explorer atau `manage-bde -unlock` agar ReviveDisk dapat memindai file secara aman."
        ),
    })
}

/// Deeply inspects a volume or partition slice at `offset` to confirm BitLocker FVE metadata version.
pub fn inspect_bitlocker_volume(reader: &dyn RawReader, offset: u64) -> Option<BitLockerInfo> {
    let mut boot = [0u8; 512];
    if reader.read_at(offset, &mut boot).unwrap_or(0) < 512 {
        return None;
    }

    let mut info = detect_bitlocker_boot_sector(&boot)?;

    if let Some(meta_rel) = info.fve_metadata_offset {
        let meta_abs = offset.saturating_add(meta_rel);
        let mut hdr = [0u8; 64];
        if meta_abs + 64 <= reader.size() && reader.read_at(meta_abs, &mut hdr).unwrap_or(0) >= 64 {
            if &hdr[0..8] == b"-FVE-FS-" {
                let ver = u16::from_le_bytes([hdr[10], hdr[11]]);
                info.version = match ver {
                    1 => "BitLocker v1 (Windows Vista)".to_string(),
                    2 => "BitLocker v2 (Windows 7/8/10/11)".to_string(),
                    other => format!("BitLocker v{other}"),
                };
                // FVE metadata block also contains the canonical Volume GUID at offset 0x10..0x20
                if info.volume_guid.is_none() && !hdr[0x10..0x20].iter().all(|&b| b == 0) {
                    info.volume_guid = Some(format_guid_le(&hdr[0x10..0x20]));
                }
                info.description = format!(
                    "Volume terenkripsi {} (metadata FVE terverifikasi). Buka kunci BitLocker di Windows terlebih dahulu agar sektor plaintext dapat dipindai.",
                    info.version
                );
            }
        }
    }

    Some(info)
}

fn format_guid_le(g: &[u8]) -> String {
    let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let d2 = u16::from_le_bytes([g[4], g[5]]);
    let d3 = u16::from_le_bytes([g[6], g[7]]);
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        d1, d2, d3, g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_bitlocker_fve_boot_sector_and_guid() {
        let mut boot = [0u8; 512];
        boot[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        boot[3..11].copy_from_slice(b"-FVE-FS-");
        // Sample GUID
        boot[0xA0..0xB0].copy_from_slice(&[
            0x44, 0x33, 0x22, 0x11, 0x66, 0x55, 0x88, 0x77, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
            0xFF, 0x01,
        ]);
        // Metadata offset = 0x10000
        boot[0xB0..0xB8].copy_from_slice(&0x10000u64.to_le_bytes());
        boot[510] = 0x55;
        boot[511] = 0xAA;

        let info = detect_bitlocker_boot_sector(&boot).expect("Must detect BitLocker");
        assert!(info.is_encrypted);
        assert_eq!(info.fve_metadata_offset, Some(0x10000));
        assert_eq!(
            info.volume_guid.as_deref(),
            Some("11223344-5566-7788-99AA-BBCCDDEEFF01")
        );
    }

    #[test]
    fn validates_bitlocker_48_digit_recovery_key_checksum() {
        // Every 6-digit group is a multiple of 11 and <= 65535*11 = 720885
        let valid_key = "110000-220000-330000-440000-550000-660000-000011-720885";
        let normalized = validate_bitlocker_recovery_key(valid_key).expect("Valid key must pass");
        assert_eq!(normalized, valid_key);

        // Changing 1 digit breaks modulo-11 checksum
        let bad_key = "110001-220000-330000-440000-550000-660000-000011-720885";
        assert!(validate_bitlocker_recovery_key(bad_key).is_err());

        // Exceeds 16-bit chunk range (720896 = 65536 * 11)
        let overflow_key = "720896-220000-330000-440000-550000-660000-000011-000000";
        assert!(validate_bitlocker_recovery_key(overflow_key).is_err());
    }
}
