use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress};

const EXT4_SUPER_MAGIC: u16 = 0xEF53;
const EXT4_EXTENTS_FL: u32 = 0x0008_0000;
const EXT4_EXT_MAGIC: u16 = 0xF30A;
const EXT4_FEATURE_INCOMPAT_64BIT: u32 = 0x0080;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ext4Superblock {
    pub inodes_count: u32,
    pub blocks_count: u64,
    pub first_data_block: u32,
    pub block_size: u64,
    pub blocks_per_group: u32,
    pub inodes_per_group: u32,
    pub inode_size: u16,
    pub desc_size: u16,
    pub is_64bit: bool,
    pub group_count: u32,
    pub volume_name: String,
}

impl Ext4Superblock {
    pub fn parse(sb: &[u8]) -> Result<Self> {
        if sb.len() < 256 {
            return Err(RecoveryError::InvalidStructure(
                "Superblock ext4 terlalu pendek".into(),
            ));
        }
        let magic = u16::from_le_bytes([sb[0x38], sb[0x39]]);
        if magic != EXT4_SUPER_MAGIC {
            return Err(RecoveryError::InvalidStructure(
                "Magic superblock ext2/ext3/ext4 (0xEF53) tidak ditemukan".into(),
            ));
        }
        let inodes_count = u32::from_le_bytes(sb[0x00..0x04].try_into().unwrap());
        let blocks_lo = u32::from_le_bytes(sb[0x04..0x08].try_into().unwrap()) as u64;
        let first_data_block = u32::from_le_bytes(sb[0x14..0x18].try_into().unwrap());
        let log_block_size = u32::from_le_bytes(sb[0x18..0x1C].try_into().unwrap());
        let blocks_per_group = u32::from_le_bytes(sb[0x20..0x24].try_into().unwrap());
        let inodes_per_group = u32::from_le_bytes(sb[0x28..0x2C].try_into().unwrap());
        let rev_level = u32::from_le_bytes(sb[0x4C..0x50].try_into().unwrap());

        if log_block_size > 6 || inodes_count == 0 || blocks_per_group == 0 || inodes_per_group == 0 {
            return Err(RecoveryError::InvalidStructure(
                "Parameter geometri superblock ext4 tidak valid".into(),
            ));
        }

        let block_size = 1024u64 << log_block_size;
        let inode_size = if rev_level >= 1 {
            u16::from_le_bytes([sb[0x58], sb[0x59]]).max(128)
        } else {
            128
        };
        let feature_incompat = if rev_level >= 1 {
            u32::from_le_bytes(sb[0x60..0x64].try_into().unwrap())
        } else {
            0
        };
        let is_64bit = (feature_incompat & EXT4_FEATURE_INCOMPAT_64BIT) != 0;
        let desc_size = if is_64bit && sb.len() >= 0x100 {
            u16::from_le_bytes([sb[0xFE], sb[0xFF]]).max(64)
        } else {
            32
        };

        let blocks_hi = if is_64bit && sb.len() >= 0x154 {
            u32::from_le_bytes(sb[0x150..0x154].try_into().unwrap()) as u64
        } else {
            0
        };
        let blocks_count = blocks_lo | (blocks_hi << 32);

        let vol_raw = &sb[0x78..0x88];
        let end = vol_raw.iter().position(|&b| b == 0).unwrap_or(vol_raw.len());
        let volume_name = String::from_utf8_lossy(&vol_raw[..end]).trim().to_string();

        let group_count = blocks_count
            .saturating_sub(first_data_block as u64)
            .div_ceil(blocks_per_group as u64)
            .max(1) as u32;

        Ok(Self {
            inodes_count,
            blocks_count,
            first_data_block,
            block_size,
            blocks_per_group,
            inodes_per_group,
            inode_size,
            desc_size,
            is_64bit,
            group_count,
            volume_name,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ext4BlockRun {
    /// Physical filesystem block number (`None` = sparse zero run)
    pub start_block: Option<u64>,
    pub block_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ext4InternalEntry {
    pub public: RecoveredEntry,
    pub runs: Vec<Ext4BlockRun>,
}

#[derive(Serialize, Deserialize)]
pub struct Ext4ScanSession {
    pub superblock: Ext4Superblock,
    pub entries: Vec<Ext4InternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub deleted_count: usize,
    pub active_count: usize,
}

#[derive(Debug, Clone)]
struct GroupDesc {
    block_bitmap: u64,
    inode_table: u64,
}

#[derive(Debug, Clone)]
struct ParsedInode {
    inode_num: u32,
    mode: u16,
    size: u64,
    mtime: i64,
    dtime: u32,
    links_count: u16,
    runs: Vec<Ext4BlockRun>,
}

impl ParsedInode {
    fn is_dir(&self) -> bool {
        (self.mode & 0xF000) == 0x4000
    }
    fn is_regular_file(&self) -> bool {
        (self.mode & 0xF000) == 0x8000
    }
}

pub fn scan_ext4<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<Ext4ScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let mut sb_buf = [0u8; 1024];
    reader.read_exact_at(1024, &mut sb_buf)?;
    let sb = Ext4Superblock::parse(&sb_buf)?;

    // Block Group Descriptor Table immediately follows the superblock block
    let bgdt_block = if sb.block_size == 1024 { 2u64 } else { 1u64 };
    let bgdt_offset = bgdt_block * sb.block_size;
    let group_count = sb.group_count.min(4096) as usize;
    let bgdt_len = group_count * (sb.desc_size as usize);
    let mut bgdt_buf = vec![0u8; bgdt_len];
    let bgdt_read = reader.read_at(bgdt_offset, &mut bgdt_buf)?;

    let mut groups = Vec::with_capacity(group_count);
    for g in 0..group_count {
        let base = g * (sb.desc_size as usize);
        if base + 32 > bgdt_read {
            break;
        }
        let bb_lo = u32::from_le_bytes(bgdt_buf[base..base + 4].try_into().unwrap()) as u64;
        let it_lo = u32::from_le_bytes(bgdt_buf[base + 8..base + 12].try_into().unwrap()) as u64;
        let (bb_hi, it_hi) = if sb.is_64bit && sb.desc_size >= 64 && base + 44 <= bgdt_read {
            let b_hi = u32::from_le_bytes(bgdt_buf[base + 32..base + 36].try_into().unwrap()) as u64;
            let i_hi = u32::from_le_bytes(bgdt_buf[base + 40..base + 44].try_into().unwrap()) as u64;
            (b_hi, i_hi)
        } else {
            (0, 0)
        };
        groups.push(GroupDesc {
            block_bitmap: bb_lo | (bb_hi << 32),
            inode_table: it_lo | (it_hi << 32),
        });
    }

    on_progress(ScanProgress {
        phase: format!("Membaca tabel inode ext4 ({} group)...", groups.len()),
        scanned_records: 0,
        total_records: sb.inodes_count as u64,
        found_deleted: 0,
        found_active: 0,
        percent: 10.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    // Load block bitmaps for overwrite evaluation (cap total bitmap RAM at 32 MiB)
    let mut block_bitmaps: Vec<Vec<u8>> = Vec::with_capacity(groups.len());
    let bm_bytes_per_group = (sb.blocks_per_group as usize).div_ceil(8).min(sb.block_size as usize);
    let mut total_bm_ram = 0usize;
    for g in &groups {
        if total_bm_ram + bm_bytes_per_group <= 32 * 1024 * 1024 && g.block_bitmap > 0 {
            let mut bm = vec![0u8; bm_bytes_per_group];
            let _ = reader.read_at(g.block_bitmap * sb.block_size, &mut bm);
            total_bm_ram += bm.len();
            block_bitmaps.push(bm);
        } else {
            block_bitmaps.push(Vec::new());
        }
    }

    let is_block_allocated = |blk: u64| -> bool {
        if blk < sb.first_data_block as u64 {
            return true;
        }
        let rel = blk - sb.first_data_block as u64;
        let g = (rel / sb.blocks_per_group as u64) as usize;
        let bit = (rel % sb.blocks_per_group as u64) as usize;
        let Some(bm) = block_bitmaps.get(g) else {
            return false;
        };
        let byte_idx = bit / 8;
        if byte_idx >= bm.len() {
            return false;
        }
        (bm[byte_idx] & (1 << (bit % 8))) != 0
    };

    // Scan inodes across all groups
    let mut inodes: HashMap<u32, ParsedInode> = HashMap::new();
    let inode_sz = sb.inode_size as usize;
    let inodes_per_grp = sb.inodes_per_group as usize;
    let max_inodes_to_scan = (sb.inodes_count as usize).min(2_000_000);
    let mut scanned_inodes = 0usize;

    for (g_idx, group) in groups.iter().enumerate() {
        control.check()?;
        if scanned_inodes >= max_inodes_to_scan {
            break;
        }
        if group.inode_table == 0 {
            continue;
        }
        let table_off = group.inode_table.saturating_mul(sb.block_size);
        let grp_inodes = inodes_per_grp.min(max_inodes_to_scan - scanned_inodes);

        // Read inode table in 512 KiB chunks
        const CHUNK_INODES: usize = 2048;
        let mut chunk_buf = vec![0u8; CHUNK_INODES * inode_sz];
        let mut local_idx = 0usize;

        while local_idx < grp_inodes {
            control.check()?;
            let count = (grp_inodes - local_idx).min(CHUNK_INODES);
            let byte_len = count * inode_sz;
            let read_off = table_off.saturating_add((local_idx * inode_sz) as u64);
            let n = reader.read_at(read_off, &mut chunk_buf[..byte_len]).unwrap_or(0);
            if n < inode_sz {
                break;
            }
            let actual_count = n / inode_sz;

            for i in 0..actual_count {
                let raw = &chunk_buf[i * inode_sz..(i + 1) * inode_sz];
                let mode = u16::from_le_bytes([raw[0], raw[1]]);
                let file_type = mode & 0xF000;
                if file_type != 0x8000 && file_type != 0x4000 {
                    continue;
                }
                let size_lo = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as u64;
                let mtime = u32::from_le_bytes(raw[16..20].try_into().unwrap()) as i64;
                let dtime = u32::from_le_bytes(raw[20..24].try_into().unwrap());
                let links_count = u16::from_le_bytes([raw[26], raw[27]]);
                let flags = u32::from_le_bytes(raw[32..36].try_into().unwrap());
                let size_hi = if file_type == 0x8000 {
                    u32::from_le_bytes(raw[108..112].try_into().unwrap()) as u64
                } else {
                    0
                };
                let size = size_lo | (size_hi << 32);

                let inode_num = (g_idx * inodes_per_grp + local_idx + i + 1) as u32;
                let runs = extract_inode_runs(reader.as_ref(), &sb, &raw[40..100], flags, size);

                // Keep active directories, active regular files, or deleted files that still have data runs
                let is_deleted = dtime != 0 || links_count == 0;
                if file_type == 0x4000 || (!is_deleted) || (!runs.is_empty() && size > 0) {
                    inodes.insert(
                        inode_num,
                        ParsedInode {
                            inode_num,
                            mode,
                            size,
                            mtime,
                            dtime,
                            links_count,
                            runs,
                        },
                    );
                }
            }

            local_idx += actual_count;
            scanned_inodes += actual_count;
        }

        let pct = 10.0 + ((g_idx + 1) as f32 / groups.len().max(1) as f32) * 55.0;
        on_progress(ScanProgress {
            phase: format!("Memindai inode ext4 (group {}/{})...", g_idx + 1, groups.len()),
            scanned_records: scanned_inodes as u64,
            total_records: sb.inodes_count as u64,
            found_deleted: 0,
            found_active: inodes.len() as u64,
            percent: pct.min(68.0),
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        });
    }

    // Reconstruct directory names & recover deleted directory entries hidden in rec_len slack space!
    // Map: child_inode -> (parent_inode, name, was_deleted_dir_entry)
    let mut name_map: HashMap<u32, (u32, String, bool)> = HashMap::new();
    let dir_inodes: Vec<u32> = inodes
        .values()
        .filter(|ino| ino.is_dir())
        .map(|ino| ino.inode_num)
        .collect();

    for dir_ino in dir_inodes {
        control.check()?;
        let Some(dir) = inodes.get(&dir_ino) else {
            continue;
        };
        let mut dir_bytes = Vec::new();
        let max_dir = (dir.size as usize).min(2 * 1024 * 1024);
        read_runs_into_vec(reader.as_ref(), sb.block_size, &dir.runs, max_dir, &mut dir_bytes);

        parse_ext4_directory_blocks(&dir_bytes, sb.block_size as usize, dir_ino, &mut name_map);
    }

    // Resolve full paths recursively (with cycle guard)
    let resolve_path = |ino: u32, fallback_name: &str| -> (String, String) {
        let Some((parent, name, _)) = name_map.get(&ino) else {
            return (
                fallback_name.to_string(),
                format!(r"\LostInodes\{fallback_name}"),
            );
        };
        let mut parts = vec![name.clone()];
        let mut cur = *parent;
        let mut visited = HashSet::new();
        visited.insert(ino);
        while cur != 2 && cur != 0 && visited.insert(cur) && parts.len() < 32 {
            if let Some((p, n, _)) = name_map.get(&cur) {
                parts.push(n.clone());
                cur = *p;
            } else {
                break;
            }
        }
        parts.reverse();
        let full_path = format!(r"\{}", parts.join(r"\"));
        (name.clone(), full_path)
    };

    // Build RecoveredEntry list
    let mut entries = Vec::new();
    let mut entries_by_id = HashMap::new();
    let mut deleted_count = 0usize;
    let mut active_count = 0usize;
    let mut next_id = 1u64;

    let mut sorted_inos: Vec<u32> = inodes.keys().copied().collect();
    sorted_inos.sort_unstable();

    for ino_num in sorted_inos {
        // Skip reserved special inodes 1..10 except root
        if ino_num <= 10 {
            continue;
        }
        let ino = &inodes[&ino_num];
        if !ino.is_regular_file() || ino.size == 0 || ino.runs.is_empty() {
            continue;
        }

        let dir_deleted_flag = name_map.get(&ino_num).map(|(_, _, d)| *d).unwrap_or(false);
        let is_deleted = ino.dtime != 0 || ino.links_count == 0 || dir_deleted_flag;

        let fallback_name = format!("inode_{ino_num}.bin");
        let (name, full_path) = resolve_path(ino_num, &fallback_name);

        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();

        // Evaluate block allocation health from ext4 block bitmaps
        let mut total_blocks = 0u64;
        let mut overwritten_blocks = 0u64;
        for run in &ino.runs {
            if let Some(start_blk) = run.start_block {
                let sample_cap = run.block_count.min(4096);
                for b in 0..sample_cap {
                    total_blocks += 1;
                    if is_deleted && is_block_allocated(start_blk + b) {
                        overwritten_blocks += 1;
                    }
                }
            }
        }

        let recovery_chance = if !is_deleted {
            RecoveryChance::High
        } else if total_blocks == 0 {
            RecoveryChance::Unknown
        } else if overwritten_blocks == 0 {
            RecoveryChance::High
        } else if overwritten_blocks * 2 <= total_blocks {
            RecoveryChance::Medium
        } else {
            RecoveryChance::Low
        };

        if is_deleted {
            deleted_count += 1;
        } else {
            active_count += 1;
        }

        let id = next_id;
        next_id += 1;
        let idx = entries.len();
        entries_by_id.insert(id, idx);

        entries.push(Ext4InternalEntry {
            public: RecoveredEntry {
                id,
                mft_record: ino_num as u64,
                name,
                full_path,
                extension: ext.clone(),
                category: FileCategory::from_extension(&ext),
                size: ino.size,
                is_deleted,
                is_directory: false,
                is_resident: false,
                created_unix: None,
                modified_unix: if ino.mtime > 0 { Some(ino.mtime) } else { None },
                recovery_chance,
                overwritten_clusters: overwritten_blocks,
                total_clusters: total_blocks,
                source_method: "ext4 Inode / Extents".into(),
                is_system_noise: false,
                relevance_score: 0,
                integrity: IntegrityStatus::Unchecked,
                integrity_note: None,
            },
            runs: ino.runs.clone(),
        });
    }

    on_progress(ScanProgress {
        phase: "Pemindaian ext4 selesai".into(),
        scanned_records: sb.inodes_count as u64,
        total_records: sb.inodes_count as u64,
        found_deleted: deleted_count as u64,
        found_active: active_count as u64,
        percent: 90.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    Ok(Ext4ScanSession {
        superblock: sb,
        entries,
        entries_by_id,
        deleted_count,
        active_count,
    })
}

/// Parses active AND deleted directory entries (including slack-space deleted entries left after `rec_len` merge).
fn parse_ext4_directory_blocks(
    dir_bytes: &[u8],
    block_size: usize,
    dir_ino: u32,
    name_map: &mut HashMap<u32, (u32, String, bool)>,
) {
    let mut block_start = 0usize;
    while block_start < dir_bytes.len() {
        let block_end = (block_start + block_size).min(dir_bytes.len());
        let mut pos = block_start;
        while pos + 8 <= block_end {
            let inode = u32::from_le_bytes(dir_bytes[pos..pos + 4].try_into().unwrap());
            let rec_len = u16::from_le_bytes([dir_bytes[pos + 4], dir_bytes[pos + 5]]) as usize;
            let name_len = dir_bytes[pos + 6] as usize;
            if rec_len < 8 || pos + rec_len > block_end {
                break;
            }
            if inode != 0 && name_len > 0 && pos + 8 + name_len <= pos + rec_len {
                if let Ok(name) = std::str::from_utf8(&dir_bytes[pos + 8..pos + 8 + name_len]) {
                    if name != "." && name != ".." && is_clean_filename(name) {
                        name_map
                            .entry(inode)
                            .or_insert_with(|| (dir_ino, name.to_string(), false));
                    }
                }
            }

            // Scan slack space inside [actual_len .. rec_len] for deleted directory entries!
            let actual_len = if inode != 0 {
                ((8 + name_len) + 3) & !3
            } else {
                // If head entry was zeroed out (inode == 0), still check if name_len & trailing bytes survive
                8
            };
            if rec_len >= actual_len + 12 {
                let mut slack_pos = pos + actual_len;
                let entry_end = pos + rec_len;
                while slack_pos + 12 <= entry_end {
                    let del_ino =
                        u32::from_le_bytes(dir_bytes[slack_pos..slack_pos + 4].try_into().unwrap());
                    let del_rec = u16::from_le_bytes([
                        dir_bytes[slack_pos + 4],
                        dir_bytes[slack_pos + 5],
                    ]) as usize;
                    let del_nlen = dir_bytes[slack_pos + 6] as usize;
                    let del_ftype = dir_bytes[slack_pos + 7];
                    if del_ino > 10
                        && del_nlen > 0
                        && del_nlen <= 255
                        && del_ftype <= 7
                        && slack_pos + 8 + del_nlen <= entry_end
                    {
                        if let Ok(dname) =
                            std::str::from_utf8(&dir_bytes[slack_pos + 8..slack_pos + 8 + del_nlen])
                        {
                            if dname != "." && dname != ".." && is_clean_filename(dname) {
                                name_map
                                    .entry(del_ino)
                                    .or_insert_with(|| (dir_ino, dname.to_string(), true));
                                let step = if del_rec >= 8 && slack_pos + del_rec <= entry_end {
                                    del_rec
                                } else {
                                    ((8 + del_nlen) + 3) & !3
                                };
                                slack_pos += step.max(8);
                                continue;
                            }
                        }
                    }
                    slack_pos += 4;
                }
            }

            pos += rec_len;
        }
        block_start += block_size;
    }
}

fn is_clean_filename(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.bytes()
            .all(|b| b >= 0x20 && b != b'/' && b != 0x7F)
}

fn extract_inode_runs(
    reader: &dyn RawReader,
    sb: &Ext4Superblock,
    i_block: &[u8],
    flags: u32,
    file_size: u64,
) -> Vec<Ext4BlockRun> {
    if i_block.len() < 60 {
        return Vec::new();
    }

    // Modern ext4 Extent Tree
    if (flags & EXT4_EXTENTS_FL) != 0 && u16::from_le_bytes([i_block[0], i_block[1]]) == EXT4_EXT_MAGIC {
        let mut runs = Vec::new();
        parse_extent_node(reader, sb, i_block, &mut runs, 0);
        return runs;
    }

    // Classic ext2/ext3 direct + single/double indirect block pointers
    let max_blocks = file_size.div_ceil(sb.block_size).min(1_048_576);
    let mut blocks = Vec::new();
    for i in 0..12 {
        if blocks.len() as u64 >= max_blocks {
            break;
        }
        let b = u32::from_le_bytes(i_block[i * 4..(i + 1) * 4].try_into().unwrap()) as u64;
        if b < sb.blocks_count {
            blocks.push(if b == 0 { None } else { Some(b) });
        }
    }

    // Single indirect block (i_block[12])
    let ind_blk = u32::from_le_bytes(i_block[48..52].try_into().unwrap()) as u64;
    if ind_blk > 0 && ind_blk < sb.blocks_count && (blocks.len() as u64) < max_blocks {
        read_indirect_ptrs(reader, sb, ind_blk, max_blocks, &mut blocks);
    }

    // Double indirect block (i_block[13])
    let dind_blk = u32::from_le_bytes(i_block[52..56].try_into().unwrap()) as u64;
    if dind_blk > 0 && dind_blk < sb.blocks_count && (blocks.len() as u64) < max_blocks {
        let mut buf = vec![0u8; sb.block_size as usize];
        if reader.read_at(dind_blk * sb.block_size, &mut buf).unwrap_or(0) >= 4 {
            for chunk in buf.chunks_exact(4) {
                if blocks.len() as u64 >= max_blocks {
                    break;
                }
                let sub = u32::from_le_bytes(chunk.try_into().unwrap()) as u64;
                if sub > 0 && sub < sb.blocks_count {
                    read_indirect_ptrs(reader, sb, sub, max_blocks, &mut blocks);
                }
            }
        }
    }

    // Trim trailing None (sparse) blocks and compress contiguous blocks into runs
    while blocks.last() == Some(&None) {
        blocks.pop();
    }
    compress_block_list(&blocks)
}

fn read_indirect_ptrs(
    reader: &dyn RawReader,
    sb: &Ext4Superblock,
    blk: u64,
    max_blocks: u64,
    out: &mut Vec<Option<u64>>,
) {
    let mut buf = vec![0u8; sb.block_size as usize];
    if reader.read_at(blk * sb.block_size, &mut buf).unwrap_or(0) < 4 {
        return;
    }
    for chunk in buf.chunks_exact(4) {
        if out.len() as u64 >= max_blocks {
            break;
        }
        let b = u32::from_le_bytes(chunk.try_into().unwrap()) as u64;
        if b < sb.blocks_count {
            out.push(if b == 0 { None } else { Some(b) });
        }
    }
}

fn parse_extent_node(
    reader: &dyn RawReader,
    sb: &Ext4Superblock,
    node: &[u8],
    out: &mut Vec<Ext4BlockRun>,
    recursion: u8,
) {
    if recursion > 5 || node.len() < 12 {
        return;
    }
    let magic = u16::from_le_bytes([node[0], node[1]]);
    if magic != EXT4_EXT_MAGIC {
        return;
    }
    let entries = u16::from_le_bytes([node[2], node[3]]) as usize;
    let depth = u16::from_le_bytes([node[6], node[7]]);

    if depth == 0 {
        for i in 0..entries {
            let off = 12 + i * 12;
            if off + 12 > node.len() {
                break;
            }
            let ee_len_raw = u16::from_le_bytes([node[off + 4], node[off + 5]]);
            let ee_len = if ee_len_raw > 32768 {
                (ee_len_raw - 32768) as u64
            } else {
                ee_len_raw as u64
            };
            let start_hi = u16::from_le_bytes([node[off + 6], node[off + 7]]) as u64;
            let start_lo = u32::from_le_bytes(node[off + 8..off + 12].try_into().unwrap()) as u64;
            let start_blk = start_lo | (start_hi << 32);
            if ee_len > 0 && start_blk < sb.blocks_count {
                out.push(Ext4BlockRun {
                    start_block: Some(start_blk),
                    block_count: ee_len,
                });
            }
        }
    } else {
        let mut child_buf = vec![0u8; sb.block_size as usize];
        for i in 0..entries {
            let off = 12 + i * 12;
            if off + 12 > node.len() {
                break;
            }
            let leaf_lo = u32::from_le_bytes(node[off + 4..off + 8].try_into().unwrap()) as u64;
            let leaf_hi = u16::from_le_bytes([node[off + 8], node[off + 9]]) as u64;
            let child_blk = leaf_lo | (leaf_hi << 32);
            if child_blk > 0 && child_blk < sb.blocks_count {
                if reader.read_at(child_blk * sb.block_size, &mut child_buf).unwrap_or(0) >= 12 {
                    parse_extent_node(reader, sb, &child_buf, out, recursion + 1);
                }
            }
        }
    }
}

fn compress_block_list(blocks: &[Option<u64>]) -> Vec<Ext4BlockRun> {
    let mut runs: Vec<Ext4BlockRun> = Vec::new();
    for &b in blocks {
        if let Some(last) = runs.last_mut() {
            match (last.start_block, b) {
                (Some(s), Some(cur)) if s + last.block_count == cur => {
                    last.block_count += 1;
                    continue;
                }
                (None, None) => {
                    last.block_count += 1;
                    continue;
                }
                _ => {}
            }
        }
        runs.push(Ext4BlockRun {
            start_block: b,
            block_count: 1,
        });
    }
    runs
}

fn read_runs_into_vec(
    reader: &dyn RawReader,
    block_size: u64,
    runs: &[Ext4BlockRun],
    max_len: usize,
    out: &mut Vec<u8>,
) {
    let mut remaining = max_len;
    let mut scratch = vec![0u8; (block_size as usize).min(262_144)];
    for run in runs {
        if remaining == 0 {
            break;
        }
        let run_bytes = (run.block_count * block_size) as usize;
        let to_read = remaining.min(run_bytes);
        if let Some(start_blk) = run.start_block {
            let mut off = start_blk * block_size;
            let mut left = to_read;
            while left > 0 {
                let step = left.min(scratch.len());
                let n = reader.read_at(off, &mut scratch[..step]).unwrap_or(0);
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&scratch[..n]);
                off += n as u64;
                left -= n;
                remaining -= n;
            }
        } else {
            out.resize(out.len() + to_read, 0);
            remaining -= to_read;
        }
    }
}

impl Ext4ScanSession {
    pub fn covered_start_offsets(&self) -> Vec<u64> {
        let mut offsets = Vec::new();
        for e in &self.entries {
            if let Some(first) = e.runs.first().and_then(|r| r.start_block) {
                offsets.push(first.saturating_mul(self.superblock.block_size));
            }
        }
        offsets
    }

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

        let want = ((total_size - file_offset) as usize).min(buf.len());
        let bsize = self.superblock.block_size;
        let mut written = 0usize;
        let mut cur_file_pos = 0u64;

        for run in &entry.runs {
            if written >= want {
                break;
            }
            let run_len = run.block_count.saturating_mul(bsize);
            let run_end = cur_file_pos.saturating_add(run_len);

            if file_offset + (written as u64) < run_end {
                let target_pos = file_offset + (written as u64);
                let in_run_off = target_pos.saturating_sub(cur_file_pos);
                let avail = (run_len - in_run_off).min((want - written) as u64) as usize;
                if let Some(start_blk) = run.start_block {
                    let disk_off = start_blk.saturating_mul(bsize).saturating_add(in_run_off);
                    let n = reader.read_at(disk_off, &mut buf[written..written + avail])?;
                    if n == 0 {
                        break;
                    }
                    written += n;
                } else {
                    buf[written..written + avail].fill(0);
                    written += avail;
                }
            }
            cur_file_pos = run_end;
        }

        Ok(written)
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
        let total = self.entries[idx].public.size;
        let want = (total as usize).min(max_bytes);
        let mut buf = vec![0u8; want];
        let n = self.read_entry_at(reader, entry_id, 0, &mut buf)?;
        buf.truncate(n);
        Ok((buf, total))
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
        let mut written_total = 0u64;
        let bsize = self.superblock.block_size;
        let mut buf = vec![0u8; 512 * 1024];

        for run in &entry.runs {
            if remaining == 0 {
                break;
            }
            let run_bytes = run.block_count.saturating_mul(bsize).min(remaining);
            if let Some(start_blk) = run.start_block {
                let mut disk_off = start_blk.saturating_mul(bsize);
                let mut left = run_bytes;
                while left > 0 {
                    let step = (left as usize).min(buf.len());
                    let n = reader.read_at(disk_off, &mut buf[..step])?;
                    if n == 0 {
                        break;
                    }
                    writer.write_all(&buf[..n])?;
                    disk_off += n as u64;
                    left -= n as u64;
                    remaining -= n as u64;
                    written_total += n as u64;
                }
            } else {
                let zeros = vec![0u8; 65536];
                let mut left = run_bytes;
                while left > 0 {
                    let step = (left as usize).min(zeros.len());
                    writer.write_all(&zeros[..step])?;
                    left -= step as u64;
                    remaining -= step as u64;
                    written_total += step as u64;
                }
            }
        }

        Ok(written_total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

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
    fn ext4_recovers_deleted_extent_file_via_dir_slack_exact_sha256() {
        // Synthetic 256 KiB ext4 volume: 4096 B/block, 64 blocks, 1 block group
        let bsize = 4096usize;
        let mut img = vec![0u8; 64 * bsize];

        // Superblock at byte offset 1024
        let sb = 1024usize;
        img[sb + 0x00..sb + 0x04].copy_from_slice(&64u32.to_le_bytes()); // inodes_count
        img[sb + 0x04..sb + 0x08].copy_from_slice(&64u32.to_le_bytes()); // blocks_count
        img[sb + 0x14..sb + 0x18].copy_from_slice(&0u32.to_le_bytes()); // first_data_block
        img[sb + 0x18..sb + 0x1C].copy_from_slice(&2u32.to_le_bytes()); // log_block_size=2 => 4096B
        img[sb + 0x20..sb + 0x24].copy_from_slice(&64u32.to_le_bytes()); // blocks_per_group
        img[sb + 0x28..sb + 0x2C].copy_from_slice(&64u32.to_le_bytes()); // inodes_per_group
        img[sb + 0x38..sb + 0x3A].copy_from_slice(&EXT4_SUPER_MAGIC.to_le_bytes());
        img[sb + 0x4C..sb + 0x50].copy_from_slice(&1u32.to_le_bytes()); // rev_level = 1
        img[sb + 0x58..sb + 0x5A].copy_from_slice(&256u16.to_le_bytes()); // inode_size = 256

        // BGDT at block 1 (offset 4096): block_bitmap=2, inode_bitmap=3, inode_table=4
        let bgdt = bsize;
        img[bgdt..bgdt + 4].copy_from_slice(&2u32.to_le_bytes());
        img[bgdt + 4..bgdt + 8].copy_from_slice(&3u32.to_le_bytes());
        img[bgdt + 8..bgdt + 12].copy_from_slice(&4u32.to_le_bytes());

        // Block bitmap at block 2: mark blocks 0..10 allocated, blocks 20..25 FREE!
        img[2 * bsize] = 0xFF;
        img[2 * bsize + 1] = 0x07;

        // Helper to write inode (1-indexed) into inode table at block 4
        let inode_off = |ino: usize| 4 * bsize + (ino - 1) * 256;

        // Inode 2: Root directory stored at block 10
        let root_ino = inode_off(2);
        img[root_ino..root_ino + 2].copy_from_slice(&0x41EDu16.to_le_bytes()); // dir
        img[root_ino + 4..root_ino + 8].copy_from_slice(&(bsize as u32).to_le_bytes());
        img[root_ino + 26..root_ino + 28].copy_from_slice(&2u16.to_le_bytes());
        img[root_ino + 32..root_ino + 36].copy_from_slice(&EXT4_EXTENTS_FL.to_le_bytes());
        // Extent header: magic 0xF30A, entries=1, max=4, depth=0; extent: block=0, len=1, start=10
        let ib = root_ino + 40;
        img[ib..ib + 2].copy_from_slice(&EXT4_EXT_MAGIC.to_le_bytes());
        img[ib + 2..ib + 4].copy_from_slice(&1u16.to_le_bytes());
        img[ib + 4..ib + 6].copy_from_slice(&4u16.to_le_bytes());
        img[ib + 16..ib + 18].copy_from_slice(&1u16.to_le_bytes());
        img[ib + 20..ib + 24].copy_from_slice(&10u32.to_le_bytes());

        // Root directory block at block 10:
        // Entry 1: "." (rec_len = 12)
        let d = 10 * bsize;
        img[d..d + 4].copy_from_slice(&2u32.to_le_bytes());
        img[d + 4..d + 6].copy_from_slice(&12u16.to_le_bytes());
        img[d + 6] = 1;
        img[d + 7] = 2;
        img[d + 8] = b'.';
        // Entry 2: ".." with rec_len expanded to rest of block (4084) -> hides deleted Entry 3 in slack!
        let d2 = d + 12;
        img[d2..d2 + 4].copy_from_slice(&2u32.to_le_bytes());
        img[d2 + 4..d2 + 6].copy_from_slice(&((bsize - 12) as u16).to_le_bytes());
        img[d2 + 6] = 2;
        img[d2 + 7] = 2;
        img[d2 + 8..d2 + 10].copy_from_slice(b"..");

        // Deleted entry lingering in slack right after ".." (at d2 + 12): inode 12, "laporan_linux.txt"
        let del_name = b"laporan_linux.txt";
        let d3 = d2 + 12;
        img[d3..d3 + 4].copy_from_slice(&12u32.to_le_bytes());
        img[d3 + 4..d3 + 6].copy_from_slice(&28u16.to_le_bytes());
        img[d3 + 6] = del_name.len() as u8;
        img[d3 + 7] = 1; // regular file
        img[d3 + 8..d3 + 8 + del_name.len()].copy_from_slice(del_name);

        // Deleted file payload (5500 bytes across blocks 20..22)
        let payload: Vec<u8> = (0..5500).map(|i| ((i * 53 + 11) & 0xFF) as u8).collect();
        img[20 * bsize..20 * bsize + payload.len()].copy_from_slice(&payload);

        // Inode 12: Deleted regular file (dtime != 0, links = 0), extent -> 2 blocks at block 20
        let ino12 = inode_off(12);
        img[ino12..ino12 + 2].copy_from_slice(&0x81A4u16.to_le_bytes()); // regular file
        img[ino12 + 4..ino12 + 8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        img[ino12 + 16..ino12 + 20].copy_from_slice(&1_735_000_000u32.to_le_bytes()); // mtime
        img[ino12 + 20..ino12 + 24].copy_from_slice(&1_735_100_000u32.to_le_bytes()); // dtime (deleted!)
        img[ino12 + 26..ino12 + 28].copy_from_slice(&0u16.to_le_bytes()); // links = 0
        img[ino12 + 32..ino12 + 36].copy_from_slice(&EXT4_EXTENTS_FL.to_le_bytes());
        let ib12 = ino12 + 40;
        img[ib12..ib12 + 2].copy_from_slice(&EXT4_EXT_MAGIC.to_le_bytes());
        img[ib12 + 2..ib12 + 4].copy_from_slice(&1u16.to_le_bytes());
        img[ib12 + 4..ib12 + 6].copy_from_slice(&4u16.to_le_bytes());
        img[ib12 + 16..ib12 + 18].copy_from_slice(&2u16.to_le_bytes());
        img[ib12 + 20..ib12 + 24].copy_from_slice(&20u32.to_le_bytes());

        let reader: Arc<dyn RawReader> = Arc::new(MemReader(img));
        let control = ScanControl::new();
        let session = scan_ext4(&reader, &control, |_| {}).expect("ext4 scan failed");

        assert_eq!(session.deleted_count, 1);
        let hit = &session.entries[0];
        assert_eq!(hit.public.name, "laporan_linux.txt");
        assert_eq!(hit.public.full_path, r"\laporan_linux.txt");
        assert_eq!(hit.public.recovery_chance, RecoveryChance::High);

        let mut recovered = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), hit.public.id, &mut recovered)
            .unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&recovered)),
            hex::encode(Sha256::digest(&payload))
        );
    }
}
