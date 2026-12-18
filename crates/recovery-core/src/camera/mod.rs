use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress};
use crate::validator::{is_all_zero, verify_entry_integrity};

/// A single logical piece of a reassembled camera video (either raw bytes from disk or patched metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CameraSegment {
    DiskSlice { offset: u64, len: u64 },
    InlineBytes(Vec<u8>),
}

impl CameraSegment {
    pub fn len(&self) -> u64 {
        match self {
            CameraSegment::DiskSlice { len, .. } => *len,
            CameraSegment::InlineBytes(b) => b.len() as u64,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraEntry {
    pub public: RecoveredEntry,
    pub segments: Vec<CameraSegment>,
    pub fragment_count: usize,
    pub camera_brand: String,
}

#[derive(Serialize, Deserialize)]
pub struct CameraScanSession {
    pub entries: Vec<CameraEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub scanned_bytes: u64,
    pub cluster_size_used: u64,
}

#[derive(Debug, Clone)]
struct FtypCandidate {
    offset: u64,
    brand: String,
    ext: String,
    /// Offset where `mdat` box begins (relative to disk start)
    mdat_box_offset: u64,
    /// Header size of `mdat` (8 or 16)
    mdat_hdr_len: u64,
    /// Declared total `mdat` box size (header + payload)
    mdat_box_size: u64,
    /// Optional contiguous `moov` already immediately following `mdat`
    contiguous_moov: Option<(u64, u64)>,
}

#[derive(Debug, Clone)]
struct MoovCandidate {
    offset: u64,
    size: u64,
    min_chunk_offset: Option<u64>,
    total_sample_bytes: u64,
    has_video_track: bool,
}

/// Scans a drive, SD card, or disk image using **Advanced Camera Recovery**:
/// 1. Discovers all MP4/MOV/M4V/3GP `ftyp+mdat` video headers and all standalone `moov` index atoms in parallel.
/// 2. Pairs split/non-contiguous `moov` atoms back to their `ftyp+mdat` video streams using `stco`/`co64` & `stsz` geometry.
/// 3. Skips interleaved foreign clusters (JPEG thumbnails, `.LRV` proxies, zero gaps, other files) inside fragmented `mdat` streams.
/// 4. Re-anchors `stco`/`co64` chunk offsets when needed and validates every reassembled video for playability.
pub fn scan_camera_recovery<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    cluster_size_hint: Option<u64>,
    mut on_progress: F,
) -> Result<CameraScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let total_size = reader.size();
    let cluster_size = detect_cluster_size(reader.as_ref(), cluster_size_hint);

    const CHUNK_SIZE: usize = 16 * 1024 * 1024;
    let mut chunk = vec![0u8; CHUNK_SIZE];
    let mut pos = 0u64;

    let mut ftyp_hits: Vec<FtypCandidate> = Vec::new();
    let mut moov_hits: Vec<MoovCandidate> = Vec::new();
    let mut foreign_offsets: HashSet<u64> = HashSet::new();

    // PHASE 1: Parallel sector scan for `ftyp`, `moov`, and interleaved foreign cluster headers
    while pos < total_size {
        control.check()?;
        let to_read = (total_size - pos).min(CHUNK_SIZE as u64) as usize;
        let read_n = reader.read_at(pos, &mut chunk[..to_read])?;
        if read_n < 16 {
            break;
        }

        let sec_count = read_n / 512;
        #[derive(Clone, Copy)]
        enum HitKind {
            Ftyp,
            Moov,
            Foreign,
        }

        let local_hits: Vec<(usize, HitKind)> = (0..sec_count)
            .into_par_iter()
            .filter_map(|s| {
                let off = s * 512;
                let b = &chunk[off..off + 512];
                // Check ISO BMFF `ftyp`
                if &b[4..8] == b"ftyp" {
                    let sz = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                    if (16..=256).contains(&sz) && is_camera_video_brand(&b[8..12]) {
                        return Some((off, HitKind::Ftyp));
                    }
                }
                // Check `moov` atom anywhere within this 512-byte sector (real camera MP4/MOV files place `moov`
                // directly after the final `mdat` byte, which is almost never 512-byte sector aligned!).
                if let Some(mrel) = b.windows(4).position(|w| w == b"moov") {
                    if mrel >= 4 && off + mrel - 4 + 16 <= read_n {
                        let moov_start = off + mrel - 4;
                        let sz = u32::from_be_bytes([
                            chunk[moov_start],
                            chunk[moov_start + 1],
                            chunk[moov_start + 2],
                            chunk[moov_start + 3],
                        ]) as u64;
                        if (64..=32 * 1024 * 1024).contains(&sz) {
                            let probe_end = (moov_start + 512.min(sz as usize)).min(read_n);
                            let probe = &chunk[moov_start + 8..probe_end];
                            if probe.windows(4).any(|w| {
                                matches!(w, b"mvhd" | b"trak" | b"udta" | b"mvex" | b"meta" | b"cmov")
                            }) {
                                return Some((moov_start, HitKind::Moov));
                            }
                        }
                    }
                }
                // Record interleaved non-video media headers (JPEG thumbnails, PDFs, ZIPs)
                if b.starts_with(&[0xFF, 0xD8, 0xFF])
                    || b.starts_with(b"%PDF-")
                    || b.starts_with(b"PK\x03\x04")
                    || b.starts_with(&[0x89, 0x50, 0x4E, 0x47])
                {
                    return Some((off, HitKind::Foreign));
                }
                None
            })
            .collect();

        for (local_off, kind) in local_hits {
            control.check()?;
            let abs_off = pos + local_off as u64;
            match kind {
                HitKind::Ftyp => {
                    if let Some(cand) = inspect_ftyp_candidate(reader.as_ref(), abs_off, total_size)
                    {
                        ftyp_hits.push(cand);
                    }
                }
                HitKind::Moov => {
                    if let Some(mc) = inspect_moov_candidate(reader.as_ref(), abs_off, total_size) {
                        moov_hits.push(mc);
                    }
                }
                HitKind::Foreign => {
                    foreign_offsets.insert(abs_off);
                }
            }
        }

        pos = pos.saturating_add(read_n as u64);
        let pct = if total_size > 0 {
            ((pos as f64 / total_size as f64) * 70.0).min(70.0) as f32
        } else {
            70.0
        };
        on_progress(ScanProgress {
            phase: format!(
                "Kamera Recovery: memindai atom video ({} header, {} moov ditemukan)...",
                ftyp_hits.len(),
                moov_hits.len()
            ),
            scanned_records: pos / 512,
            total_records: total_size / 512,
            found_deleted: ftyp_hits.len() as u64,
            found_active: 0,
            percent: pct,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        });
    }

    // Build set of all known header/moov boundaries so mdat reassembly never swallows another video's header/moov!
    let mut reserved_starts: HashSet<u64> = foreign_offsets;
    for f in &ftyp_hits {
        reserved_starts.insert(f.offset);
    }
    for m in &moov_hits {
        reserved_starts.insert(m.offset);
    }

    on_progress(ScanProgress {
        phase: format!(
            "Merangkai fragmen video kamera ({} kandidat)...",
            ftyp_hits.len()
        ),
        scanned_records: total_size / 512,
        total_records: total_size / 512,
        found_deleted: 0,
        found_active: 0,
        percent: 78.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    // PHASE 2: Reassemble each video (contiguous OR fragmented mdat + paired orphan moov)
    let mut entries: Vec<CameraEntry> = Vec::new();
    let mut entries_by_id: HashMap<u64, usize> = HashMap::new();
    let mut used_moov_offsets: HashSet<u64> = HashSet::new();
    let mut next_id = 1u64;

    // First pass: register videos whose moov is already contiguous after mdat
    let mut unresolved_ftyp: Vec<usize> = Vec::new();
    for (idx, f) in ftyp_hits.iter().enumerate() {
        control.check()?;
        if let Some((moov_off, moov_sz)) = f.contiguous_moov {
            // Check whether mdat between ftyp and moov is completely clean (no interleaved foreign headers)
            let mdat_end = f.mdat_box_offset + f.mdat_box_size;
            let has_interleaved_foreign = has_foreign_inside(
                f.mdat_box_offset + f.mdat_hdr_len,
                mdat_end,
                cluster_size,
                &reserved_starts,
            );
            if !has_interleaved_foreign && moov_off == mdat_end {
                let total_len = (moov_off + moov_sz) - f.offset;
                let segs = vec![CameraSegment::DiskSlice {
                    offset: f.offset,
                    len: total_len,
                }];
                if let Some(entry) =
                    finalize_camera_entry(reader.as_ref(), next_id, f, segs, 1, false)
                {
                    used_moov_offsets.insert(moov_off);
                    entries_by_id.insert(next_id, entries.len());
                    entries.push(entry);
                    next_id += 1;
                    continue;
                }
            }
        }
        unresolved_ftyp.push(idx);
    }

    // Second pass: fragmented mdat reconstruction & orphan moov pairing!
    for f_idx in unresolved_ftyp {
        control.check()?;
        let f = &ftyp_hits[f_idx];

        // 1. Collect mdat segments, skipping interleaved foreign clusters (JPEG, other ftyp, orphan moov, zero holes)
        let pre_mdat_len = f.mdat_box_offset.saturating_sub(f.offset);
        let prefix_len = pre_mdat_len + f.mdat_hdr_len;
        let expected_mdat_payload = f.mdat_box_size.saturating_sub(f.mdat_hdr_len);
        if expected_mdat_payload == 0 || expected_mdat_payload > 4 * 1024 * 1024 * 1024 {
            continue;
        }

        let (mdat_segs, mdat_collected, last_disk_pos, frag_count) = collect_fragmented_mdat(
            reader.as_ref(),
            f.offset,
            prefix_len,
            expected_mdat_payload,
            cluster_size,
            total_size,
            &reserved_starts,
        );

        if mdat_collected < 64 {
            continue;
        }

        // 2. Find the matching `moov` atom:
        //    First probe directly at `last_disk_pos` (handles non-sector-aligned `moov` immediately after
        //    fragmented `mdat`), then fall back to best orphan `moov` candidate from Phase 1!
        let direct_moov = if !used_moov_offsets.contains(&last_disk_pos) {
            inspect_moov_candidate(reader.as_ref(), last_disk_pos, total_size)
        } else {
            None
        };
        let chosen_moov = direct_moov.or_else(|| {
            find_best_moov_for_ftyp(
                f,
                last_disk_pos,
                prefix_len,
                mdat_collected,
                &moov_hits,
                &used_moov_offsets,
            )
            .cloned()
        });

        let Some(mc) = chosen_moov else {
            continue;
        };

        // Read the moov bytes so we can re-anchor stco/co64 if mdat_offset shifted
        let mut moov_bytes = vec![0u8; mc.size as usize];
        if reader.read_at(mc.offset, &mut moov_bytes).unwrap_or(0) < mc.size as usize {
            continue;
        }

        // Compute logical mdat start in the reassembled file
        let logical_mdat_data_start = prefix_len;
        if let Some(min_chunk) = mc.min_chunk_offset {
            // Standard camera files put the first chunk at or shortly after `logical_mdat_data_start`.
            // If `min_chunk` points to an old offset before `ftyp` or far outside our reassembled `mdat`,
            // compute the shift delta and patch every `stco`/`co64` entry cleanly!
            let expected_first_range_end = logical_mdat_data_start + mdat_collected;
            if min_chunk < logical_mdat_data_start || min_chunk >= expected_first_range_end {
                let delta = (logical_mdat_data_start as i64) - (min_chunk as i64);
                patch_moov_chunk_offsets(&mut moov_bytes, delta);
            }
        }

        let mut all_segs = mdat_segs;
        // If we collected fewer bytes than declared mdat header size, patch the mdat box header inline!
        if mdat_collected != expected_mdat_payload {
            let mut patched_prefix = vec![0u8; prefix_len as usize];
            if reader.read_at(f.offset, &mut patched_prefix).unwrap_or(0) == prefix_len as usize {
                let new_mdat_box_size = f.mdat_hdr_len + mdat_collected;
                let hdr_pos = pre_mdat_len as usize;
                if f.mdat_hdr_len == 8 && new_mdat_box_size <= u32::MAX as u64 {
                    patched_prefix[hdr_pos..hdr_pos + 4]
                        .copy_from_slice(&(new_mdat_box_size as u32).to_be_bytes());
                } else if f.mdat_hdr_len == 16 {
                    patched_prefix[hdr_pos..hdr_pos + 4].copy_from_slice(&1u32.to_be_bytes());
                    patched_prefix[hdr_pos + 8..hdr_pos + 16]
                        .copy_from_slice(&new_mdat_box_size.to_be_bytes());
                }
                if let Some(first) = all_segs.first_mut() {
                    if let CameraSegment::DiskSlice { offset, len } = *first {
                        if len > prefix_len {
                            *first = CameraSegment::DiskSlice {
                                offset: offset + prefix_len,
                                len: len - prefix_len,
                            };
                            all_segs.insert(0, CameraSegment::InlineBytes(patched_prefix));
                        } else {
                            *first = CameraSegment::InlineBytes(patched_prefix);
                        }
                    }
                }
            }
        }

        all_segs.push(CameraSegment::InlineBytes(moov_bytes));

        let total_frags = frag_count + 1; // +1 for non-contiguous moov
        if let Some(entry) = finalize_camera_entry(
            reader.as_ref(),
            next_id,
            f,
            all_segs,
            total_frags,
            true,
        ) {
            used_moov_offsets.insert(mc.offset);
            entries_by_id.insert(next_id, entries.len());
            entries.push(entry);
            next_id += 1;
        }
    }

    on_progress(ScanProgress {
        phase: format!(
            "Advanced Camera Recovery selesai ({} video terkonstruksi)",
            entries.len()
        ),
        scanned_records: total_size / 512,
        total_records: total_size / 512,
        found_deleted: entries.len() as u64,
        found_active: 0,
        percent: 100.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    Ok(CameraScanSession {
        entries,
        entries_by_id,
        scanned_bytes: total_size,
        cluster_size_used: cluster_size,
    })
}

fn finalize_camera_entry(
    reader: &dyn RawReader,
    id: u64,
    ftyp: &FtypCandidate,
    segments: Vec<CameraSegment>,
    fragment_count: usize,
    was_reassembled: bool,
) -> Option<CameraEntry> {
    let total_size: u64 = segments.iter().map(|s| s.len()).sum();
    if total_size < 128 {
        return None;
    }

    let (integrity, integrity_note) =
        verify_entry_integrity(total_size, &ftyp.ext, |off, buf| {
            read_segments_at(reader, &segments, total_size, off, buf)
        });

    if matches!(integrity, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted) {
        return None;
    }

    let name = format!(
        "CAM_{:04}_{}_{}.{}",
        id,
        ftyp.brand.trim().replace(' ', "_"),
        if was_reassembled { "reassembled" } else { "intact" },
        ftyp.ext
    );
    let full_path = format!(r"\CameraRecovery\{name}");

    let note = if was_reassembled {
        Some(format!(
            "Video kamera terfragmentasi berhasil dirangkai ulang ({fragment_count} fragmen, ftyp + mdat + moov terverifikasi)"
        ))
    } else {
        integrity_note
    };

    Some(CameraEntry {
        public: RecoveredEntry {
            id,
            mft_record: ftyp.offset,
            name,
            full_path,
            extension: ftyp.ext.clone(),
            category: FileCategory::Videos,
            size: total_size,
            is_deleted: true,
            is_directory: false,
            is_resident: false,
            created_unix: None,
            modified_unix: None,
            recovery_chance: RecoveryChance::High,
            overwritten_clusters: 0,
            total_clusters: fragment_count as u64,
            source_method: if was_reassembled {
                format!("Camera Recovery ({fragment_count} fragmen)")
            } else {
                "Camera Recovery (Kontigu)".into()
            },
            is_system_noise: false,
            relevance_score: 0,
            integrity,
            integrity_note: note,
        },
        segments,
        fragment_count,
        camera_brand: ftyp.brand.clone(),
    })
}

fn detect_cluster_size(reader: &dyn RawReader, hint: Option<u64>) -> u64 {
    if let Some(h) = hint {
        if h.is_power_of_two() && (512..=1_048_576).contains(&h) {
            return h;
        }
    }
    let mut boot = [0u8; 512];
    if reader.read_at(0, &mut boot).unwrap_or(0) == 512 {
        if let Ok(bpb) = crate::fs::exfat::ExFatBootSector::parse(&boot) {
            return bpb.cluster_size;
        }
        if let Ok(bpb) = crate::fs::fat32::Fat32BootSector::parse(&boot) {
            return bpb.cluster_size;
        }
        if let Ok(bpb) = crate::fs::ntfs::bpb::NtfsBootSector::parse(&boot) {
            return bpb.cluster_size;
        }
    }
    4096
}

fn is_camera_video_brand(b: &[u8]) -> bool {
    matches!(
        b,
        b"isom"
            | b"iso2"
            | b"mp41"
            | b"mp42"
            | b"avc1"
            | b"qt  "
            | b"M4V "
            | b"3gp4"
            | b"3gp5"
            | b"3gp6"
            | b"XAVC"
            | b"MSNV"
            | b"CAEP"
            | b"pana"
            | b"mp71"
    )
}

fn inspect_ftyp_candidate(
    reader: &dyn RawReader,
    offset: u64,
    total_size: u64,
) -> Option<FtypCandidate> {
    let mut hdr = [0u8; 64];
    if reader.read_at(offset, &mut hdr).unwrap_or(0) < 24 {
        return None;
    }
    let ftyp_len = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
    if !(16..=256).contains(&ftyp_len) || &hdr[4..8] != b"ftyp" {
        return None;
    }
    let brand_bytes = &hdr[8..12];
    let brand = String::from_utf8_lossy(brand_bytes).to_string();
    let ext = if brand_bytes == b"qt  " {
        "mov".to_string()
    } else if brand_bytes == b"M4V " {
        "m4v".to_string()
    } else if brand_bytes.starts_with(b"3gp") {
        "3gp".to_string()
    } else {
        "mp4".to_string()
    };

    // Walk top-level boxes immediately after `ftyp` until we find `mdat` (skipping `free`/`wide`/`skip`/`uuid`/`moov`)
    let mut pos = offset + ftyp_len;
    let mut box_hdr = [0u8; 16];
    let mut mdat_box_offset = None;
    let mut mdat_hdr_len = 8u64;
    let mut mdat_box_size = 0u64;
    let mut pre_moov: Option<(u64, u64)> = None;

    for _ in 0..16 {
        if pos + 8 > total_size {
            break;
        }
        if reader.read_at(pos, &mut box_hdr[..8]).unwrap_or(0) < 8 {
            break;
        }
        let sz32 = u32::from_be_bytes(box_hdr[0..4].try_into().unwrap()) as u64;
        let tag: [u8; 4] = box_hdr[4..8].try_into().unwrap();
        if !tag.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            break;
        }
        let (bsz, hlen) = if sz32 == 1 {
            if reader.read_at(pos, &mut box_hdr).unwrap_or(0) < 16 {
                break;
            }
            (u64::from_be_bytes(box_hdr[8..16].try_into().unwrap()), 16u64)
        } else {
            (sz32, 8u64)
        };
        if bsz < hlen {
            break;
        }
        match &tag {
            b"mdat" => {
                mdat_box_offset = Some(pos);
                mdat_hdr_len = hlen;
                mdat_box_size = bsz;
                break;
            }
            b"moov" => {
                pre_moov = Some((pos, bsz));
                pos = pos.saturating_add(bsz);
            }
            b"free" | b"wide" | b"skip" | b"uuid" | b"junk" | b"pnot" => {
                pos = pos.saturating_add(bsz);
            }
            _ => break,
        }
    }

    let mdat_off = mdat_box_offset?;
    if mdat_box_size <= mdat_hdr_len {
        return None;
    }

    // Check if there is a contiguous `moov` immediately after `mdat`
    let mut contiguous_moov = pre_moov;
    if contiguous_moov.is_none() {
        let after_mdat = mdat_off.saturating_add(mdat_box_size);
        if after_mdat + 16 <= total_size
            && reader.read_at(after_mdat, &mut box_hdr[..8]).unwrap_or(0) == 8
        {
            let msz = u32::from_be_bytes(box_hdr[0..4].try_into().unwrap()) as u64;
            if &box_hdr[4..8] == b"moov" && (64..=32 * 1024 * 1024).contains(&msz) {
                contiguous_moov = Some((after_mdat, msz));
            }
        }
    }

    Some(FtypCandidate {
        offset,
        brand,
        ext,
        mdat_box_offset: mdat_off,
        mdat_hdr_len,
        mdat_box_size,
        contiguous_moov,
    })
}

fn inspect_moov_candidate(
    reader: &dyn RawReader,
    offset: u64,
    total_size: u64,
) -> Option<MoovCandidate> {
    let mut hdr = [0u8; 8];
    if reader.read_at(offset, &mut hdr).unwrap_or(0) < 8 {
        return None;
    }
    let size = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
    if &hdr[4..8] != b"moov" || size < 64 || size > 32 * 1024 * 1024 || offset + size > total_size {
        return None;
    }

    let mut data = vec![0u8; size as usize];
    if reader.read_at(offset, &mut data).unwrap_or(0) < size as usize {
        return None;
    }

    let mut has_mvhd = false;
    let mut has_video_track = false;
    let mut min_chunk: Option<u64> = None;
    let mut total_sample_bytes = 0u64;

    walk_moov_atoms(&data[8..], &mut |tag, payload| match tag {
        b"mvhd" => has_mvhd = true,
        b"vmhd" => has_video_track = true,
        b"stco" => {
            if payload.len() >= 8 {
                let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
                let max_n = count.min((payload.len() - 8) / 4);
                for i in 0..max_n {
                    let o = u32::from_be_bytes(payload[8 + i * 4..12 + i * 4].try_into().unwrap())
                        as u64;
                    min_chunk = Some(min_chunk.map(|m| m.min(o)).unwrap_or(o));
                }
            }
        }
        b"co64" => {
            if payload.len() >= 8 {
                let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
                let max_n = count.min((payload.len() - 8) / 8);
                for i in 0..max_n {
                    let o = u64::from_be_bytes(payload[8 + i * 8..16 + i * 8].try_into().unwrap());
                    min_chunk = Some(min_chunk.map(|m| m.min(o)).unwrap_or(o));
                }
            }
        }
        b"stsz" => {
            if payload.len() >= 12 {
                let uniform = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as u64;
                let count = u32::from_be_bytes(payload[8..12].try_into().unwrap()) as u64;
                if uniform > 0 {
                    total_sample_bytes = total_sample_bytes.saturating_add(uniform * count);
                } else {
                    let max_n = (count as usize).min((payload.len() - 12) / 4);
                    for i in 0..max_n {
                        let s = u32::from_be_bytes(
                            payload[12 + i * 4..16 + i * 4].try_into().unwrap(),
                        ) as u64;
                        total_sample_bytes = total_sample_bytes.saturating_add(s);
                    }
                }
            }
        }
        _ => {}
    });

    if !has_mvhd {
        return None;
    }

    Some(MoovCandidate {
        offset,
        size,
        min_chunk_offset: min_chunk,
        total_sample_bytes,
        has_video_track,
    })
}

fn walk_moov_atoms<F>(buf: &[u8], visit: &mut F)
where
    F: FnMut(&[u8; 4], &[u8]),
{
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
        let tag: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
        if sz < 8 || pos + sz > buf.len() {
            break;
        }
        let payload = &buf[pos + 8..pos + sz];
        visit(&tag, payload);
        if matches!(
            &tag,
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"dinf" | b"udta"
        ) {
            walk_moov_atoms(payload, visit);
        }
        pos += sz;
    }
}

/// Adjusts every `stco` / `co64` chunk offset inside a `moov` atom buffer by `delta` bytes.
pub fn patch_moov_chunk_offsets(moov_buf: &mut [u8], delta: i64) {
    if delta == 0 || moov_buf.len() < 16 {
        return;
    }
    patch_moov_atoms_recursive(&mut moov_buf[8..], delta);
}

fn patch_moov_atoms_recursive(buf: &mut [u8], delta: i64) {
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
        let tag: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
        if sz < 8 || pos + sz > buf.len() {
            break;
        }
        let payload = &mut buf[pos + 8..pos + sz];
        match &tag {
            b"stco" if payload.len() >= 8 => {
                let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
                let max_n = count.min((payload.len() - 8) / 4);
                for i in 0..max_n {
                    let off = 8 + i * 4;
                    let old =
                        u32::from_be_bytes(payload[off..off + 4].try_into().unwrap()) as i64;
                    let updated = (old + delta).clamp(0, u32::MAX as i64) as u32;
                    payload[off..off + 4].copy_from_slice(&updated.to_be_bytes());
                }
            }
            b"co64" if payload.len() >= 8 => {
                let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
                let max_n = count.min((payload.len() - 8) / 8);
                for i in 0..max_n {
                    let off = 8 + i * 8;
                    let old =
                        u64::from_be_bytes(payload[off..off + 8].try_into().unwrap()) as i128;
                    let updated = (old + delta as i128).max(0) as u64;
                    payload[off..off + 8].copy_from_slice(&updated.to_be_bytes());
                }
            }
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"dinf" | b"udta" => {
                patch_moov_atoms_recursive(payload, delta);
            }
            _ => {}
        }
        pos += sz;
    }
}

fn has_foreign_inside(
    start: u64,
    end: u64,
    cluster_size: u64,
    reserved: &HashSet<u64>,
) -> bool {
    let mut cur = ((start + cluster_size - 1) / cluster_size) * cluster_size;
    while cur < end {
        if reserved.contains(&cur) {
            return true;
        }
        cur = cur.saturating_add(cluster_size);
    }
    false
}

/// Walks forward cluster-by-cluster from `ftyp_offset`, gathering `prefix_len + expected_mdat_payload`
/// while intelligently skipping interleaved foreign clusters (JPEG thumbnails, `.LRV` proxy files,
/// standalone `moov` blocks, or empty zeroed clusters in the middle of the stream).
fn collect_fragmented_mdat(
    reader: &dyn RawReader,
    ftyp_offset: u64,
    prefix_len: u64,
    expected_mdat_payload: u64,
    cluster_size: u64,
    total_size: u64,
    reserved_starts: &HashSet<u64>,
) -> (Vec<CameraSegment>, u64, u64, usize) {
    let total_wanted = prefix_len + expected_mdat_payload;
    let first_cluster_end = ((ftyp_offset / cluster_size) + 1) * cluster_size;
    let first_take = (first_cluster_end - ftyp_offset).min(total_wanted).min(total_size - ftyp_offset);

    let mut segs: Vec<CameraSegment> = vec![CameraSegment::DiskSlice {
        offset: ftyp_offset,
        len: first_take,
    }];
    let mut collected_total = first_take;
    let mut cur_pos = ftyp_offset + first_take;
    let mut skipped_clusters = 0usize;
    let mut fragment_count = 1usize;
    let max_skip_clusters = 512usize;
    let mut probe = [0u8; 512];

    while collected_total < total_wanted && cur_pos < total_size && skipped_clusters < max_skip_clusters
    {
        let remaining = total_wanted - collected_total;
        let step = remaining.min(cluster_size).min(total_size - cur_pos);
        if step == 0 {
            break;
        }

        // Check if this cluster starts with a foreign file signature, another video header, moov, or all zeros
        let is_reserved = reserved_starts.contains(&cur_pos);
        let probe_len = (step as usize).min(512);
        let n = reader.read_at(cur_pos, &mut probe[..probe_len]).unwrap_or(0);
        let is_foreign_magic = n >= 12
            && (probe.starts_with(&[0xFF, 0xD8, 0xFF])
                || probe.starts_with(b"%PDF-")
                || probe.starts_with(b"PK\x03\x04")
                || probe.starts_with(&[0x89, 0x50, 0x4E, 0x47])
                || &probe[4..8] == b"ftyp"
                || &probe[4..8] == b"moov");
        let is_zero_hole = n >= 64 && is_all_zero(&probe[..n]);

        if is_reserved || is_foreign_magic || is_zero_hole {
            // Skip this entire interleaved cluster (if it's a known multi-cluster box like moov/JPEG, skip 1 cluster at a time)
            skipped_clusters += 1;
            cur_pos = cur_pos.saturating_add(cluster_size);
            continue;
        }

        // Merge with previous DiskSlice if contiguous, otherwise start a new fragment
        let merged = if let Some(CameraSegment::DiskSlice { offset, len }) = segs.last_mut() {
            if *offset + *len == cur_pos {
                *len += step;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !merged {
            segs.push(CameraSegment::DiskSlice {
                offset: cur_pos,
                len: step,
            });
            fragment_count += 1;
        }

        collected_total += step;
        cur_pos += step;
    }

    let mdat_collected = collected_total.saturating_sub(prefix_len);
    (segs, mdat_collected, cur_pos, fragment_count)
}

fn find_best_moov_for_ftyp<'a>(
    ftyp: &FtypCandidate,
    last_disk_pos: u64,
    prefix_len: u64,
    mdat_collected: u64,
    moov_hits: &'a [MoovCandidate],
    used_moovs: &HashSet<u64>,
) -> Option<&'a MoovCandidate> {
    let mut best: Option<(&'a MoovCandidate, i64)> = None;

    for m in moov_hits {
        if used_moovs.contains(&m.offset) {
            continue;
        }
        let mut score: i64 = 0;

        // Strong match: moov lies right at or near the end of the collected mdat fragments
        let dist = (m.offset as i128 - last_disk_pos as i128).abs();
        if dist == 0 {
            score += 500;
        } else if dist <= 64 * 1024 * 1024 {
            score += 150;
        }

        // Strong structural match: moov's `stco`/`co64` chunk offsets fit right inside `ftyp + mdat`
        if let Some(min_c) = m.min_chunk_offset {
            if min_c >= prefix_len && min_c < prefix_len + mdat_collected {
                score += 400;
            }
        }

        // Strong sample-size match: sum of stsz sample sizes matches our mdat payload size
        if m.total_sample_bytes > 0 {
            if m.total_sample_bytes <= mdat_collected {
                let ratio = (m.total_sample_bytes as f64) / (mdat_collected as f64);
                if ratio >= 0.70 {
                    score += 400;
                } else if ratio >= 0.30 {
                    score += 150;
                }
            } else if m.total_sample_bytes > mdat_collected * 2 {
                score -= 300;
            }
        }

        if m.has_video_track {
            score += 50;
        }
        // Prefer moov appearing after ftyp
        if m.offset > ftyp.offset {
            score += 100;
        }

        if score > 200 {
            if best.map(|(_, bs)| score > bs).unwrap_or(true) {
                best = Some((m, score));
            }
        }
    }

    best.map(|(m, _)| m)
}

fn read_segments_at(
    reader: &dyn RawReader,
    segments: &[CameraSegment],
    total_size: u64,
    file_offset: u64,
    buf: &mut [u8],
) -> Result<usize> {
    if file_offset >= total_size || buf.is_empty() {
        return Ok(0);
    }
    let want = ((total_size - file_offset) as usize).min(buf.len());
    let mut written = 0usize;
    let mut seg_start = 0u64;

    for seg in segments {
        if written >= want {
            break;
        }
        let seg_len = seg.len();
        let seg_end = seg_start + seg_len;
        let target = file_offset + written as u64;
        if target < seg_end {
            let in_off = target - seg_start;
            let avail = (seg_len - in_off).min((want - written) as u64) as usize;
            match seg {
                CameraSegment::DiskSlice { offset, .. } => {
                    let n = reader.read_at(offset + in_off, &mut buf[written..written + avail])?;
                    if n == 0 {
                        break;
                    }
                    written += n;
                }
                CameraSegment::InlineBytes(bytes) => {
                    let start = in_off as usize;
                    let end = (start + avail).min(bytes.len());
                    let cnt = end - start;
                    buf[written..written + cnt].copy_from_slice(&bytes[start..end]);
                    written += cnt;
                }
            }
        }
        seg_start = seg_end;
    }

    Ok(written)
}

impl CameraScanSession {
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
        read_segments_at(reader, &entry.segments, entry.public.size, file_offset, buf)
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
        let mut total_written = 0u64;
        let mut buf = vec![0u8; 512 * 1024];

        for seg in &entry.segments {
            match seg {
                CameraSegment::DiskSlice { offset, len } => {
                    let mut cur = *offset;
                    let mut left = *len;
                    while left > 0 {
                        let step = (left as usize).min(buf.len());
                        let n = reader.read_at(cur, &mut buf[..step])?;
                        if n == 0 {
                            break;
                        }
                        writer.write_all(&buf[..n])?;
                        cur += n as u64;
                        left -= n as u64;
                        total_written += n as u64;
                    }
                }
                CameraSegment::InlineBytes(bytes) => {
                    writer.write_all(bytes)?;
                    total_written += bytes.len() as u64;
                }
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

    fn make_box(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn camera_recovery_reassembles_fragmented_interleaved_mp4_exact_sha256() {
        // Build a real canonical MP4 (ftyp + 8192-byte mdat + moov with stco & stsz)
        let ftyp = make_box(b"ftyp", b"mp42\0\0\0\0mp42isomavc1");
        let mdat_payload: Vec<u8> = (0..8192).map(|i| ((i * 41 + 19) & 0xFF) as u8).collect();
        let mdat = make_box(b"mdat", &mdat_payload);

        // stco points to first chunk inside mdat data (`ftyp.len() + 8`)
        let first_chunk_off = (ftyp.len() + 8) as u32;
        let mut stco_pay = vec![0u8; 12];
        stco_pay[4..8].copy_from_slice(&1u32.to_be_bytes());
        stco_pay[8..12].copy_from_slice(&first_chunk_off.to_be_bytes());
        let stco = make_box(b"stco", &stco_pay);

        let mut stsz_pay = vec![0u8; 16];
        stsz_pay[8..12].copy_from_slice(&1u32.to_be_bytes());
        stsz_pay[12..16].copy_from_slice(&(mdat_payload.len() as u32).to_be_bytes());
        let stsz = make_box(b"stsz", &stsz_pay);

        let stbl = make_box(b"stbl", &[stsz, stco].concat());
        let vmhd = make_box(b"vmhd", &[0u8; 12]);
        let minf = make_box(b"minf", &[vmhd, stbl].concat());
        let mdia = make_box(b"mdia", &minf);
        let trak = make_box(b"trak", &mdia);
        let mvhd = make_box(b"mvhd", &[0x01; 96]);
        let moov = make_box(b"moov", &[mvhd, trak].concat());

        let mut original_mp4 = Vec::new();
        original_mp4.extend_from_slice(&ftyp);
        original_mp4.extend_from_slice(&mdat);
        original_mp4.extend_from_slice(&moov);

        // Now FRAGMENT the MP4 across an SD card image (4096-byte clusters):
        // - Cluster 2 (offset 8192): first 4096 bytes of ftyp+mdat
        // - Cluster 3 (offset 12288): INTERLEAVED JPEG thumbnail! (breaks normal linear carvers!)
        // - Cluster 4 (offset 16384): next 4096 bytes of mdat
        // - Cluster 5 (offset 20480): remaining bytes of mdat
        // - Cluster 6..9: zero gap
        // - Cluster 10 (offset 40960): ORPHAN `moov` atom far away!
        let csize = 4096usize;
        let mut sd_img = vec![0u8; 32 * csize];

        let head_and_mdat = [ftyp.as_slice(), mdat.as_slice()].concat();
        sd_img[2 * csize..2 * csize + csize].copy_from_slice(&head_and_mdat[..csize]);

        // Foreign JPEG thumbnail interleaved right in the middle at cluster 3!
        sd_img[3 * csize..3 * csize + 4].copy_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0]);
        sd_img[3 * csize + 4..3 * csize + 64].fill(0x99);
        sd_img[3 * csize + 64..3 * csize + 66].copy_from_slice(&[0xFF, 0xD9]);

        // Rest of mdat at cluster 4 and cluster 5
        let rem = &head_and_mdat[csize..];
        let take4 = rem.len().min(csize);
        sd_img[4 * csize..4 * csize + take4].copy_from_slice(&rem[..take4]);
        if rem.len() > csize {
            sd_img[5 * csize..5 * csize + (rem.len() - csize)].copy_from_slice(&rem[csize..]);
        }

        // Detached orphan moov at cluster 10
        sd_img[10 * csize..10 * csize + moov.len()].copy_from_slice(&moov);

        let reader: Arc<dyn RawReader> = Arc::new(MemReader(sd_img));
        let control = ScanControl::new();
        let session = scan_camera_recovery(&reader, &control, Some(csize as u64), |_| {})
            .expect("Camera recovery failed");

        assert_eq!(session.entries.len(), 1);
        let hit = &session.entries[0];
        assert_eq!(hit.public.integrity, IntegrityStatus::Verified);
        assert!(hit.fragment_count >= 2);

        let mut recovered = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), hit.public.id, &mut recovered)
            .unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&recovered)),
            hex::encode(Sha256::digest(&original_mp4))
        );
    }
}
