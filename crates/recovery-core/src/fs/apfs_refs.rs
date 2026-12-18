use serde::{Deserialize, Serialize};

use crate::error::{RecoveryError, Result};
use crate::io::RawReader;

/// Metadata extracted from an Apple File System (APFS) `NXSB` container superblock.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsContainerInfo {
    pub block_size: u32,
    pub block_count: u64,
    pub total_bytes: u64,
    pub is_encrypted_hint: bool,
    pub label: String,
}

/// Metadata extracted from a Microsoft Resilient File System (ReFS) Volume Boot Record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefsVolumeInfo {
    pub bytes_per_sector: u32,
    pub sectors_per_cluster: u32,
    pub cluster_size: u64,
    pub total_sectors: u64,
    pub major_version: u8,
    pub minor_version: u8,
    pub superblock_verified: bool,
}

/// Parses an APFS `NXSB` container superblock starting at offset 0 of a partition slice.
pub fn inspect_apfs(reader: &dyn RawReader) -> Result<ApfsContainerInfo> {
    let mut blk = [0u8; 4096];
    let n = reader.read_at(0, &mut blk)?;
    if n < 256 || &blk[32..36] != b"NXSB" {
        return Err(RecoveryError::InvalidStructure(
            "Superblock kontainer APFS (NXSB) tidak ditemukan".into(),
        ));
    }

    let block_size = u32::from_le_bytes(blk[36..40].try_into().unwrap());
    let block_count = u64::from_le_bytes(blk[40..48].try_into().unwrap());
    if !block_size.is_power_of_two() || !(4096..=65536).contains(&block_size) {
        return Err(RecoveryError::InvalidStructure(
            "Ukuran blok kontainer APFS tidak valid".into(),
        ));
    }

    // Check `nx_flags` (offset 48) or `nx_keylocker` (offset 1312) for FileVault encryption indicator
    let keylocker_blocks = if n >= 1328 {
        u64::from_le_bytes(blk[1320..1328].try_into().unwrap())
    } else {
        0
    };
    let is_encrypted_hint = keylocker_blocks > 0;

    Ok(ApfsContainerInfo {
        block_size,
        block_count,
        total_bytes: (block_size as u64).saturating_mul(block_count),
        is_encrypted_hint,
        label: if is_encrypted_hint {
            "APFS (FileVault Terdeteksi)".into()
        } else {
            "APFS Container".into()
        },
    })
}

/// Parses a Windows ReFS Volume Boot Record (`ReFS`) and checks the ReFS Superblock (`SUPB`).
pub fn inspect_refs(reader: &dyn RawReader) -> Result<RefsVolumeInfo> {
    let mut vbr = [0u8; 512];
    let n = reader.read_at(0, &mut vbr)?;
    if n < 64 || &vbr[3..7] != b"ReFS" {
        return Err(RecoveryError::InvalidStructure(
            "Volume Boot Record ReFS tidak ditemukan".into(),
        ));
    }

    let total_sectors = u64::from_le_bytes(vbr[24..32].try_into().unwrap());
    let bytes_per_sector = u32::from_le_bytes(vbr[32..36].try_into().unwrap());
    let sectors_per_cluster = u32::from_le_bytes(vbr[36..40].try_into().unwrap());
    let major_version = vbr[40];
    let minor_version = vbr[41];

    if !matches!(bytes_per_sector, 512 | 4096) || sectors_per_cluster == 0 {
        return Err(RecoveryError::InvalidStructure(
            "Geometri sektor/cluster ReFS tidak valid".into(),
        ));
    }

    let cluster_size = (bytes_per_sector as u64).saturating_mul(sectors_per_cluster as u64);

    // Primary ReFS Superblock ("SUPB") lives at cluster 0x1E (30)
    let mut supb = [0u8; 16];
    let supb_off = 30u64.saturating_mul(cluster_size);
    let superblock_verified = supb_off + 4 <= reader.size()
        && reader.read_at(supb_off, &mut supb).unwrap_or(0) >= 4
        && &supb[0..4] == b"SUPB";

    Ok(RefsVolumeInfo {
        bytes_per_sector,
        sectors_per_cluster,
        cluster_size,
        total_sectors,
        major_version,
        minor_version,
        superblock_verified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemReader(Vec<u8>);
    impl RawReader for MemReader {
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
            let off = offset as usize;
            if off >= self.0.len() {
                return Ok(0);
            }
            let n = (self.0.len() - off).min(buf.len());
            buf[..n].copy_from_slice(&self.0[off..off + n]);
            Ok(n)
        }
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn sector_size(&self) -> u32 {
            512
        }
    }

    #[test]
    fn inspects_apfs_and_refs_headers_accurately() {
        // APFS container
        let mut apfs = vec![0u8; 64 * 1024];
        apfs[32..36].copy_from_slice(b"NXSB");
        apfs[36..40].copy_from_slice(&4096u32.to_le_bytes());
        apfs[40..48].copy_from_slice(&16u64.to_le_bytes());
        let info = inspect_apfs(&MemReader(apfs)).expect("APFS inspect failed");
        assert_eq!(info.block_size, 4096);
        assert_eq!(info.block_count, 16);
        assert!(!info.is_encrypted_hint);

        // ReFS v3.7 volume with SUPB at cluster 30 (4096B clusters)
        let mut refs = vec![0u8; 40 * 4096];
        refs[3..7].copy_from_slice(b"ReFS");
        refs[24..32].copy_from_slice(&320u64.to_le_bytes());
        refs[32..36].copy_from_slice(&512u32.to_le_bytes());
        refs[36..40].copy_from_slice(&8u32.to_le_bytes());
        refs[40] = 3;
        refs[41] = 7;
        refs[30 * 4096..30 * 4096 + 4].copy_from_slice(b"SUPB");
        let rinfo = inspect_refs(&MemReader(refs)).expect("ReFS inspect failed");
        assert_eq!(rinfo.major_version, 3);
        assert_eq!(rinfo.minor_version, 7);
        assert!(rinfo.superblock_verified);
    }
}
