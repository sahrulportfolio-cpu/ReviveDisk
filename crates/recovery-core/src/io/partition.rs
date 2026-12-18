use std::collections::HashSet;
use std::time::Instant;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::Result;
use crate::fs::exfat::ExFatBootSector;
use crate::fs::fat32::Fat32BootSector;
use crate::fs::ntfs::bpb::NtfsBootSector;
use crate::io::RawReader;
use crate::types::ScanProgress;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedPartition {
    pub offset_bytes: u64,
    pub length_bytes: u64,
    pub fs_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LostPartition {
    pub offset_bytes: u64,
    pub length_bytes: u64,
    pub fs_type: String,
    pub via_backup_boot: bool,
    pub is_listed_in_table: bool,
    pub mft_verified: bool,
}

/// Inspects offset 0 of a raw disk or disk image:
/// 1. If offset 0 is already a volume boot sector (NTFS / FAT32 / exFAT), returns offset 0.
/// 2. If offset 0 is a GPT protective MBR + GPT header at LBA 1, enumerates GPT partitions.
/// 3. If offset 0 is a classic MBR partition table, enumerates MBR partitions.
pub fn detect_partitions(reader: &dyn RawReader) -> Result<Vec<DetectedPartition>> {
    let total_size = reader.size();
    let sector_size = reader.sector_size().max(512) as u64;
    let mut sector0 = vec![0u8; sector_size.max(512) as usize];
    let n = reader.read_at(0, &mut sector0)?;
    if n < 512 {
        return Ok(vec![]);
    }

    // Direct volume check (e.g. `\\.\D:` or raw partition image: NTFS, FAT32, exFAT, ext4, HFS+, APFS, ReFS, BitLocker)
    if let Some(fs) = sniff_partition_fs(reader, 0) {
        return Ok(vec![DetectedPartition {
            offset_bytes: 0,
            length_bytes: total_size,
            fs_hint: fs,
        }]);
    }

    let mut found = Vec::new();

    // Check MBR signature 0x55AA at 510..512
    if sector0[510] == 0x55 && sector0[511] == 0xAA {
        let mut is_gpt = false;
        for i in 0..4 {
            let entry = &sector0[446 + i * 16..446 + (i + 1) * 16];
            let part_type = entry[4];
            if part_type == 0xEE {
                is_gpt = true;
                break;
            }
            if part_type == 0x00 {
                continue;
            }
            let start_lba = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as u64;
            let num_sectors =
                u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as u64;
            if start_lba == 0 || num_sectors == 0 {
                continue;
            }
            let offset_bytes = start_lba * 512;
            let length_bytes = num_sectors * 512;
            if offset_bytes + 512 <= total_size {
                let fs_hint = sniff_partition_fs(reader, offset_bytes)
                    .unwrap_or_else(|| format!("MBR(0x{part_type:02X})"));
                found.push(DetectedPartition {
                    offset_bytes,
                    length_bytes,
                    fs_hint,
                });
            }
        }

        if is_gpt {
            found.extend(parse_gpt_partitions(reader, total_size, 512)?);
            if found.is_empty() && sector_size == 4096 {
                found.extend(parse_gpt_partitions(reader, total_size, 4096)?);
            }
        }
    }

    Ok(found)
}

fn parse_gpt_partitions(
    reader: &dyn RawReader,
    total_size: u64,
    lba_size: u64,
) -> Result<Vec<DetectedPartition>> {
    let mut hdr = vec![0u8; lba_size as usize];
    if reader.read_at(lba_size, &mut hdr)? < 92 {
        return Ok(vec![]);
    }
    if &hdr[0..8] != b"EFI PART" {
        return Ok(vec![]);
    }

    let entries_lba = u64::from_le_bytes(hdr[72..80].try_into().unwrap());
    let num_entries = u32::from_le_bytes(hdr[80..84].try_into().unwrap()).min(256) as usize;
    let entry_size = u32::from_le_bytes(hdr[84..88].try_into().unwrap()) as usize;
    if entry_size < 128 || entry_size > 1024 {
        return Ok(vec![]);
    }

    let table_len = num_entries * entry_size;
    let table_offset = entries_lba.saturating_mul(lba_size);
    if table_offset >= total_size {
        return Ok(vec![]);
    }

    let mut table = vec![0u8; table_len];
    let read_n = reader.read_at(table_offset, &mut table)?;
    let mut result = Vec::new();

    for i in 0..num_entries {
        let base = i * entry_size;
        if base + 56 > read_n {
            break;
        }
        let type_guid = &table[base..base + 16];
        if type_guid.iter().all(|&b| b == 0) {
            continue;
        }
        let first_lba = u64::from_le_bytes(table[base + 32..base + 40].try_into().unwrap());
        let last_lba = u64::from_le_bytes(table[base + 40..base + 48].try_into().unwrap());
        if first_lba == 0 || last_lba < first_lba {
            continue;
        }
        let offset_bytes = first_lba.saturating_mul(lba_size);
        let length_bytes = (last_lba - first_lba + 1).saturating_mul(lba_size);
        if offset_bytes + 512 <= total_size {
            if let Some(fs) = sniff_partition_fs(reader, offset_bytes) {
                result.push(DetectedPartition {
                    offset_bytes,
                    length_bytes,
                    fs_hint: fs,
                });
            }
        }
    }

    Ok(result)
}

pub fn sniff_boot_sector_fs(boot: &[u8]) -> Option<String> {
    if boot.len() < 512 {
        return None;
    }
    if &boot[3..11] == b"-FVE-FS-" {
        return Some("BitLocker".to_string());
    }
    if &boot[3..11] == b"NTFS    " {
        return Some("NTFS".to_string());
    }
    if &boot[3..11] == b"EXFAT   " {
        return Some("exFAT".to_string());
    }
    if &boot[3..11] == b"ReFS\0\0\0\0" || &boot[3..7] == b"ReFS" {
        return Some("ReFS".to_string());
    }
    // APFS container superblock (`NXSB` at offset 32 with sane block size 4096..65536)
    if &boot[32..36] == b"NXSB" {
        let block_size = u32::from_le_bytes([boot[36], boot[37], boot[38], boot[39]]);
        if block_size.is_power_of_two() && (4096..=65536).contains(&block_size) {
            return Some("APFS".to_string());
        }
    }
    if boot[510] == 0x55 && boot[511] == 0xAA {
        if &boot[82..90] == b"FAT32   " {
            return Some("FAT32".to_string());
        }
        if &boot[54..62] == b"FAT16   " || &boot[54..62] == b"FAT12   " {
            return Some("FAT".to_string());
        }
    }
    None
}

/// Sniffs filesystem at a partition start offset by reading up to 2048 bytes,
/// detecting sector-0 boot sectors (NTFS, FAT32, exFAT, ReFS, APFS, BitLocker)
/// AND offset-1024 superblocks (ext4/ext3/ext2, HFS+).
pub fn sniff_partition_fs(reader: &dyn RawReader, offset: u64) -> Option<String> {
    let mut head = [0u8; 2048];
    let n = reader.read_at(offset, &mut head).unwrap_or(0);
    if n < 512 {
        return None;
    }
    if let Some(fs) = sniff_boot_sector_fs(&head[..512]) {
        return Some(fs);
    }
    if n >= 1536 {
        let sb = &head[1024..];
        // ext2/ext3/ext4 superblock: magic 0xEF53 at offset 0x38 within superblock
        if sb.len() >= 128 && u16::from_le_bytes([sb[0x38], sb[0x39]]) == 0xEF53 {
            let log_bsize = u32::from_le_bytes([sb[0x18], sb[0x19], sb[0x1A], sb[0x1B]]);
            let inodes_count = u32::from_le_bytes([sb[0x00], sb[0x01], sb[0x02], sb[0x03]]);
            if log_bsize <= 6 && inodes_count > 0 {
                return Some("ext4".to_string());
            }
        }
        // HFS+ / HFSX Volume Header at offset 1024: signature "H+" (0x482B) or "HX" (0x4858)
        if sb.len() >= 512 && (&sb[0..2] == b"H+" || &sb[0..2] == b"HX") {
            let version = u16::from_be_bytes([sb[2], sb[3]]);
            let block_size = u32::from_be_bytes([sb[40], sb[41], sb[42], sb[43]]);
            if matches!(version, 4 | 5) && block_size.is_power_of_two() && (512..=1_048_576).contains(&block_size) {
                return Some("HFS+".to_string());
            }
        }
    }
    None
}

/// Scans an entire disk or image (multithreaded with `rayon`) to locate deleted or lost
/// NTFS, FAT32, and exFAT partitions via primary boot sectors AND backup boot sectors
/// (NTFS end-of-volume backup boot sector & FAT32 sector +6 backup boot sector).
pub fn search_lost_partitions<F>(
    reader: &dyn RawReader,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<Vec<LostPartition>>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let total_size = reader.size();
    let active_parts = detect_partitions(reader).unwrap_or_default();
    let active_offsets: HashSet<u64> = active_parts.iter().map(|p| p.offset_bytes).collect();

    const CHUNK_SIZE: usize = 16 * 1024 * 1024;
    let mut chunk = vec![0u8; CHUNK_SIZE];
    let mut results: Vec<LostPartition> = Vec::new();
    let mut seen_starts: HashSet<(u64, String)> = HashSet::new();

    let mut pos = 0u64;
    let total_sectors = total_size / 512;

    while pos < total_size {
        control.check()?;
        let to_read = (total_size - pos).min(CHUNK_SIZE as u64) as usize;
        let read_n = reader.read_at(pos, &mut chunk[..to_read])?;
        if read_n < 512 {
            break;
        }

        let sector_count = read_n / 512;
        let candidates: Vec<usize> = (0..sector_count)
            .into_par_iter()
            .filter_map(|s| {
                let off = s * 512;
                let sec = &chunk[off..off + 512];
                let is_boot = sniff_boot_sector_fs(sec).is_some();
                let is_ext_sb = u16::from_le_bytes([sec[0x38], sec[0x39]]) == 0xEF53
                    && u32::from_le_bytes([sec[0x18], sec[0x19], sec[0x1A], sec[0x1B]]) <= 6
                    && u32::from_le_bytes([sec[0x00], sec[0x01], sec[0x02], sec[0x03]]) > 0;
                let is_hfs = (&sec[0..2] == b"H+" || &sec[0..2] == b"HX")
                    && matches!(u16::from_be_bytes([sec[2], sec[3]]), 4 | 5);
                if is_boot || is_ext_sb || is_hfs {
                    Some(off)
                } else {
                    None
                }
            })
            .collect();

        for local in candidates {
            control.check()?;
            let sec_offset = pos + local as u64;
            let sec = &chunk[local..local + 512];

            // 1. Check NTFS (primary OR end-of-partition backup boot sector)
            if let Ok(bpb) = NtfsBootSector::parse(sec) {
                let part_len = bpb
                    .total_sectors
                    .saturating_mul(bpb.bytes_per_sector as u64);
                if part_len >= 64 * 1024 {
                    let mut mft_sig = [0u8; 4];
                    // First test as primary boot sector at `sec_offset`
                    let primary_mft_off = sec_offset.saturating_add(bpb.mft_byte_offset());
                    let primary_ok = primary_mft_off + 4 <= total_size
                        && reader.read_at(primary_mft_off, &mut mft_sig).unwrap_or(0) == 4
                        && &mft_sig == b"FILE";

                    if primary_ok {
                        if seen_starts.insert((sec_offset, "NTFS".to_string())) {
                            results.push(LostPartition {
                                offset_bytes: sec_offset,
                                length_bytes: part_len.min(total_size - sec_offset),
                                fs_type: "NTFS".to_string(),
                                via_backup_boot: false,
                                is_listed_in_table: active_offsets.contains(&sec_offset),
                                mft_verified: true,
                            });
                        }
                    } else {
                        // NTFS Backup Boot Sector sits either at `part_start + total_sectors * bps`
                        // (Windows Format where BPB total_sectors = N - 1) OR at
                        // `part_start + (total_sectors - 1) * bps` (mkfs.ntfs / some imagers where total_sectors = N).
                        let bps = bpb.bytes_per_sector as u64;
                        let candidates_start = [
                            sec_offset.checked_sub(part_len),
                            sec_offset.checked_sub(part_len.saturating_sub(bps)),
                        ];
                        for cand_start in candidates_start.into_iter().flatten() {
                            let backup_mft_off = cand_start.saturating_add(bpb.mft_byte_offset());
                            let backup_ok = backup_mft_off + 4 <= total_size
                                && reader.read_at(backup_mft_off, &mut mft_sig).unwrap_or(0) == 4
                                && &mft_sig == b"FILE";
                            if backup_ok && seen_starts.insert((cand_start, "NTFS".to_string())) {
                                results.push(LostPartition {
                                    offset_bytes: cand_start,
                                    length_bytes: part_len.min(total_size - cand_start),
                                    fs_type: "NTFS".to_string(),
                                    via_backup_boot: true,
                                    is_listed_in_table: active_offsets.contains(&cand_start),
                                    mft_verified: true,
                                });
                                break;
                            }
                        }
                    }
                }
                continue;
            }

            // 2. Check exFAT (primary OR backup boot sector at +12 sectors)
            if let Ok(bpb) = ExFatBootSector::parse(sec) {
                let part_len = (bpb.cluster_heap_offset)
                    .saturating_add((bpb.cluster_count as u64).saturating_mul(bpb.cluster_size));
                if part_len >= 64 * 1024 && seen_starts.insert((sec_offset, "exFAT".to_string())) {
                    results.push(LostPartition {
                        offset_bytes: sec_offset,
                        length_bytes: part_len.min(total_size - sec_offset),
                        fs_type: "exFAT".to_string(),
                        via_backup_boot: false,
                        is_listed_in_table: active_offsets.contains(&sec_offset),
                        mft_verified: true,
                    });
                }
                continue;
            }

            // 3. Check FAT32 (primary OR sector +6 backup boot sector)
            if let Ok(bpb) = Fat32BootSector::parse(sec) {
                let part_len = bpb.total_sectors.saturating_mul(bpb.bytes_per_sector);
                if part_len >= 64 * 1024 {
                    let fat_off = sec_offset.saturating_add(bpb.fat_start_offset);
                    let mut fat_sig = [0u8; 4];
                    let primary_ok = fat_off + 4 <= total_size
                        && reader.read_at(fat_off, &mut fat_sig).unwrap_or(0) == 4
                        && (fat_sig[0] == 0xF8 || fat_sig[0] == 0xF0)
                        && fat_sig[1] == 0xFF
                        && fat_sig[2] == 0xFF;

                    if primary_ok {
                        if seen_starts.insert((sec_offset, "FAT32".to_string())) {
                            results.push(LostPartition {
                                offset_bytes: sec_offset,
                                length_bytes: part_len.min(total_size - sec_offset),
                                fs_type: "FAT32".to_string(),
                                via_backup_boot: false,
                                is_listed_in_table: active_offsets.contains(&sec_offset),
                                mft_verified: true,
                            });
                        }
                    } else if let Some(cand_start) =
                        sec_offset.checked_sub(6 * bpb.bytes_per_sector)
                    {
                        let bk_fat_off = cand_start.saturating_add(bpb.fat_start_offset);
                        let bk_ok = bk_fat_off + 4 <= total_size
                            && reader.read_at(bk_fat_off, &mut fat_sig).unwrap_or(0) == 4
                            && (fat_sig[0] == 0xF8 || fat_sig[0] == 0xF0)
                            && fat_sig[1] == 0xFF
                            && fat_sig[2] == 0xFF;
                        if bk_ok && seen_starts.insert((cand_start, "FAT32".to_string())) {
                            results.push(LostPartition {
                                offset_bytes: cand_start,
                                length_bytes: part_len.min(total_size - cand_start),
                                fs_type: "FAT32".to_string(),
                                via_backup_boot: true,
                                is_listed_in_table: active_offsets.contains(&cand_start),
                                mft_verified: true,
                            });
                        }
                    }
                }
                continue;
            }

            // 4. Check ext2/ext3/ext4 superblock (lives 1024 bytes after partition start)
            if u16::from_le_bytes([sec[0x38], sec[0x39]]) == 0xEF53 {
                let inodes = u32::from_le_bytes([sec[0x00], sec[0x01], sec[0x02], sec[0x03]]);
                let blocks_lo = u32::from_le_bytes([sec[0x04], sec[0x05], sec[0x06], sec[0x07]]) as u64;
                let log_bsize = u32::from_le_bytes([sec[0x18], sec[0x19], sec[0x1A], sec[0x1B]]);
                let bpg = u32::from_le_bytes([sec[0x20], sec[0x21], sec[0x22], sec[0x23]]);
                let ipg = u32::from_le_bytes([sec[0x28], sec[0x29], sec[0x2A], sec[0x2B]]);
                if inodes > 0 && blocks_lo >= 16 && log_bsize <= 6 && bpg > 0 && ipg > 0 {
                    if let Some(part_start) = sec_offset.checked_sub(1024) {
                        let block_size = 1024u64 << log_bsize;
                        let part_len = blocks_lo.saturating_mul(block_size);
                        if part_len >= 64 * 1024
                            && seen_starts.insert((part_start, "ext4".to_string()))
                        {
                            results.push(LostPartition {
                                offset_bytes: part_start,
                                length_bytes: part_len.min(total_size - part_start),
                                fs_type: "ext4".to_string(),
                                via_backup_boot: false,
                                is_listed_in_table: active_offsets.contains(&part_start),
                                mft_verified: true,
                            });
                        }
                    }
                }
                continue;
            }

            // 5. Check HFS+ / HFSX Volume Header (lives 1024 bytes after partition start)
            if (&sec[0..2] == b"H+" || &sec[0..2] == b"HX")
                && matches!(u16::from_be_bytes([sec[2], sec[3]]), 4 | 5)
            {
                let block_size = u32::from_be_bytes([sec[40], sec[41], sec[42], sec[43]]) as u64;
                let total_blocks = u32::from_be_bytes([sec[44], sec[45], sec[46], sec[47]]) as u64;
                if block_size.is_power_of_two()
                    && (512..=1_048_576).contains(&block_size)
                    && total_blocks >= 16
                {
                    if let Some(part_start) = sec_offset.checked_sub(1024) {
                        let part_len = block_size.saturating_mul(total_blocks);
                        if part_len >= 64 * 1024
                            && seen_starts.insert((part_start, "HFS+".to_string()))
                        {
                            results.push(LostPartition {
                                offset_bytes: part_start,
                                length_bytes: part_len.min(total_size - part_start),
                                fs_type: "HFS+".to_string(),
                                via_backup_boot: false,
                                is_listed_in_table: active_offsets.contains(&part_start),
                                mft_verified: true,
                            });
                        }
                    }
                }
                continue;
            }

            // 6. Check APFS container superblock (`NXSB` at offset 32)
            if &sec[32..36] == b"NXSB" {
                let block_size = u32::from_le_bytes([sec[36], sec[37], sec[38], sec[39]]) as u64;
                let block_count = u64::from_le_bytes(sec[40..48].try_into().unwrap());
                if block_size.is_power_of_two()
                    && (4096..=65536).contains(&block_size)
                    && block_count >= 16
                {
                    let part_len = block_size.saturating_mul(block_count);
                    if seen_starts.insert((sec_offset, "APFS".to_string())) {
                        results.push(LostPartition {
                            offset_bytes: sec_offset,
                            length_bytes: part_len.min(total_size - sec_offset),
                            fs_type: "APFS".to_string(),
                            via_backup_boot: false,
                            is_listed_in_table: active_offsets.contains(&sec_offset),
                            mft_verified: true,
                        });
                    }
                }
                continue;
            }

            // 7. Check ReFS Volume Boot Record (`ReFS`)
            if &sec[3..7] == b"ReFS" {
                let bps = u32::from_le_bytes([sec[32], sec[33], sec[34], sec[35]]) as u64;
                let total_sec = u64::from_le_bytes(sec[24..32].try_into().unwrap());
                if matches!(bps, 512 | 4096) && total_sec >= 128 {
                    let part_len = total_sec.saturating_mul(bps);
                    if seen_starts.insert((sec_offset, "ReFS".to_string())) {
                        results.push(LostPartition {
                            offset_bytes: sec_offset,
                            length_bytes: part_len.min(total_size - sec_offset),
                            fs_type: "ReFS".to_string(),
                            via_backup_boot: false,
                            is_listed_in_table: active_offsets.contains(&sec_offset),
                            mft_verified: true,
                        });
                    }
                }
                continue;
            }

            // 8. Check BitLocker encrypted volume (`-FVE-FS-`)
            if &sec[3..11] == b"-FVE-FS-" && seen_starts.insert((sec_offset, "BitLocker".to_string())) {
                results.push(LostPartition {
                    offset_bytes: sec_offset,
                    length_bytes: total_size.saturating_sub(sec_offset),
                    fs_type: "BitLocker".to_string(),
                    via_backup_boot: false,
                    is_listed_in_table: active_offsets.contains(&sec_offset),
                    mft_verified: true,
                });
            }
        }

        pos = pos.saturating_add(read_n as u64);
        let pct = if total_size > 0 {
            ((pos as f64 / total_size as f64) * 100.0).min(99.5) as f32
        } else {
            100.0
        };
        on_progress(ScanProgress {
            phase: format!(
                "Mencari partisi hilang ({:.1} MB / {:.1} MB)...",
                pos as f64 / (1024.0 * 1024.0),
                total_size as f64 / (1024.0 * 1024.0)
            ),
            scanned_records: pos / 512,
            total_records: total_sectors,
            found_deleted: results.len() as u64,
            found_active: 0,
            percent: pct,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        });
    }

    on_progress(ScanProgress {
        phase: "Pencarian partisi selesai".into(),
        scanned_records: total_sectors,
        total_records: total_sectors,
        found_deleted: results.len() as u64,
        found_active: 0,
        percent: 100.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    results.sort_by_key(|p| p.offset_bytes);
    Ok(results)
}
