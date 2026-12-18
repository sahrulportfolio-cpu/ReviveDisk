use serde::{Deserialize, Serialize};

use crate::error::{RecoveryError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtfsBootSector {
    pub bytes_per_sector: u32,
    pub sectors_per_cluster: u32,
    pub cluster_size: u64,
    pub total_sectors: u64,
    pub total_clusters: u64,
    pub mft_lcn: u64,
    pub mft_mirr_lcn: u64,
    pub mft_record_size: usize,
    pub volume_serial: u64,
}

impl NtfsBootSector {
    pub fn parse(boot: &[u8]) -> Result<Self> {
        if boot.len() < 512 {
            return Err(RecoveryError::InvalidStructure(
                "Boot sector kurang dari 512 byte".into(),
            ));
        }

        if &boot[3..11] != b"NTFS    " {
            return Err(RecoveryError::UnsupportedFileSystem {
                details: "OEM ID bukan NTFS".into(),
            });
        }

        let bytes_per_sector = u16::from_le_bytes([boot[0x0B], boot[0x0C]]) as u32;
        if !(512..=4096).contains(&bytes_per_sector) || !bytes_per_sector.is_power_of_two() {
            return Err(RecoveryError::InvalidStructure(format!(
                "bytes_per_sector NTFS tidak valid: {bytes_per_sector}"
            )));
        }

        let raw_spc = boot[0x0D];
        let sectors_per_cluster = if raw_spc == 0 {
            return Err(RecoveryError::InvalidStructure(
                "sectors_per_cluster = 0".into(),
            ));
        } else if raw_spc <= 0x80 {
            raw_spc as u32
        } else {
            // NTFS spec: values 0x81..0xFF represent 2^(256 - val)
            let exp = 256u32 - raw_spc as u32;
            1u32.checked_shl(exp).ok_or_else(|| {
                RecoveryError::InvalidStructure(format!("sectors_per_cluster overflow: {raw_spc}"))
            })?
        };

        let cluster_size = (bytes_per_sector as u64) * (sectors_per_cluster as u64);
        if cluster_size == 0 || cluster_size > 2 * 1024 * 1024 {
            return Err(RecoveryError::InvalidStructure(format!(
                "cluster_size tidak wajar: {cluster_size}"
            )));
        }

        let total_sectors = u64::from_le_bytes(boot[0x28..0x30].try_into().unwrap());
        let total_clusters = total_sectors / (sectors_per_cluster as u64);

        let mft_lcn = u64::from_le_bytes(boot[0x30..0x38].try_into().unwrap());
        let mft_mirr_lcn = u64::from_le_bytes(boot[0x38..0x40].try_into().unwrap());

        let raw_mft_rec = boot[0x40] as i8;
        let mft_record_size = if raw_mft_rec > 0 {
            (raw_mft_rec as usize) * (cluster_size as usize)
        } else if raw_mft_rec < 0 {
            let exp = (-raw_mft_rec) as u32;
            if exp > 16 {
                return Err(RecoveryError::InvalidStructure(format!(
                    "Ukuran MFT record tidak valid: 2^{exp}"
                )));
            }
            1usize << exp
        } else {
            return Err(RecoveryError::InvalidStructure(
                "clusters_per_mft_record = 0".into(),
            ));
        };

        if mft_record_size < 512 || mft_record_size > 65536 {
            return Err(RecoveryError::InvalidStructure(format!(
                "Ukuran MFT record tidak wajar: {mft_record_size}"
            )));
        }

        let volume_serial = u64::from_le_bytes(boot[0x48..0x50].try_into().unwrap());

        Ok(Self {
            bytes_per_sector,
            sectors_per_cluster,
            cluster_size,
            total_sectors,
            total_clusters,
            mft_lcn,
            mft_mirr_lcn,
            mft_record_size,
            volume_serial,
        })
    }

    pub fn mft_byte_offset(&self) -> u64 {
        self.mft_lcn.saturating_mul(self.cluster_size)
    }
}
