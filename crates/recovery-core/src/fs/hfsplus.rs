use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress};

/// Mac HFS+ epoch starts 1904-01-01; Unix epoch starts 1970-01-01 (difference = 2,082,844,800 s).
const MAC_EPOCH_OFFSET: i64 = 2_082_844_800;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfsExtent {
    pub start_block: u32,
    pub block_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfsPlusVolumeHeader {
    pub is_hfsx: bool,
    pub version: u16,
    pub block_size: u64,
    pub total_blocks: u32,
    pub file_count: u32,
    pub folder_count: u32,
    pub catalog_logical_size: u64,
    pub catalog_extents: Vec<HfsExtent>,
}

impl HfsPlusVolumeHeader {
    pub fn parse(hdr: &[u8]) -> Result<Self> {
        if hdr.len() < 512 {
            return Err(RecoveryError::InvalidStructure(
                "HFS+ Volume Header terlalu pendek".into(),
            ));
        }
        let is_hfsx = match &hdr[0..2] {
            b"H+" => false,
            b"HX" => true,
            _ => {
                return Err(RecoveryError::InvalidStructure(
                    "Signature HFS+ ('H+' / 'HX') tidak ditemukan".into(),
                ));
            }
        };
        let version = u16::from_be_bytes([hdr[2], hdr[3]]);
        let block_size = u32::from_be_bytes(hdr[40..44].try_into().unwrap()) as u64;
        let total_blocks = u32::from_be_bytes(hdr[44..48].try_into().unwrap());
        let file_count = u32::from_be_bytes(hdr[32..36].try_into().unwrap());
        let folder_count = u32::from_be_bytes(hdr[36..40].try_into().unwrap());

        if !block_size.is_power_of_two() || !(512..=1_048_576).contains(&block_size) {
            return Err(RecoveryError::InvalidStructure(
                "Ukuran blok HFS+ tidak valid".into(),
            ));
        }

        // Catalog File ForkData starts at byte offset 272 (0x110) inside HFSPlusVolumeHeader
        let cat_base = 272usize;
        let catalog_logical_size = u64::from_be_bytes(hdr[cat_base..cat_base + 8].try_into().unwrap());
        let mut catalog_extents = Vec::new();
        for i in 0..8 {
            let e_off = cat_base + 16 + i * 8;
            let start_block = u32::from_be_bytes(hdr[e_off..e_off + 4].try_into().unwrap());
            let block_count = u32::from_be_bytes(hdr[e_off + 4..e_off + 8].try_into().unwrap());
            if block_count > 0 {
                catalog_extents.push(HfsExtent {
                    start_block,
                    block_count,
                });
            }
        }

        Ok(Self {
            is_hfsx,
            version,
            block_size,
            total_blocks,
            file_count,
            folder_count,
            catalog_logical_size,
            catalog_extents,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfsPlusInternalEntry {
    pub public: RecoveredEntry,
    pub extents: Vec<HfsExtent>,
}

#[derive(Serialize, Deserialize)]
pub struct HfsPlusScanSession {
    pub header: HfsPlusVolumeHeader,
    pub entries: Vec<HfsPlusInternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub deleted_count: usize,
    pub active_count: usize,
}

pub fn scan_hfsplus<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<HfsPlusScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let mut hdr_buf = [0u8; 512];
    reader.read_exact_at(1024, &mut hdr_buf)?;
    let header = HfsPlusVolumeHeader::parse(&hdr_buf)?;

    // Read Catalog B-Tree into memory (cap at 64 MiB for safety)
    let cat_read_len = (header.catalog_logical_size as usize).min(64 * 1024 * 1024);
    let mut catalog_buf = Vec::with_capacity(cat_read_len);
    for ext in &header.catalog_extents {
        if catalog_buf.len() >= cat_read_len {
            break;
        }
        let ext_bytes = (ext.block_count as u64 * header.block_size) as usize;
        let want = ext_bytes.min(cat_read_len - catalog_buf.len());
        let mut chunk = vec![0u8; want];
        let n = reader
            .read_at(ext.start_block as u64 * header.block_size, &mut chunk)
            .unwrap_or(0);
        catalog_buf.extend_from_slice(&chunk[..n]);
    }

    if catalog_buf.len() < 128 {
        return Err(RecoveryError::InvalidStructure(
            "Catalog B-Tree HFS+ kosong atau tidak terbaca".into(),
        ));
    }

    // Node 0 is BTHeaderNode: BTNodeDescriptor (14 bytes) + BTHeaderRec
    let node_size = u16::from_be_bytes([catalog_buf[32], catalog_buf[33]]) as usize;
    let total_nodes = u32::from_be_bytes(catalog_buf[36..40].try_into().unwrap()) as usize;
    if node_size < 512 || !node_size.is_power_of_two() || node_size > 65536 {
        return Err(RecoveryError::InvalidStructure(format!(
            "Ukuran node B-Tree HFS+ tidak valid ({node_size})"
        )));
    }

    let max_nodes = total_nodes.min(catalog_buf.len() / node_size);
    on_progress(ScanProgress {
        phase: format!("Membaca Catalog B-Tree HFS+ ({max_nodes} node)..."),
        scanned_records: 0,
        total_records: max_nodes as u64,
        found_deleted: 0,
        found_active: 0,
        percent: 25.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    // Determine which leaf nodes are reachable from the active linked list (firstLeafNode -> fLink)
    let first_leaf = u32::from_be_bytes(catalog_buf[24..28].try_into().unwrap()) as usize;
    let mut active_leaves: HashSet<usize> = HashSet::new();
    let mut cur_leaf = first_leaf;
    while cur_leaf > 0 && cur_leaf < max_nodes && active_leaves.insert(cur_leaf) {
        let base = cur_leaf * node_size;
        cur_leaf = u32::from_be_bytes(catalog_buf[base..base + 4].try_into().unwrap()) as usize;
    }

    // Parse ALL leaf nodes (both active linked leaves AND unlinked orphan leaves -> recovered deleted records!)
    let mut folder_parents: HashMap<u32, (u32, String)> = HashMap::new();
    struct RawHfsFile {
        cnid: u32,
        parent_id: u32,
        name: String,
        size: u64,
        created_unix: Option<i64>,
        modified_unix: Option<i64>,
        extents: Vec<HfsExtent>,
        is_orphan_node: bool,
    }
    let mut raw_files: Vec<RawHfsFile> = Vec::new();

    for node_idx in 1..max_nodes {
        if node_idx % 256 == 0 {
            control.check()?;
        }
        let base = node_idx * node_size;
        let node = &catalog_buf[base..base + node_size];
        let kind = node[8]; // 0xFF = kBTLeafNode
        if kind != 0xFF {
            continue;
        }
        let num_records = u16::from_be_bytes([node[10], node[11]]) as usize;
        if num_records == 0 || num_records > 2048 {
            continue;
        }

        let is_orphan = !active_leaves.contains(&node_idx);

        for rec_i in 0..num_records {
            let off_pos = node_size.saturating_sub((rec_i + 1) * 2);
            if off_pos + 2 > node_size {
                break;
            }
            let rec_off = u16::from_be_bytes([node[off_pos], node[off_pos + 1]]) as usize;
            if rec_off < 14 || rec_off + 10 > node_size {
                continue;
            }
            let key_len = u16::from_be_bytes([node[rec_off], node[rec_off + 1]]) as usize;
            if key_len < 6 || rec_off + 2 + key_len + 4 > node_size {
                continue;
            }
            let parent_id = u32::from_be_bytes(node[rec_off + 2..rec_off + 6].try_into().unwrap());
            let name_chars = u16::from_be_bytes([node[rec_off + 6], node[rec_off + 7]]) as usize;
            if 6 + name_chars * 2 > key_len {
                continue;
            }
            let mut u16_chars = Vec::with_capacity(name_chars);
            for c in 0..name_chars {
                let p = rec_off + 8 + c * 2;
                u16_chars.push(u16::from_be_bytes([node[p], node[p + 1]]));
            }
            let name = String::from_utf16_lossy(&u16_chars);
            if name.is_empty() {
                continue;
            }

            // Record payload starts right after 2 + key_len (aligned to 2 bytes)
            let data_off = rec_off + 2 + key_len;
            if data_off + 88 > node_size {
                continue;
            }
            let rec_type = u16::from_be_bytes([node[data_off], node[data_off + 1]]);
            match rec_type {
                0x0001 => {
                    // kHFSPlusFolderRecord: folderID at +8
                    let folder_id =
                        u32::from_be_bytes(node[data_off + 8..data_off + 12].try_into().unwrap());
                    folder_parents
                        .entry(folder_id)
                        .or_insert_with(|| (parent_id, name));
                }
                0x0002 => {
                    // kHFSPlusFileRecord: fileID at +8, createDate at +12, contentModDate at +16, dataFork at +88
                    if data_off + 88 + 80 > node_size {
                        continue;
                    }
                    let file_id =
                        u32::from_be_bytes(node[data_off + 8..data_off + 12].try_into().unwrap());
                    let c_mac =
                        u32::from_be_bytes(node[data_off + 12..data_off + 16].try_into().unwrap())
                            as i64;
                    let m_mac =
                        u32::from_be_bytes(node[data_off + 16..data_off + 20].try_into().unwrap())
                            as i64;
                    let fork = data_off + 88;
                    let logical_size =
                        u64::from_be_bytes(node[fork..fork + 8].try_into().unwrap());
                    let mut extents = Vec::new();
                    for e in 0..8 {
                        let eo = fork + 16 + e * 8;
                        let sb = u32::from_be_bytes(node[eo..eo + 4].try_into().unwrap());
                        let bc = u32::from_be_bytes(node[eo + 4..eo + 8].try_into().unwrap());
                        if bc > 0 {
                            extents.push(HfsExtent {
                                start_block: sb,
                                block_count: bc,
                            });
                        }
                    }
                    if logical_size > 0 && !extents.is_empty() {
                        raw_files.push(RawHfsFile {
                            cnid: file_id,
                            parent_id,
                            name,
                            size: logical_size,
                            created_unix: if c_mac > MAC_EPOCH_OFFSET {
                                Some(c_mac - MAC_EPOCH_OFFSET)
                            } else {
                                None
                            },
                            modified_unix: if m_mac > MAC_EPOCH_OFFSET {
                                Some(m_mac - MAC_EPOCH_OFFSET)
                            } else {
                                None
                            },
                            extents,
                            is_orphan_node: is_orphan,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    let mut entries = Vec::with_capacity(raw_files.len());
    let mut entries_by_id = HashMap::new();
    let mut deleted_count = 0usize;
    let mut active_count = 0usize;

    for (idx, rf) in raw_files.into_iter().enumerate() {
        let id = (idx + 1) as u64;
        let mut path_parts = vec![rf.name.clone()];
        let mut cur = rf.parent_id;
        let mut seen = HashSet::new();
        while cur != 2 && cur != 1 && cur != 0 && seen.insert(cur) && path_parts.len() < 32 {
            if let Some((p, n)) = folder_parents.get(&cur) {
                path_parts.push(n.clone());
                cur = *p;
            } else {
                break;
            }
        }
        path_parts.reverse();
        let full_path = format!(r"\{}", path_parts.join(r"\"));
        let ext = rf
            .name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();

        let total_blocks: u64 = rf.extents.iter().map(|e| e.block_count as u64).sum();
        if rf.is_orphan_node {
            deleted_count += 1;
        } else {
            active_count += 1;
        }

        entries_by_id.insert(id, entries.len());
        entries.push(HfsPlusInternalEntry {
            public: RecoveredEntry {
                id,
                mft_record: rf.cnid as u64,
                name: rf.name,
                full_path,
                extension: ext.clone(),
                category: FileCategory::from_extension(&ext),
                size: rf.size,
                is_deleted: rf.is_orphan_node,
                is_directory: false,
                is_resident: false,
                created_unix: rf.created_unix,
                modified_unix: rf.modified_unix,
                recovery_chance: RecoveryChance::High,
                overwritten_clusters: 0,
                total_clusters: total_blocks,
                source_method: if rf.is_orphan_node {
                    "HFS+ Orphan Catalog Node".into()
                } else {
                    "HFS+ Catalog B-Tree".into()
                },
                is_system_noise: false,
                relevance_score: 0,
                integrity: IntegrityStatus::Unchecked,
                integrity_note: None,
            },
            extents: rf.extents,
        });
    }

    on_progress(ScanProgress {
        phase: "Pemindaian HFS+ selesai".into(),
        scanned_records: max_nodes as u64,
        total_records: max_nodes as u64,
        found_deleted: deleted_count as u64,
        found_active: active_count as u64,
        percent: 90.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    Ok(HfsPlusScanSession {
        header,
        entries,
        entries_by_id,
        deleted_count,
        active_count,
    })
}

impl HfsPlusScanSession {
    pub fn covered_start_offsets(&self) -> Vec<u64> {
        self.entries
            .iter()
            .filter_map(|e| {
                e.extents
                    .first()
                    .map(|ex| (ex.start_block as u64).saturating_mul(self.header.block_size))
            })
            .collect()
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
        let total = entry.public.size;
        if file_offset >= total || buf.is_empty() {
            return Ok(0);
        }

        let want = ((total - file_offset) as usize).min(buf.len());
        let bsize = self.header.block_size;
        let mut written = 0usize;
        let mut cur_pos = 0u64;

        for ext in &entry.extents {
            if written >= want {
                break;
            }
            let ext_len = (ext.block_count as u64).saturating_mul(bsize);
            let ext_end = cur_pos.saturating_add(ext_len);
            if file_offset + (written as u64) < ext_end {
                let target = file_offset + (written as u64);
                let in_off = target.saturating_sub(cur_pos);
                let avail = (ext_len - in_off).min((want - written) as u64) as usize;
                let disk_off = (ext.start_block as u64)
                    .saturating_mul(bsize)
                    .saturating_add(in_off);
                let n = reader.read_at(disk_off, &mut buf[written..written + avail])?;
                if n == 0 {
                    break;
                }
                written += n;
            }
            cur_pos = ext_end;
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
        let mut total_written = 0u64;
        let bsize = self.header.block_size;
        let mut buf = vec![0u8; 512 * 1024];

        for ext in &entry.extents {
            if remaining == 0 {
                break;
            }
            let mut left = ((ext.block_count as u64) * bsize).min(remaining);
            let mut disk_off = (ext.start_block as u64) * bsize;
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
                total_written += n as u64;
            }
        }
        Ok(total_written)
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
    fn hfsplus_recovers_file_from_orphan_catalog_leaf_exact_sha256() {
        let bsize = 4096usize;
        let mut img = vec![0u8; 32 * bsize];

        // Volume Header at offset 1024
        let vh = 1024usize;
        img[vh..vh + 2].copy_from_slice(b"H+");
        img[vh + 2..vh + 4].copy_from_slice(&4u16.to_be_bytes());
        img[vh + 40..vh + 44].copy_from_slice(&(bsize as u32).to_be_bytes());
        img[vh + 44..vh + 48].copy_from_slice(&32u32.to_be_bytes());
        // Catalog File at block 2, 3 blocks (12 KiB -> 3 nodes of 4096B: header node 0, active leaf 1, orphan deleted leaf 2)
        let cat_fork = vh + 272;
        img[cat_fork..cat_fork + 8].copy_from_slice(&((3 * bsize) as u64).to_be_bytes());
        img[cat_fork + 16..cat_fork + 20].copy_from_slice(&2u32.to_be_bytes()); // start block 2
        img[cat_fork + 20..cat_fork + 24].copy_from_slice(&3u32.to_be_bytes()); // 3 blocks

        // Node 0 (BTHeaderNode) at block 2: firstLeafNode = 1, nodeSize = 4096, totalNodes = 3
        let n0 = 2 * bsize;
        img[n0 + 8] = 1; // kBTHeaderNode
        img[n0 + 24..n0 + 28].copy_from_slice(&1u32.to_be_bytes()); // firstLeafNode = 1
        img[n0 + 32..n0 + 34].copy_from_slice(&(bsize as u16).to_be_bytes());
        img[n0 + 36..n0 + 40].copy_from_slice(&3u32.to_be_bytes());

        // Node 1 (Active Leaf) at block 3: fLink = 0 (unlinks node 2!), empty records
        let n1 = 3 * bsize;
        img[n1 + 8] = 0xFF; // leaf
        img[n1 + 10..n1 + 12].copy_from_slice(&0u16.to_be_bytes());

        // File payload at block 12 (5000 bytes = 2 blocks)
        let payload = b"macOS HFS+ recovered orphan catalog file payload!".repeat(100);
        img[12 * bsize..12 * bsize + payload.len()].copy_from_slice(&payload);

        // Node 2 (Orphan Deleted Leaf!) at block 4: contains deleted file "skripsi_mac.pdf"
        let n2 = 4 * bsize;
        img[n2 + 8] = 0xFF; // leaf
        img[n2 + 10..n2 + 12].copy_from_slice(&1u16.to_be_bytes()); // 1 record
        // Record 0 offset table at end of node
        let rec_off = 14usize;
        img[n2 + bsize - 2..n2 + bsize].copy_from_slice(&(rec_off as u16).to_be_bytes());

        let fname = "skripsi_mac.pdf";
        let utf16: Vec<u16> = fname.encode_utf16().collect();
        let key_len = 6 + utf16.len() * 2;
        img[n2 + rec_off..n2 + rec_off + 2].copy_from_slice(&(key_len as u16).to_be_bytes());
        img[n2 + rec_off + 2..n2 + rec_off + 6].copy_from_slice(&2u32.to_be_bytes()); // parent = root (2)
        img[n2 + rec_off + 6..n2 + rec_off + 8]
            .copy_from_slice(&(utf16.len() as u16).to_be_bytes());
        for (i, ch) in utf16.iter().enumerate() {
            let p = n2 + rec_off + 8 + i * 2;
            img[p..p + 2].copy_from_slice(&ch.to_be_bytes());
        }

        let data_off = n2 + rec_off + 2 + key_len;
        img[data_off..data_off + 2].copy_from_slice(&0x0002u16.to_be_bytes()); // FileRecord
        img[data_off + 8..data_off + 12].copy_from_slice(&50u32.to_be_bytes()); // CNID 50
        let fork = data_off + 88;
        img[fork..fork + 8].copy_from_slice(&(payload.len() as u64).to_be_bytes());
        img[fork + 16..fork + 20].copy_from_slice(&12u32.to_be_bytes()); // start block 12
        img[fork + 20..fork + 24].copy_from_slice(&2u32.to_be_bytes()); // 2 blocks

        let reader: Arc<dyn RawReader> = Arc::new(MemReader(img));
        let control = ScanControl::new();
        let session = scan_hfsplus(&reader, &control, |_| {}).expect("HFS+ scan failed");

        assert_eq!(session.deleted_count, 1);
        let hit = &session.entries[0];
        assert_eq!(hit.public.name, "skripsi_mac.pdf");
        assert!(hit.public.is_deleted);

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
