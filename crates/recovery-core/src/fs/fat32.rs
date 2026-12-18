use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{
    FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fat32BootSector {
    pub bytes_per_sector: u64,
    pub sectors_per_cluster: u64,
    pub cluster_size: u64,
    pub reserved_sectors: u64,
    pub num_fats: u64,
    pub fat_size_sectors: u64,
    pub total_sectors: u64,
    pub root_cluster: u32,
    pub fat_start_offset: u64,
    pub data_start_offset: u64,
    pub total_clusters: u32,
}

impl Fat32BootSector {
    pub fn parse(boot: &[u8]) -> Result<Self> {
        if boot.len() < 512 || boot[510] != 0x55 || boot[511] != 0xAA {
            return Err(RecoveryError::InvalidStructure(
                "Boot sector FAT32 tidak valid".into(),
            ));
        }

        let bytes_per_sector = u16::from_le_bytes([boot[0x0B], boot[0x0C]]) as u64;
        let sectors_per_cluster = boot[0x0D] as u64;
        let reserved_sectors = u16::from_le_bytes([boot[0x0E], boot[0x0F]]) as u64;
        let num_fats = boot[0x10] as u64;
        let root_entry_count = u16::from_le_bytes([boot[0x11], boot[0x12]]);
        let fat_size_16 = u16::from_le_bytes([boot[0x16], boot[0x17]]);
        let total_sectors_32 = u32::from_le_bytes(boot[0x20..0x24].try_into().unwrap()) as u64;
        let fat_size_32 = u32::from_le_bytes(boot[0x24..0x28].try_into().unwrap()) as u64;
        let root_cluster = u32::from_le_bytes(boot[0x2C..0x30].try_into().unwrap());

        if !(512..=4096).contains(&bytes_per_sector)
            || !bytes_per_sector.is_power_of_two()
            || sectors_per_cluster == 0
            || !sectors_per_cluster.is_power_of_two()
            || root_entry_count != 0
            || fat_size_16 != 0
            || fat_size_32 == 0
            || root_cluster < 2
        {
            return Err(RecoveryError::UnsupportedFileSystem {
                details: "Struktur BPB bukan FAT32 valid".into(),
            });
        }

        let cluster_size = bytes_per_sector * sectors_per_cluster;
        let fat_start_offset = reserved_sectors * bytes_per_sector;
        let data_start_sectors = reserved_sectors + num_fats * fat_size_32;
        let data_start_offset = data_start_sectors * bytes_per_sector;
        let data_sectors = total_sectors_32.saturating_sub(data_start_sectors);
        let total_clusters = (data_sectors / sectors_per_cluster) as u32;

        Ok(Self {
            bytes_per_sector,
            sectors_per_cluster,
            cluster_size,
            reserved_sectors,
            num_fats,
            fat_size_sectors: fat_size_32,
            total_sectors: total_sectors_32,
            root_cluster,
            fat_start_offset,
            data_start_offset,
            total_clusters,
        })
    }

    pub fn cluster_offset(&self, cluster: u32) -> Option<u64> {
        if cluster < 2 {
            return None;
        }
        Some(
            self.data_start_offset
                .saturating_add((cluster as u64 - 2).saturating_mul(self.cluster_size)),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fat32InternalEntry {
    pub public: RecoveredEntry,
    pub first_cluster: u32,
    pub clusters: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
pub struct Fat32ScanSession {
    pub boot: Fat32BootSector,
    pub entries: Vec<Fat32InternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub deleted_count: usize,
    pub active_count: usize,
    pub elapsed_ms: u64,
}

impl Fat32ScanSession {
    pub fn read_entry_at(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        file_offset: u64,
        buf: &mut [u8],
    ) -> Result<usize> {
        let idx = *self
            .entries_by_id
            .get(&entry_id)
            .ok_or(RecoveryError::EntryNotFound(entry_id))?;
        let entry = &self.entries[idx];
        let total_size = entry.public.size;
        if file_offset >= total_size || buf.is_empty() {
            return Ok(0);
        }
        let avail = (total_size - file_offset).min(buf.len() as u64) as usize;
        let out = &mut buf[..avail];
        let csize = self.boot.cluster_size;
        let mut out_pos = 0usize;
        let mut cur_off = file_offset;

        while out_pos < avail {
            let c_idx = (cur_off / csize) as usize;
            let in_c = cur_off % csize;
            let step = ((csize - in_c) as usize).min(avail - out_pos);
            if let Some(&cluster) = entry.clusters.get(c_idx) {
                if let Some(disk_off) = self.boot.cluster_offset(cluster) {
                    let n = reader.read_at(disk_off + in_c, &mut out[out_pos..out_pos + step])?;
                    if n < step {
                        out[out_pos + n..out_pos + step].fill(0);
                    }
                } else {
                    out[out_pos..out_pos + step].fill(0);
                }
            } else {
                out[out_pos..out_pos + step].fill(0);
            }
            out_pos += step;
            cur_off += step as u64;
        }
        Ok(avail)
    }

    pub fn covered_start_offsets(&self) -> Vec<u64> {
        let mut offsets: Vec<u64> = self
            .entries
            .iter()
            .filter_map(|e| self.boot.cluster_offset(e.first_cluster))
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }

    pub fn read_entry_prefix(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, u64)> {
        let idx = *self
            .entries_by_id
            .get(&entry_id)
            .ok_or(RecoveryError::EntryNotFound(entry_id))?;
        let entry = &self.entries[idx];
        let total_size = entry.public.size;
        let want = (total_size as usize).min(max_bytes);
        if want == 0 {
            return Ok((Vec::new(), total_size));
        }

        let mut out = Vec::with_capacity(want);
        let csize = self.boot.cluster_size as usize;
        let mut cbuf = vec![0u8; csize];

        for &cluster in &entry.clusters {
            if out.len() >= want {
                break;
            }
            let Some(off) = self.boot.cluster_offset(cluster) else {
                break;
            };
            let need = (want - out.len()).min(csize);
            let n = reader.read_at(off, &mut cbuf[..need])?;
            out.extend_from_slice(&cbuf[..n]);
            if n < need {
                out.resize(out.len() + (need - n), 0);
            }
        }

        out.resize(want, 0);
        Ok((out, total_size))
    }

    pub fn stream_entry_to_writer<W: Write>(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        writer: &mut W,
    ) -> Result<u64> {
        let idx = *self
            .entries_by_id
            .get(&entry_id)
            .ok_or(RecoveryError::EntryNotFound(entry_id))?;
        let entry = &self.entries[idx];
        let mut remaining = entry.public.size;
        let mut written = 0u64;
        let csize = self.boot.cluster_size as usize;
        let mut cbuf = vec![0u8; csize];

        for &cluster in &entry.clusters {
            if remaining == 0 {
                break;
            }
            let Some(off) = self.boot.cluster_offset(cluster) else {
                break;
            };
            let step = (remaining as usize).min(csize);
            let n = reader.read_at(off, &mut cbuf[..step])?;
            if n < step {
                cbuf[n..step].fill(0);
            }
            writer.write_all(&cbuf[..step])?;
            written += step as u64;
            remaining -= step as u64;
        }

        if remaining > 0 {
            let zeros = vec![0u8; 65536];
            while remaining > 0 {
                let step = (remaining as usize).min(zeros.len());
                writer.write_all(&zeros[..step])?;
                written += step as u64;
                remaining -= step as u64;
            }
        }

        Ok(written)
    }
}

struct FatTable {
    entries: Vec<u32>,
}

impl FatTable {
    fn load(reader: &dyn RawReader, boot: &Fat32BootSector) -> Result<Self> {
        // Cap in-memory FAT load at 64 MiB (16M clusters -> covers up to 512 GB FAT32 volumes)
        let fat_bytes = (boot.fat_size_sectors * boot.bytes_per_sector).min(64 * 1024 * 1024) as usize;
        let mut raw = vec![0u8; fat_bytes];
        let n = reader.read_at(boot.fat_start_offset, &mut raw)?;
        let count = n / 4;
        let mut entries = Vec::with_capacity(count);
        for chunk in raw[..count * 4].chunks_exact(4) {
            entries.push(u32::from_le_bytes(chunk.try_into().unwrap()) & 0x0FFF_FFFF);
        }
        Ok(Self { entries })
    }

    fn get(&self, cluster: u32) -> Option<u32> {
        self.entries.get(cluster as usize).copied()
    }

    fn follow_chain(&self, start: u32, max_clusters: usize) -> Vec<u32> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = start;
        while cur >= 2 && chain.len() < max_clusters && seen.insert(cur) {
            chain.push(cur);
            match self.get(cur) {
                Some(next) if (2..0x0FFF_FFF7).contains(&next) => cur = next,
                _ => break,
            }
        }
        chain
    }
}

/// Builds an `AllocatedClusterMap` from the FAT32 table so Deep Scan skips all live clusters.
pub fn load_fat32_allocation_map(
    reader: &dyn RawReader,
) -> Option<crate::carver::AllocatedClusterMap> {
    let mut boot_buf = [0u8; 512];
    if reader.read_at(0, &mut boot_buf).ok()? < 512 {
        return None;
    }
    let boot = Fat32BootSector::parse(&boot_buf).ok()?;
    let fat = FatTable::load(reader, &boot).ok()?;
    let total = boot.total_clusters as u64;
    let mut bits = vec![0u8; ((total + 7) / 8) as usize];
    for c_idx in 0..total {
        let cluster_num = (c_idx + 2) as u32;
        if fat.get(cluster_num).unwrap_or(0) != 0 {
            bits[(c_idx / 8) as usize] |= 1 << (c_idx % 8);
        }
    }
    Some(crate::carver::AllocatedClusterMap {
        cluster_size: boot.cluster_size,
        data_start_offset: boot.data_start_offset,
        total_clusters: total,
        bits,
    })
}

/// Scans a FAT32 volume for both active and deleted files (including LFN reconstruction
/// and contiguous deleted cluster recovery + allocation health check).
pub fn scan_fat32<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<Fat32ScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let mut boot_buf = [0u8; 512];
    reader.read_exact_at(0, &mut boot_buf)?;
    let boot = Fat32BootSector::parse(&boot_buf)?;

    on_progress(ScanProgress {
        phase: "Membaca tabel FAT32...".into(),
        scanned_records: 0,
        total_records: boot.total_clusters as u64,
        found_deleted: 0,
        found_active: 0,
        percent: 5.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    let fat = FatTable::load(reader.as_ref(), &boot)?;

    let mut entries: Vec<Fat32InternalEntry> = Vec::new();
    let mut entries_by_id: HashMap<u64, usize> = HashMap::new();
    let mut deleted_count = 0usize;
    let mut active_count = 0usize;

    // BFS over directories: (start_cluster, folder_path, is_deleted_dir)
    let mut dir_queue: Vec<(u32, String, bool)> = vec![(boot.root_cluster, String::new(), false)];
    let mut visited_dirs: HashSet<u32> = HashSet::new();
    let mut scanned_dirs = 0u64;

    while let Some((dir_cluster, dir_path, parent_deleted)) = dir_queue.pop() {
        control.check()?;
        if dir_cluster < 2 || !visited_dirs.insert(dir_cluster) {
            continue;
        }
        scanned_dirs += 1;

        let dir_clusters = if parent_deleted {
            // Deleted dir: inspect its starting cluster (and contiguous free clusters up to 4)
            let mut cs = vec![dir_cluster];
            for step in 1..4u32 {
                if fat.get(dir_cluster + step) == Some(0) {
                    cs.push(dir_cluster + step);
                } else {
                    break;
                }
            }
            cs
        } else {
            fat.follow_chain(dir_cluster, 4096)
        };

        let mut dir_bytes = Vec::with_capacity(dir_clusters.len() * boot.cluster_size as usize);
        let mut cbuf = vec![0u8; boot.cluster_size as usize];
        for c in dir_clusters {
            if let Some(off) = boot.cluster_offset(c) {
                let n = reader.read_at(off, &mut cbuf)?;
                dir_bytes.extend_from_slice(&cbuf[..n]);
            }
        }

        // Track pending LFN fragments (checksum, sequence_of_chunks)
        let mut lfn_parts: Vec<(u8, String)> = Vec::new();

        for raw in dir_bytes.chunks_exact(32) {
            let first = raw[0];
            if first == 0x00 {
                break; // end of directory
            }
            let attr = raw[11];

            // LFN entry
            if attr == 0x0F {
                let checksum = raw[13];
                let chunk = decode_lfn_entry(raw);
                lfn_parts.push((checksum, chunk));
                continue;
            }

            // Skip volume label entries
            if (attr & 0x08) != 0 {
                lfn_parts.clear();
                continue;
            }

            let is_deleted = first == 0xE5 || parent_deleted;
            let is_dir = (attr & 0x10) != 0;

            let sfn_checksum = short_name_checksum(&raw[0..11]);
            let name = if !lfn_parts.is_empty() {
                // For live files, LFN checksum matches the 8.3 short name checksum.
                // For deleted files (first byte overwritten with 0xE5), Windows destroyed byte 0
                // of the 8.3 name so its checksum changes — match contiguous LFN entries sharing
                // the same checksum as the immediately preceding LFN entry instead.
                let target_checksum = if first == 0xE5 {
                    lfn_parts.last().map(|(cs, _)| *cs)
                } else {
                    Some(sfn_checksum)
                };
                let combined: String = if let Some(expected_cs) = target_checksum {
                    lfn_parts
                        .iter()
                        .rev()
                        .take_while(|(cs, _)| *cs == expected_cs)
                        .map(|(_, s)| s.as_str())
                        .collect()
                } else {
                    String::new()
                };
                lfn_parts.clear();
                if combined.is_empty() {
                    decode_short_name(&raw[0..11], first == 0xE5)
                } else {
                    combined
                }
            } else {
                lfn_parts.clear();
                decode_short_name(&raw[0..11], first == 0xE5)
            };

            if name == "." || name == ".." || name.is_empty() {
                continue;
            }

            let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
            let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
            let first_cluster = (cluster_hi << 16) | cluster_lo;
            let file_size = u32::from_le_bytes(raw[28..32].try_into().unwrap()) as u64;

            let full_path = if dir_path.is_empty() {
                format!("\\{name}")
            } else {
                format!("{dir_path}\\{name}")
            };

            if is_dir {
                if first_cluster >= 2 {
                    dir_queue.push((first_cluster, full_path, is_deleted));
                }
                continue;
            }

            let needed_clusters = if file_size == 0 {
                0usize
            } else {
                ((file_size + boot.cluster_size - 1) / boot.cluster_size) as usize
            };

            let (clusters, chance, overwritten, total_c) = if needed_clusters == 0 || first_cluster < 2 {
                (Vec::new(), RecoveryChance::Unknown, 0, 0)
            } else if !is_deleted {
                let chain = fat.follow_chain(first_cluster, needed_clusters.max(1));
                let total = chain.len() as u64;
                (chain, RecoveryChance::High, 0, total)
            } else {
                // Deleted FAT32 file: FAT chain was zeroed, assume contiguous clusters from first_cluster
                let mut cs = Vec::with_capacity(needed_clusters.min(262_144));
                let mut alloc_count = 0u64;
                let max_check = needed_clusters.min(262_144);
                for i in 0..max_check {
                    let c = first_cluster.saturating_add(i as u32);
                    cs.push(c);
                    if let Some(val) = fat.get(c) {
                        if val != 0 {
                            alloc_count += 1;
                        }
                    }
                }
                let total = cs.len() as u64;
                let chance = if total == 0 {
                    RecoveryChance::Unknown
                } else if alloc_count == 0 {
                    RecoveryChance::High
                } else if alloc_count < total {
                    RecoveryChance::Medium
                } else {
                    RecoveryChance::Low
                };
                (cs, chance, alloc_count, total)
            };

            let modified_unix = decode_dos_datetime(
                u16::from_le_bytes([raw[24], raw[25]]),
                u16::from_le_bytes([raw[22], raw[23]]),
            );
            let created_unix = decode_dos_datetime(
                u16::from_le_bytes([raw[16], raw[17]]),
                u16::from_le_bytes([raw[14], raw[15]]),
            );

            let extension = name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .unwrap_or_default();
            let category = FileCategory::from_extension(&extension);

            if is_deleted {
                deleted_count += 1;
            } else {
                active_count += 1;
            }

            let id = (entries.len() as u64) + 1;
            let public = RecoveredEntry {
                id,
                mft_record: first_cluster as u64,
                name,
                full_path,
                extension,
                category,
                size: file_size,
                is_deleted,
                is_directory: false,
                is_resident: false,
                created_unix,
                modified_unix,
                recovery_chance: chance,
                overwritten_clusters: overwritten,
                total_clusters: total_c,
                source_method: "FAT32".to_string(),
                is_system_noise: false,
                relevance_score: 0,
                integrity: IntegrityStatus::Unchecked,
                integrity_note: None,
            };
            entries.push(Fat32InternalEntry {
                public,
                first_cluster,
                clusters,
            });
        }

        if scanned_dirs % 16 == 0 {
            on_progress(ScanProgress {
                phase: format!("Memindai direktori FAT32 ({scanned_dirs} folder)..."),
                scanned_records: scanned_dirs,
                total_records: scanned_dirs + dir_queue.len() as u64,
                found_deleted: deleted_count as u64,
                found_active: active_count as u64,
                percent: 50.0,
                elapsed_ms: start_time.elapsed().as_millis() as u64,
            });
        }
    }

    entries.sort_by(|a, b| {
        b.public
            .is_deleted
            .cmp(&a.public.is_deleted)
            .then_with(|| b.public.modified_unix.cmp(&a.public.modified_unix))
    });
    for (idx, item) in entries.iter().enumerate() {
        entries_by_id.insert(item.public.id, idx);
    }

    let elapsed_ms = start_time.elapsed().as_millis() as u64;
    on_progress(ScanProgress {
        phase: "Pemindaian FAT32 selesai".into(),
        scanned_records: scanned_dirs,
        total_records: scanned_dirs,
        found_deleted: deleted_count as u64,
        found_active: active_count as u64,
        percent: 100.0,
        elapsed_ms,
    });

    Ok(Fat32ScanSession {
        boot,
        entries,
        entries_by_id,
        deleted_count,
        active_count,
        elapsed_ms,
    })
}

fn short_name_checksum(sfn: &[u8]) -> u8 {
    let mut sum = 0u8;
    for &b in sfn.iter().take(11) {
        sum = sum.rotate_right(1).wrapping_add(b);
    }
    sum
}

fn decode_lfn_entry(raw: &[u8]) -> String {
    let mut chars = Vec::with_capacity(13);
    let ranges = [(1usize, 11usize), (14, 26), (28, 32)];
    for (start, end) in ranges {
        for pair in raw[start..end].chunks_exact(2) {
            let code = u16::from_le_bytes([pair[0], pair[1]]);
            if code == 0x0000 || code == 0xFFFF {
                return String::from_utf16_lossy(&chars);
            }
            chars.push(code);
        }
    }
    String::from_utf16_lossy(&chars)
}

fn decode_short_name(sfn: &[u8], first_erased: bool) -> String {
    let mut base_bytes = sfn[0..8].to_vec();
    if first_erased && !base_bytes.is_empty() {
        base_bytes[0] = b'_';
    }
    let base = String::from_utf8_lossy(&base_bytes).trim_end().to_string();
    let ext = String::from_utf8_lossy(&sfn[8..11]).trim_end().to_string();
    if ext.is_empty() {
        base
    } else {
        format!("{base}.{ext}")
    }
}

pub fn decode_dos_datetime(date: u16, time: u16) -> Option<i64> {
    if date == 0 {
        return None;
    }
    let year = 1980 + ((date >> 9) & 0x7F) as i32;
    let month = ((date >> 5) & 0x0F) as u32;
    let day = (date & 0x1F) as u32;
    let hour = ((time >> 11) & 0x1F) as u32;
    let min = ((time >> 5) & 0x3F) as u32;
    let sec = ((time & 0x1F) * 2) as u32;

    chrono::NaiveDate::from_ymd_opt(year, month, day)?
        .and_hms_opt(hour, min, sec)
        .map(|dt| dt.and_utc().timestamp())
}
