use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::fs::fat32::decode_dos_datetime;
use crate::io::RawReader;
use crate::types::{
    FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExFatBootSector {
    pub bytes_per_sector: u64,
    pub sectors_per_cluster: u64,
    pub cluster_size: u64,
    pub fat_offset_bytes: u64,
    pub fat_length_bytes: u64,
    pub cluster_heap_offset: u64,
    pub cluster_count: u32,
    pub root_dir_cluster: u32,
}

impl ExFatBootSector {
    pub fn parse(boot: &[u8]) -> Result<Self> {
        if boot.len() < 512 || &boot[3..11] != b"EXFAT   " {
            return Err(RecoveryError::UnsupportedFileSystem {
                details: "Boot sector bukan exFAT valid".into(),
            });
        }

        let fat_offset_sec = u32::from_le_bytes(boot[0x50..0x54].try_into().unwrap()) as u64;
        let fat_length_sec = u32::from_le_bytes(boot[0x54..0x58].try_into().unwrap()) as u64;
        let heap_offset_sec = u32::from_le_bytes(boot[0x58..0x5C].try_into().unwrap()) as u64;
        let cluster_count = u32::from_le_bytes(boot[0x5C..0x60].try_into().unwrap());
        let root_dir_cluster = u32::from_le_bytes(boot[0x60..0x64].try_into().unwrap());

        let bps_shift = boot[0x6C];
        let spc_shift = boot[0x6D];
        if !(9..=12).contains(&bps_shift) || spc_shift > 25 || root_dir_cluster < 2 {
            return Err(RecoveryError::InvalidStructure(
                "Parameter shift exFAT tidak valid".into(),
            ));
        }

        let bytes_per_sector = 1u64 << bps_shift;
        let sectors_per_cluster = 1u64 << spc_shift;
        let cluster_size = bytes_per_sector * sectors_per_cluster;

        Ok(Self {
            bytes_per_sector,
            sectors_per_cluster,
            cluster_size,
            fat_offset_bytes: fat_offset_sec * bytes_per_sector,
            fat_length_bytes: fat_length_sec * bytes_per_sector,
            cluster_heap_offset: heap_offset_sec * bytes_per_sector,
            cluster_count,
            root_dir_cluster,
        })
    }

    pub fn cluster_offset(&self, cluster: u32) -> Option<u64> {
        if cluster < 2 {
            return None;
        }
        Some(
            self.cluster_heap_offset
                .saturating_add((cluster as u64 - 2).saturating_mul(self.cluster_size)),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExFatInternalEntry {
    pub public: RecoveredEntry,
    pub clusters: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
pub struct ExFatScanSession {
    pub boot: ExFatBootSector,
    pub entries: Vec<ExFatInternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub deleted_count: usize,
    pub active_count: usize,
    pub elapsed_ms: u64,
}

impl ExFatScanSession {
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
            .filter_map(|e| e.clusters.first().and_then(|&c| self.boot.cluster_offset(c)))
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

        for &c in &entry.clusters {
            if out.len() >= want {
                break;
            }
            let Some(off) = self.boot.cluster_offset(c) else {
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

        for &c in &entry.clusters {
            if remaining == 0 {
                break;
            }
            let Some(off) = self.boot.cluster_offset(c) else {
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

struct ExFatTable {
    entries: Vec<u32>,
}

impl ExFatTable {
    fn load(reader: &dyn RawReader, boot: &ExFatBootSector) -> Result<Self> {
        let bytes = boot.fat_length_bytes.min(64 * 1024 * 1024) as usize;
        let mut raw = vec![0u8; bytes];
        let n = reader.read_at(boot.fat_offset_bytes, &mut raw)?;
        let count = n / 4;
        let mut entries = Vec::with_capacity(count);
        for chunk in raw[..count * 4].chunks_exact(4) {
            entries.push(u32::from_le_bytes(chunk.try_into().unwrap()));
        }
        Ok(Self { entries })
    }

    fn follow_chain(&self, start: u32, max_clusters: usize) -> Vec<u32> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = start;
        while cur >= 2 && chain.len() < max_clusters && seen.insert(cur) {
            chain.push(cur);
            match self.entries.get(cur as usize).copied() {
                Some(next) if (2..0xFFFF_FFF7).contains(&next) => cur = next,
                _ => break,
            }
        }
        chain
    }
}

/// Builds an `AllocatedClusterMap` from the exFAT Allocation Bitmap (`0x81`) so Deep Scan
/// skips all live/active clusters and scans only unallocated space.
pub fn load_exfat_allocation_map(
    reader: &dyn RawReader,
) -> Option<crate::carver::AllocatedClusterMap> {
    let mut boot_buf = [0u8; 512];
    if reader.read_at(0, &mut boot_buf).ok()? < 512 {
        return None;
    }
    let boot = ExFatBootSector::parse(&boot_buf).ok()?;
    let fat = ExFatTable::load(reader, &boot).ok()?;
    let root_bytes = read_directory_bytes(reader, &boot, &fat, boot.root_dir_cluster, false, 0).ok()?;
    let bits = load_exfat_bitmap(reader, &boot, &root_bytes)?;
    let total = (boot.cluster_count as u64).min((bits.len() as u64) * 8);
    Some(crate::carver::AllocatedClusterMap {
        cluster_size: boot.cluster_size,
        data_start_offset: boot.cluster_heap_offset,
        total_clusters: total,
        bits,
    })
}

/// Scans an exFAT volume for active and deleted files (preserving full UTF-16 names and
/// evaluating deleted cluster integrity via the exFAT Allocation Bitmap).
pub fn scan_exfat<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<ExFatScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let mut boot_buf = [0u8; 512];
    reader.read_exact_at(0, &mut boot_buf)?;
    let boot = ExFatBootSector::parse(&boot_buf)?;

    on_progress(ScanProgress {
        phase: "Membaca struktur exFAT...".into(),
        scanned_records: 0,
        total_records: boot.cluster_count as u64,
        found_deleted: 0,
        found_active: 0,
        percent: 5.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    let fat = ExFatTable::load(reader.as_ref(), &boot)?;

    // Read root directory first to discover Allocation Bitmap (entry type 0x81)
    let root_bytes = read_directory_bytes(reader.as_ref(), &boot, &fat, boot.root_dir_cluster, false, 0)?;
    let alloc_bitmap = load_exfat_bitmap(reader.as_ref(), &boot, &root_bytes);

    let mut entries: Vec<ExFatInternalEntry> = Vec::new();
    let mut entries_by_id: HashMap<u64, usize> = HashMap::new();
    let mut deleted_count = 0usize;
    let mut active_count = 0usize;

    // Queue: (start_cluster, path, no_fat_chain, size_bytes, is_deleted_dir)
    let mut dir_queue: Vec<(u32, String, bool, u64, bool)> =
        vec![(boot.root_dir_cluster, String::new(), false, 0, false)];
    let mut visited_dirs: HashSet<u32> = HashSet::new();
    let mut scanned_dirs = 0u64;

    while let Some((dir_cluster, dir_path, no_fat_chain, dir_size, parent_deleted)) =
        dir_queue.pop()
    {
        control.check()?;
        if dir_cluster < 2 || !visited_dirs.insert(dir_cluster) {
            continue;
        }
        scanned_dirs += 1;

        let dir_bytes = if dir_cluster == boot.root_dir_cluster && !parent_deleted {
            root_bytes.clone()
        } else {
            read_directory_bytes(
                reader.as_ref(),
                &boot,
                &fat,
                dir_cluster,
                no_fat_chain || parent_deleted,
                dir_size,
            )?
        };

        let recs: Vec<&[u8]> = dir_bytes.chunks_exact(32).collect();
        let mut i = 0usize;
        while i < recs.len() {
            let rec = recs[i];
            let etype = rec[0];
            if etype == 0x00 {
                break;
            }

            // File Directory Entry: 0x85 (live) or 0x05 (deleted)
            if etype == 0x85 || etype == 0x05 {
                let is_deleted = etype == 0x05 || parent_deleted;
                let sec_count = rec[1] as usize;
                let file_attrs = u16::from_le_bytes([rec[4], rec[5]]);
                let is_dir = (file_attrs & 0x10) != 0;
                let create_ts = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                let mod_ts = u32::from_le_bytes(rec[12..16].try_into().unwrap());

                if sec_count >= 2 && i + sec_count < recs.len() {
                    let stream = recs[i + 1];
                    let expected_stream = if etype == 0x85 { 0xC0 } else { 0x40 };
                    if stream[0] == expected_stream || stream[0] == 0xC0 || stream[0] == 0x40 {
                        let stream_flags = stream[1];
                        let item_no_fat_chain = (stream_flags & 0x02) != 0;
                        let name_len = stream[3] as usize;
                        let first_cluster =
                            u32::from_le_bytes(stream[20..24].try_into().unwrap());
                        let data_length =
                            u64::from_le_bytes(stream[24..32].try_into().unwrap());

                        // Collect UTF-16LE filename across File Name entries (0xC1 / 0x41)
                        let mut utf16 = Vec::with_capacity(name_len);
                        for k in 2..=sec_count {
                            let fn_rec = recs[i + k];
                            if fn_rec[0] != 0xC1 && fn_rec[0] != 0x41 {
                                break;
                            }
                            for pair in fn_rec[2..32].chunks_exact(2) {
                                if utf16.len() >= name_len {
                                    break;
                                }
                                utf16.push(u16::from_le_bytes([pair[0], pair[1]]));
                            }
                        }
                        let name = String::from_utf16_lossy(&utf16);

                        if !name.is_empty() {
                            let full_path = if dir_path.is_empty() {
                                format!("\\{name}")
                            } else {
                                format!("{dir_path}\\{name}")
                            };

                            if is_dir {
                                if first_cluster >= 2 {
                                    dir_queue.push((
                                        first_cluster,
                                        full_path,
                                        item_no_fat_chain,
                                        data_length,
                                        is_deleted,
                                    ));
                                }
                            } else {
                                let needed = if data_length == 0 {
                                    0usize
                                } else {
                                    ((data_length + boot.cluster_size - 1) / boot.cluster_size)
                                        as usize
                                };

                                let clusters = if needed == 0 || first_cluster < 2 {
                                    Vec::new()
                                } else if item_no_fat_chain || is_deleted {
                                    (0..needed.min(262_144))
                                        .map(|k| first_cluster.saturating_add(k as u32))
                                        .collect()
                                } else {
                                    fat.follow_chain(first_cluster, needed.max(1))
                                };

                                let (chance, overwritten, total_c) = if !is_deleted {
                                    (RecoveryChance::High, 0, clusters.len() as u64)
                                } else if clusters.is_empty() {
                                    (RecoveryChance::Unknown, 0, 0)
                                } else if let Some(bm) = &alloc_bitmap {
                                    evaluate_exfat_clusters(bm, &clusters)
                                } else {
                                    (RecoveryChance::Unknown, 0, clusters.len() as u64)
                                };

                                let extension = name
                                    .rsplit_once('.')
                                    .map(|(_, e)| e.to_ascii_lowercase())
                                    .unwrap_or_default();
                                let category = FileCategory::from_extension(&extension);

                                if is_deleted {
                                    deleted_count += 1;
                                } else {
                                    active_count += 1;
                                }

                                let id = (entries.len() as u64) + 1;
                                entries.push(ExFatInternalEntry {
                                    public: RecoveredEntry {
                                        id,
                                        mft_record: first_cluster as u64,
                                        name,
                                        full_path,
                                        extension,
                                        category,
                                        size: data_length,
                                        is_deleted,
                                        is_directory: false,
                                        is_resident: false,
                                        created_unix: decode_dos_datetime(
                                            (create_ts >> 16) as u16,
                                            (create_ts & 0xFFFF) as u16,
                                        ),
                                        modified_unix: decode_dos_datetime(
                                            (mod_ts >> 16) as u16,
                                            (mod_ts & 0xFFFF) as u16,
                                        ),
                                        recovery_chance: chance,
                                        overwritten_clusters: overwritten,
                                        total_clusters: total_c,
                                        source_method: "exFAT".to_string(),
                                        is_system_noise: false,
                                        relevance_score: 0,
                                        integrity: IntegrityStatus::Unchecked,
                                        integrity_note: None,
                                    },
                                    clusters,
                                });
                            }
                        }

                        i += sec_count + 1;
                        continue;
                    }
                }
            }

            i += 1;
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
        phase: "Pemindaian exFAT selesai".into(),
        scanned_records: scanned_dirs,
        total_records: scanned_dirs,
        found_deleted: deleted_count as u64,
        found_active: active_count as u64,
        percent: 100.0,
        elapsed_ms,
    });

    Ok(ExFatScanSession {
        boot,
        entries,
        entries_by_id,
        deleted_count,
        active_count,
        elapsed_ms,
    })
}

fn read_directory_bytes(
    reader: &dyn RawReader,
    boot: &ExFatBootSector,
    fat: &ExFatTable,
    start_cluster: u32,
    contiguous: bool,
    size_hint: u64,
) -> Result<Vec<u8>> {
    let clusters = if contiguous {
        let count = if size_hint > 0 {
            ((size_hint + boot.cluster_size - 1) / boot.cluster_size).min(256) as u32
        } else {
            1
        };
        (0..count).map(|k| start_cluster.saturating_add(k)).collect()
    } else {
        fat.follow_chain(start_cluster, 2048)
    };

    let mut out = Vec::with_capacity(clusters.len() * boot.cluster_size as usize);
    let mut cbuf = vec![0u8; boot.cluster_size as usize];
    for c in clusters {
        if let Some(off) = boot.cluster_offset(c) {
            let n = reader.read_at(off, &mut cbuf)?;
            out.extend_from_slice(&cbuf[..n]);
        }
    }
    Ok(out)
}

fn load_exfat_bitmap(
    reader: &dyn RawReader,
    boot: &ExFatBootSector,
    root_bytes: &[u8],
) -> Option<Vec<u8>> {
    for rec in root_bytes.chunks_exact(32) {
        if rec[0] == 0x81 {
            let first_cluster = u32::from_le_bytes(rec[20..24].try_into().ok()?);
            let data_len = u64::from_le_bytes(rec[24..32].try_into().ok()?)
                .min(32 * 1024 * 1024) as usize;
            let off = boot.cluster_offset(first_cluster)?;
            let mut bm = vec![0u8; data_len];
            let n = reader.read_at(off, &mut bm).ok()?;
            bm.truncate(n);
            return Some(bm);
        }
    }
    None
}

fn evaluate_exfat_clusters(bm: &[u8], clusters: &[u32]) -> (RecoveryChance, u64, u64) {
    let mut overwritten = 0u64;
    let total = clusters.len() as u64;
    for &c in clusters {
        if c < 2 {
            continue;
        }
        let bit_index = (c - 2) as usize;
        let byte_idx = bit_index / 8;
        let bit_pos = bit_index % 8;
        if let Some(&b) = bm.get(byte_idx) {
            if ((b >> bit_pos) & 1) != 0 {
                overwritten += 1;
            }
        }
    }
    let chance = if total == 0 {
        RecoveryChance::Unknown
    } else if overwritten == 0 {
        RecoveryChance::High
    } else if overwritten < total {
        RecoveryChance::Medium
    } else {
        RecoveryChance::Low
    };
    (chance, overwritten, total)
}
