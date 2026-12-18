pub mod extended;
pub mod metadata;

pub use extended::SUPPORTED_CARVE_FORMAT_COUNT;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::io::RawReader;
use crate::types::{
    FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance, ScanProgress,
};
use crate::validator::is_all_zero;

/// Compact 1-bit-per-cluster allocation map extracted from a live filesystem (`NTFS $Bitmap`,
/// `FAT32 FAT`, `exFAT Allocation Bitmap`, or `ext4` block bitmaps).
///
/// Bit `1` = currently allocated by a live/active OS or user file (SKIP during Deep Carving so
/// active Windows DLLs, EXEs, browser caches, and game assets are NEVER falsely carved as deleted!).
/// Bit `0` = unallocated/free cluster where deleted files physically reside (SCAN!).
#[derive(Debug, Clone)]
pub struct AllocatedClusterMap {
    pub cluster_size: u64,
    pub data_start_offset: u64,
    pub total_clusters: u64,
    pub bits: Vec<u8>,
}

impl AllocatedClusterMap {
    /// Returns `true` if the byte offset lies in reserved filesystem metadata or an allocated cluster.
    #[inline]
    pub fn is_offset_allocated(&self, byte_offset: u64) -> bool {
        if self.cluster_size == 0 {
            return false;
        }
        if byte_offset < self.data_start_offset {
            return true;
        }
        let cluster_idx = (byte_offset - self.data_start_offset) / self.cluster_size;
        if cluster_idx >= self.total_clusters {
            return false;
        }
        let byte_idx = (cluster_idx / 8) as usize;
        let bit_idx = (cluster_idx % 8) as u8;
        match self.bits.get(byte_idx) {
            Some(&b) => ((b >> bit_idx) & 1) != 0,
            None => false,
        }
    }

    /// Fast coarse check: returns `true` when every cluster overlapping `[start_byte, start_byte + len_bytes)`
    /// is allocated, allowing Deep Scan to skip entire 16 MiB chunks with ZERO disk I/O.
    pub fn is_range_fully_allocated(&self, start_byte: u64, len_bytes: u64) -> bool {
        if self.cluster_size == 0 || len_bytes == 0 {
            return false;
        }
        let end_byte = start_byte.saturating_add(len_bytes).saturating_sub(1);
        if end_byte < self.data_start_offset {
            return true;
        }
        let eff_start = start_byte.max(self.data_start_offset);
        let first_c = (eff_start - self.data_start_offset) / self.cluster_size;
        let last_c = (end_byte - self.data_start_offset) / self.cluster_size;
        if last_c >= self.total_clusters {
            return false;
        }
        let mut c = first_c;
        while c <= last_c {
            if c % 8 == 0 && c + 7 <= last_c {
                let b_idx = (c / 8) as usize;
                if self.bits.get(b_idx).copied().unwrap_or(0) != 0xFF {
                    return false;
                }
                c += 8;
            } else {
                let b_idx = (c / 8) as usize;
                let bit = (c % 8) as u8;
                if ((self.bits.get(b_idx).copied().unwrap_or(0) >> bit) & 1) == 0 {
                    return false;
                }
                c += 1;
            }
        }
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CarvedInternalEntry {
    pub public: RecoveredEntry,
    pub disk_offset: u64,
}

#[derive(Serialize, Deserialize)]
pub struct CarvedScanSession {
    pub entries: Vec<CarvedInternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub elapsed_ms: u64,
    pub scanned_bytes: u64,
}

impl CarvedScanSession {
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
        let want = (total_size - file_offset).min(buf.len() as u64) as usize;
        let n = reader.read_at(entry.disk_offset + file_offset, &mut buf[..want])?;
        Ok(n)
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
            return Ok((Vec::new(), 0));
        }
        let mut buf = vec![0u8; want];
        let n = reader.read_at(entry.disk_offset, &mut buf)?;
        buf.truncate(n);
        Ok((buf, total_size))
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
        let mut offset = entry.disk_offset;
        let mut written = 0u64;
        const BUF_SIZE: usize = 1024 * 1024;
        let mut buf = vec![0u8; BUF_SIZE];

        while remaining > 0 {
            let step = (remaining as usize).min(BUF_SIZE);
            let n = reader.read_at(offset, &mut buf[..step])?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            written += n as u64;
            offset += n as u64;
            remaining -= n as u64;
        }
        Ok(written)
    }
}

pub(super) struct CarveHit {
    pub(super) ext: &'static str,
    pub(super) size: u64,
    pub(super) integrity_note: &'static str,
}

/// Ultra-fast lock-free check used in parallel `rayon` sector scan to filter 99.9% of non-header sectors.
#[inline]
fn is_candidate_magic(hdr: &[u8]) -> bool {
    if hdr.len() < 16 {
        return false;
    }
    let core_hit = match hdr[0] {
        0x89 => hdr.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]), // PNG
        0xFF => {
            (hdr[1] == 0xD8 && hdr[2] == 0xFF) // JPEG
                || ((hdr[1] & 0xE0) == 0xE0 && (hdr[1] & 0x06) != 0) // Raw MP3 frame
        }
        b'B' => hdr[1] == b'M',                                                     // BMP
        b'R' => hdr.starts_with(b"RIFF") || hdr.starts_with(b"Rar!\x1A\x07"),       // RIFF / RAR
        b'G' => hdr.starts_with(b"GIF87a") || hdr.starts_with(b"GIF89a"),           // GIF
        b'%' => hdr.starts_with(b"%PDF-"),                                          // PDF
        b'P' => hdr.starts_with(b"PK\x03\x04"),                                     // ZIP / Office
        b'S' => hdr.starts_with(b"SQLite format 3\0"),                              // SQLite
        0x37 => hdr.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]),             // 7z
        0x1A => hdr.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]),                         // MKV / WebM
        b'8' => hdr.starts_with(b"8BPS"),                                           // PSD
        b'I' => hdr.starts_with(b"ID3") || hdr.starts_with(&[0x49, 0x49, 0x2A, 0x00]), // MP3 / TIFF / RAW
        b'M' => hdr.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]),                         // TIFF BE / RAW
        b'f' => hdr.starts_with(b"fLaC"),                                           // FLAC
        b'O' => hdr.starts_with(b"OggS"),                                           // OGG
        0xD0 => hdr.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]), // OLE2 (DOC/XLS/PPT)
        b'{' => hdr.starts_with(b"{\\rtf"),                                         // RTF
        _ => &hdr[4..8] == b"ftyp",                                                 // MP4 / MOV / CR3 / HEIC / AVIF
    };
    core_hit || extended::is_extended_candidate_magic(hdr)
}

/// Performs a multithreaded (`rayon`), sector-aligned (512-byte) Deep Scan (File Carving) across
/// the entire source reader, with Pause/Resume/Cancel support and optional offset deduplication
/// (`skip_sorted_offsets`) for Combined Quick+Deep Scan mode.
pub fn scan_deep_carve<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<CarvedScanSession>
where
    F: FnMut(ScanProgress),
{
    scan_deep_carve_with_dedup(reader, control, &[], 1, &mut on_progress)
}

/// Internal entry point supporting Combined Scan deduplication & custom starting entry ID.
pub fn scan_deep_carve_with_dedup<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    skip_sorted_offsets: &[u64],
    start_id: u64,
    on_progress: &mut F,
) -> Result<CarvedScanSession>
where
    F: FnMut(ScanProgress),
{
    scan_deep_carve_with_alloc(reader, control, skip_sorted_offsets, None, start_id, on_progress)
}

/// Full-featured multithreaded Deep Scan entry point that optionally restricts carving strictly
/// to unallocated/free clusters (`alloc_map = Some(...)`) so active Windows/system/app files are
/// never falsely carved, and extracts smart internal metadata (EXIF/PDF/DOCX/ID3/MP4) for names
/// and original timestamps.
pub fn scan_deep_carve_with_alloc<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    skip_sorted_offsets: &[u64],
    alloc_map: Option<&AllocatedClusterMap>,
    start_id: u64,
    on_progress: &mut F,
) -> Result<CarvedScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();
    let total_size = reader.size();
    let step_align = 512usize;
    let step_align_u64 = step_align as u64;
    // 16 MiB sequential read window -> scanned in parallel across CPU cores via rayon!
    const CHUNK_SIZE: usize = 16 * 1024 * 1024;
    let mut chunk = vec![0u8; CHUNK_SIZE];

    let mut entries: Vec<CarvedInternalEntry> = Vec::new();
    let mut entries_by_id: HashMap<u64, usize> = HashMap::new();
    let mut type_counters: HashMap<&'static str, u64> = HashMap::new();
    let mut used_names_lower: HashSet<String> = HashSet::new();

    let mut pos = 0u64;
    let mut skip_until_offset = 0u64;
    let mut last_report_pos = 0u64;
    let total_sectors = total_size / step_align_u64;

    while pos < total_size {
        control.check()?;

        let to_read = (total_size - pos).min(CHUNK_SIZE as u64) as usize;

        // Ultra-fast skip: if every cluster in this 16 MiB window belongs to live/active files,
        // skip the entire disk read!
        if let Some(amap) = alloc_map {
            if amap.is_range_fully_allocated(pos, to_read as u64) {
                pos = pos.saturating_add(to_read as u64).max(skip_until_offset);
                if pos.saturating_sub(last_report_pos) >= 16 * 1024 * 1024 || pos >= total_size {
                    last_report_pos = pos;
                    let pct = if total_size > 0 {
                        ((pos as f64 / total_size as f64) * 100.0).min(99.5) as f32
                    } else {
                        100.0
                    };
                    on_progress(ScanProgress {
                        phase: format!(
                            "Deep Scan ruang terhapus ({:.1} MB / {:.1} MB)...",
                            pos as f64 / (1024.0 * 1024.0),
                            total_size as f64 / (1024.0 * 1024.0)
                        ),
                        scanned_records: pos / step_align_u64,
                        total_records: total_sectors,
                        found_deleted: entries.len() as u64,
                        found_active: 0,
                        percent: pct,
                        elapsed_ms: start_time.elapsed().as_millis() as u64,
                    });
                }
                continue;
            }
        }

        let read_n = reader.read_at(pos, &mut chunk[..to_read])?;
        if read_n < 16 {
            break;
        }

        // Parallel signature scan over every 512-byte sector in this 16 MiB window using rayon
        let sector_count = read_n / step_align;
        let candidate_locals: Vec<usize> = (0..sector_count)
            .into_par_iter()
            .filter_map(|s| {
                let local = s * step_align;
                let abs_off = pos + local as u64;
                if let Some(amap) = alloc_map {
                    if amap.is_offset_allocated(abs_off) {
                        return None;
                    }
                }
                let end = read_n.min(local + 64);
                if end - local >= 16 && is_candidate_magic(&chunk[local..end]) {
                    Some(local)
                } else {
                    None
                }
            })
            .collect();

        for local in candidate_locals {
            control.check()?;

            let abs_offset = pos + local as u64;
            if abs_offset < skip_until_offset {
                continue;
            }
            // Deduplicate against Quick Scan starting offsets (Combined Scan mode)
            if !skip_sorted_offsets.is_empty()
                && skip_sorted_offsets.binary_search(&abs_offset).is_ok()
            {
                continue;
            }

            let sig = &chunk[local..read_n.min(local + 64)];
            if let Some(hit) =
                probe_and_measure_signature(reader.as_ref(), abs_offset, sig, total_size)
            {
                let count = type_counters.entry(hit.ext).or_insert(0);
                *count += 1;
                let id = start_id + (entries.len() as u64);
                let cat = FileCategory::from_extension(hit.ext);
                let meta = metadata::extract_file_metadata(
                    reader.as_ref(),
                    abs_offset,
                    hit.size,
                    hit.ext,
                );
                let name = metadata::build_smart_carved_name(
                    &meta,
                    hit.ext,
                    cat,
                    *count,
                    &mut used_names_lower,
                );
                let folder = match cat {
                    FileCategory::Pictures => "Pictures",
                    FileCategory::Videos => "Videos",
                    FileCategory::Documents => "Documents",
                    FileCategory::Audio => "Audio",
                    FileCategory::Archives => "Archives",
                    FileCategory::Other => "Other",
                };
                let full_path = format!("\\DeepScan\\{folder}\\{name}");

                let public = RecoveredEntry {
                    id,
                    mft_record: abs_offset / step_align_u64,
                    name,
                    full_path,
                    extension: hit.ext.to_string(),
                    category: cat,
                    size: hit.size,
                    is_deleted: true,
                    is_directory: false,
                    is_resident: false,
                    created_unix: meta.timestamp_unix,
                    modified_unix: meta.timestamp_unix,
                    recovery_chance: RecoveryChance::High,
                    overwritten_clusters: 0,
                    total_clusters: (hit.size + 4095) / 4096,
                    source_method: "Deep Scan (Carving)".to_string(),
                    is_system_noise: false,
                    relevance_score: 0,
                    integrity: IntegrityStatus::Verified,
                    integrity_note: Some(hit.integrity_note.to_string()),
                };

                entries_by_id.insert(id, entries.len());
                entries.push(CarvedInternalEntry {
                    public,
                    disk_offset: abs_offset,
                });

                // Advance past this carved file so embedded thumbnails/streams aren't double-carved
                let advance =
                    ((hit.size + step_align_u64 - 1) / step_align_u64) * step_align_u64;
                skip_until_offset = abs_offset.saturating_add(advance.max(step_align_u64));
            }
        }

        // Advance cleanly past either end of this window or end of last carved file
        let next_pos = pos.saturating_add(read_n as u64);
        pos = next_pos.max(skip_until_offset);

        if pos.saturating_sub(last_report_pos) >= 8 * 1024 * 1024 || pos >= total_size {
            last_report_pos = pos;
            let pct = if total_size > 0 {
                ((pos as f64 / total_size as f64) * 100.0).min(99.5) as f32
            } else {
                100.0
            };
            let phase_prefix = if alloc_map.is_some() {
                "Deep Scan ruang terhapus"
            } else {
                "Deep Scan multithread"
            };
            on_progress(ScanProgress {
                phase: format!(
                    "{phase_prefix} ({:.1} MB / {:.1} MB)...",
                    pos as f64 / (1024.0 * 1024.0),
                    total_size as f64 / (1024.0 * 1024.0)
                ),
                scanned_records: pos / step_align_u64,
                total_records: total_sectors,
                found_deleted: entries.len() as u64,
                found_active: 0,
                percent: pct,
                elapsed_ms: start_time.elapsed().as_millis() as u64,
            });
        }
    }

    let elapsed_ms = start_time.elapsed().as_millis() as u64;
    on_progress(ScanProgress {
        phase: "Deep Scan selesai".into(),
        scanned_records: total_sectors,
        total_records: total_sectors,
        found_deleted: entries.len() as u64,
        found_active: 0,
        percent: 100.0,
        elapsed_ms,
    });

    Ok(CarvedScanSession {
        entries,
        entries_by_id,
        elapsed_ms,
        scanned_bytes: total_size,
    })
}

fn probe_and_measure_signature(
    reader: &dyn RawReader,
    offset: u64,
    hdr: &[u8],
    disk_size: u64,
) -> Option<CarveHit> {
    if hdr.len() < 16 {
        return None;
    }
    let max_avail = disk_size.saturating_sub(offset);

    // 1. PNG: 89 50 4E 47 0D 0A 1A 0A -> exact IHDR..IEND chunk walk
    if hdr.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        if let Some(sz) = measure_png(reader, offset, max_avail.min(64 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "png",
                size: sz,
                integrity_note: "Struktur PNG tervalidasi (IHDR..IEND)",
            });
        }
    }

    // 2. JPEG: FF D8 FF (E0/E1/E2/DB/EE/FE/C0) -> marker-aware SOI..EOI walk
    if hdr[0] == 0xFF
        && hdr[1] == 0xD8
        && hdr[2] == 0xFF
        && matches!(hdr[3], 0xE0 | 0xE1 | 0xE2 | 0xDB | 0xEE | 0xFE | 0xC0)
    {
        if let Some(sz) = measure_jpeg(reader, offset, max_avail.min(32 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "jpg",
                size: sz,
                integrity_note: "Struktur JPEG tervalidasi (SOI..EOI)",
            });
        }
    }

    // 3. BMP: "BM" + strict DIB header validation
    if hdr[0] == b'B' && hdr[1] == b'M' && hdr.len() >= 30 {
        let bf_size = u32::from_le_bytes(hdr[2..6].try_into().unwrap()) as u64;
        let bf_reserved = u32::from_le_bytes(hdr[6..10].try_into().unwrap());
        let pixel_off = u32::from_le_bytes(hdr[10..14].try_into().unwrap()) as u64;
        let dib_size = u32::from_le_bytes(hdr[14..18].try_into().unwrap());
        let planes = u16::from_le_bytes([hdr[26], hdr[27]]);
        let bpp = u16::from_le_bytes([hdr[28], hdr[29]]);
        if bf_reserved == 0
            && matches!(dib_size, 40 | 52 | 56 | 108 | 124)
            && planes == 1
            && matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32)
            && pixel_off >= 54
            && bf_size > pixel_off
            && bf_size <= max_avail
            && bf_size <= 64 * 1024 * 1024
        {
            return Some(CarveHit {
                ext: "bmp",
                size: bf_size,
                integrity_note: "Header BMP tervalidasi",
            });
        }
    }

    // 4. RIFF containers (WebP, WAV, AVI)
    if &hdr[0..4] == b"RIFF" && hdr.len() >= 12 {
        let riff_len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as u64;
        let total = riff_len.saturating_add(8);
        if total >= 20 && total <= max_avail && total <= 512 * 1024 * 1024 {
            match &hdr[8..12] {
                b"WEBP" => {
                    return Some(CarveHit {
                        ext: "webp",
                        size: total,
                        integrity_note: "Struktur WebP RIFF tervalidasi",
                    });
                }
                b"WAVE" => {
                    return Some(CarveHit {
                        ext: "wav",
                        size: total,
                        integrity_note: "Struktur WAV RIFF tervalidasi",
                    });
                }
                b"AVI " => {
                    return Some(CarveHit {
                        ext: "avi",
                        size: total,
                        integrity_note: "Struktur AVI RIFF tervalidasi",
                    });
                }
                b"CDR " | b"CDRC" | b"CDRD" | b"CDRE" | b"CDRF" | b"CDRG" => {
                    return Some(CarveHit {
                        ext: "cdr",
                        size: total,
                        integrity_note: "Struktur desain vektor CorelDRAW (.cdr) tervalidasi",
                    });
                }
                _ => {}
            }
        }
    }

    // 5. GIF87a / GIF89a
    if hdr.starts_with(b"GIF87a") || hdr.starts_with(b"GIF89a") {
        if let Some(sz) = find_footer_pattern(
            reader,
            offset,
            max_avail.min(16 * 1024 * 1024),
            &[0x00, 0x3B],
            true,
        ) {
            if sz >= 32 {
                return Some(CarveHit {
                    ext: "gif",
                    size: sz,
                    integrity_note: "Struktur GIF tervalidasi",
                });
            }
        }
    }

    // 6. PDF: "%PDF-1." or "%PDF-2." -> scan for %%EOF
    if (hdr.starts_with(b"%PDF-1.") || hdr.starts_with(b"%PDF-2.")) && hdr[7].is_ascii_digit() {
        if let Some(sz) = measure_pdf(reader, offset, max_avail.min(64 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "pdf",
                size: sz,
                integrity_note: "Struktur PDF lengkap (%PDF- .. %%EOF)",
            });
        }
    }

    // 7. ZIP / DOCX / XLSX / PPTX: PK\x03\x04 -> find EOCD + inspect internal XML
    if hdr.starts_with(&[0x50, 0x4B, 0x03, 0x04]) {
        if let Some((ext, sz)) =
            measure_zip_or_office(reader, offset, max_avail.min(64 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur ZIP/Office lengkap (EOCD valid)",
            });
        }
    }

    // 8. ISO BMFF (MP4 / MOV / M4V / 3GP / M4A / Canon CR3 / HEIC) -> STRICT moov+mdat validation!
    if &hdr[4..8] == b"ftyp" && hdr.len() >= 12 {
        let first_box_len = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
        if (16..=64).contains(&first_box_len) {
            if let Some((ext, sz)) = measure_iso_bmff(
                reader,
                offset,
                &hdr[8..12],
                max_avail.min(1024 * 1024 * 1024),
            ) {
                return Some(CarveHit {
                    ext,
                    size: sz,
                    integrity_note: "Struktur ISO BMFF utuh (ftyp + moov/meta + mdat valid)",
                });
            }
        }
    }

    // 9. MKV / WebM (Matroska EBML: 1A 45 DF A3)
    if hdr.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        if let Some((ext, sz)) = measure_mkv_webm(reader, offset, max_avail.min(1024 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur MKV/WebM EBML tervalidasi",
            });
        }
    }

    // 10. Adobe Photoshop PSD: "8BPS"
    if hdr.starts_with(b"8BPS") && hdr.len() >= 26 {
        if let Some(sz) = measure_psd(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "psd",
                size: sz,
                integrity_note: "Struktur Adobe PSD tervalidasi",
            });
        }
    }

    // 11. TIFF & Camera RAW (CR2, NEF, ARW, DNG, TIF)
    if hdr.starts_with(&[0x49, 0x49, 0x2A, 0x00]) || hdr.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]) {
        if let Some((ext, sz)) = measure_tiff_or_raw(reader, offset, max_avail.min(128 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur RAW/TIFF kamera tervalidasi",
            });
        }
    }

    // 12. Legacy Office OLE2 (DOC, XLS, PPT): D0 CF 11 E0 A1 B1 1A E1
    if hdr.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        if let Some((ext, sz)) = measure_ole2(reader, offset, max_avail.min(64 * 1024 * 1024)) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur dokumen OLE2 Office tervalidasi",
            });
        }
    }

    // 13. RTF document: "{\rtf"
    if hdr.starts_with(b"{\\rtf") {
        if let Some(sz) = measure_rtf(reader, offset, max_avail.min(16 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "rtf",
                size: sz,
                integrity_note: "Struktur dokumen RTF lengkap",
            });
        }
    }

    // 14. RAR4 & RAR5 archives: "Rar!\x1A\x07"
    if hdr.starts_with(b"Rar!\x1A\x07") {
        if let Some(sz) = measure_rar(reader, offset, max_avail.min(512 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "rar",
                size: sz,
                integrity_note: "Struktur arsip RAR tervalidasi",
            });
        }
    }

    // 15. Audio: OGG / OPUS ("OggS") -> page-by-page exact EOS walker
    if hdr.starts_with(b"OggS") && hdr.len() >= 27 && hdr[4] == 0 {
        if let Some(sz) = measure_ogg(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            let ext = if hdr.windows(8).any(|w| w == b"OpusHead") {
                "opus"
            } else {
                "ogg"
            };
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur halaman audio OGG/Opus lengkap (EOS valid)",
            });
        }
    }

    // 16. Audio: FLAC ("fLaC")
    if hdr.starts_with(b"fLaC") {
        if let Some(sz) = measure_flac(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "flac",
                size: sz,
                integrity_note: "Struktur audio FLAC tervalidasi",
            });
        }
    }

    // 17. Audio: MP3 (ID3v2 header + MPEG frame chain walker)
    if hdr.starts_with(b"ID3") && hdr.len() >= 10 && hdr[3] <= 4 && hdr[4] == 0 {
        if let Some(sz) = measure_mp3(reader, offset, max_avail.min(64 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "mp3",
                size: sz,
                integrity_note: "Struktur ID3 + frame audio MP3 tervalidasi",
            });
        }
    }

    // 18. SQLite 3 database -> exact page_size * page_count
    if hdr.starts_with(b"SQLite format 3\0") && hdr.len() >= 32 {
        let raw_ps = u16::from_be_bytes([hdr[16], hdr[17]]);
        let page_size = if raw_ps == 1 { 65536u64 } else { raw_ps as u64 };
        let page_count = u32::from_be_bytes(hdr[28..32].try_into().unwrap()) as u64;
        let total = page_size.saturating_mul(page_count);
        if page_size >= 512
            && page_size.is_power_of_two()
            && total >= page_size
            && total <= max_avail
        {
            return Some(CarveHit {
                ext: "sqlite",
                size: total,
                integrity_note: "Header database SQLite 3 tervalidasi",
            });
        }
    }

    // 19. 7-Zip archive: 37 7A BC AF 27 1C -> exact header calculation
    if hdr.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) && hdr.len() >= 32 {
        let next_off = u64::from_le_bytes(hdr[12..20].try_into().unwrap());
        let next_sz = u64::from_le_bytes(hdr[20..28].try_into().unwrap());
        let total = 32u64.saturating_add(next_off).saturating_add(next_sz);
        if total >= 32 && total <= max_avail && total <= 512 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "7z",
                size: total,
                integrity_note: "Struktur arsip 7-Zip tervalidasi",
            });
        }
    }

    // 20+. Extended 85+ format carver (Design, CAD, 3D, Pro Audio/Video, Databases, Forensics, Fonts, Archives)
    if let Some(hit) = extended::probe_extended_signature(reader, offset, hdr, max_avail) {
        return Some(hit);
    }

    None
}

fn measure_png(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 8u64;
    let mut chunk_hdr = [0u8; 8];
    let mut saw_ihdr = false;

    for _ in 0..4096 {
        if pos + 12 > max_len {
            return None;
        }
        if reader.read_at(base + pos, &mut chunk_hdr).ok()? < 8 {
            return None;
        }
        let len = u32::from_be_bytes(chunk_hdr[0..4].try_into().unwrap()) as u64;
        let tag = &chunk_hdr[4..8];
        if !tag.iter().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        if tag == b"IHDR" {
            saw_ihdr = true;
        }
        let next = pos.checked_add(12)?.checked_add(len)?;
        if next > max_len {
            return None;
        }
        pos = next;
        if tag == b"IEND" {
            return if saw_ihdr { Some(pos) } else { None };
        }
    }
    None
}

fn measure_jpeg(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 2u64;
    let mut hdr = [0u8; 4];

    for _ in 0..512 {
        if pos + 4 > max_len {
            return None;
        }
        if reader.read_at(base + pos, &mut hdr).ok()? < 4 {
            return None;
        }
        if hdr[0] != 0xFF {
            return None;
        }
        let marker = hdr[1];
        if marker == 0xD9 {
            return Some(pos + 2);
        }
        if marker == 0xDA {
            let scan_start = pos + 2 + u16::from_be_bytes([hdr[2], hdr[3]]) as u64;
            if scan_start >= max_len {
                return None;
            }
            return find_footer_pattern(
                reader,
                base + scan_start,
                max_len - scan_start,
                &[0xFF, 0xD9],
                true,
            )
            .map(|rel| scan_start + rel);
        }
        let seg_len = u16::from_be_bytes([hdr[2], hdr[3]]) as u64;
        if seg_len < 2 {
            return None;
        }
        pos = pos.checked_add(2)?.checked_add(seg_len)?;
    }
    None
}

fn measure_pdf(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut scanned = 0u64;
    let mut last_eof: Option<u64> = None;

    while scanned < max_len {
        let want = (max_len - scanned).min(buf.len() as u64) as usize;
        let n = reader.read_at(base + scanned, &mut buf[..want]).ok()?;
        if n < 5 {
            break;
        }
        for i in 0..=n - 5 {
            if &buf[i..i + 5] == b"%%EOF" {
                let mut end = scanned + (i as u64) + 5;
                if i + 5 < n && (buf[i + 5] == b'\r' || buf[i + 5] == b'\n') {
                    end += 1;
                }
                if i + 6 < n && buf[i + 6] == b'\n' {
                    end += 1;
                }
                last_eof = Some(end);
            }
        }
        if let Some(eof_pos) = last_eof {
            if scanned + (n as u64) > eof_pos + 65536 {
                return Some(eof_pos);
            }
        }
        if n < want {
            break;
        }
        scanned += (n - 8) as u64;
    }

    last_eof
}

fn measure_zip_or_office(
    reader: &dyn RawReader,
    base: u64,
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let probe_len = max_len.min(16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; probe_len];
    let n = reader.read_at(base, &mut buf).ok()?;
    if n < 30 {
        return None;
    }

    let mut eocd_pos: Option<usize> = None;
    for i in 0..=n.saturating_sub(22) {
        if &buf[i..i + 4] == b"PK\x05\x06" {
            let cd_size = u32::from_le_bytes(buf[i + 12..i + 16].try_into().unwrap()) as usize;
            let cd_off = u32::from_le_bytes(buf[i + 16..i + 20].try_into().unwrap()) as usize;
            let comment_len = u16::from_le_bytes([buf[i + 20], buf[i + 21]]) as usize;
            if cd_off.saturating_add(cd_size) <= i && i + 22 + comment_len <= n {
                eocd_pos = Some(i + 22 + comment_len);
                break;
            }
        }
    }

    let size = eocd_pos? as u64;
    let slice = &buf[..size.min(n as u64) as usize];

    let ext = if slice.windows(17).any(|w| w == b"word/document.xml") {
        "docx"
    } else if slice.windows(15).any(|w| w == b"xl/workbook.xml") {
        "xlsx"
    } else if slice.windows(20).any(|w| w == b"ppt/presentation.xml") {
        "pptx"
    } else if slice.windows(18).any(|w| w == b"visio/document.xml") {
        "vsdx"
    } else if slice.windows(20).any(|w| w == b"application/epub+zip") {
        "epub"
    } else if slice.windows(39).any(|w| w == b"application/vnd.oasis.opendocument.text") {
        "odt"
    } else if slice
        .windows(46)
        .any(|w| w == b"application/vnd.oasis.opendocument.spreadsheet")
    {
        "ods"
    } else if slice
        .windows(47)
        .any(|w| w == b"application/vnd.oasis.opendocument.presentation")
    {
        "odp"
    } else if slice.windows(19).any(|w| w == b"AndroidManifest.xml") {
        "apk"
    } else if slice.windows(20).any(|w| w == b"META-INF/MANIFEST.MF") {
        "jar"
    } else if slice.windows(21).any(|w| w == b"application/x-krita") {
        "kra"
    } else if slice.windows(13).any(|w| w == b"document.json")
        && slice.windows(9).any(|w| w == b"meta.json")
    {
        "sketch"
    } else if slice.windows(17).any(|w| w == b"3D/3dmodel.model") {
        "3mf"
    } else {
        "zip"
    };

    Some((ext, size))
}

/// Strictly validates ISO BMFF containers (`mp4`, `mov`, `m4v`, `3gp`, `m4a`, `cr3`, `heic`).
/// FIX: Never emits unplayable MP4/MOV missing `moov` or with zeroed `mdat`!
fn measure_iso_bmff(
    reader: &dyn RawReader,
    base: u64,
    brand: &[u8],
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let ext = match brand {
        b"qt  " => "mov",
        b"crx " => "cr3",
        b"heic" | b"heix" | b"mif1" | b"msf1" => "heic",
        b"avif" | b"avis" => "avif",
        b"3gp4" | b"3gp5" | b"3gp6" => "3gp",
        b"3g2a" | b"3g2b" => "3g2",
        b"M4V " => "m4v",
        b"M4A " => "m4a",
        b"M4B " => "m4b",
        b"f4v " => "f4v",
        _ => "mp4",
    };

    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    let mut saw_moov = false;
    let mut saw_meta = false;
    let mut saw_mdat = false;
    let mut moov_loc: Option<(u64, u64)> = None;
    let mut mdat_loc: Option<(u64, u64)> = None;

    for _ in 0..2048 {
        if pos + 8 > max_len {
            break;
        }
        if reader.read_at(base + pos, &mut hdr[..8]).ok()? < 8 {
            break;
        }
        let sz32 = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
        let fourcc: [u8; 4] = hdr[4..8].try_into().unwrap();
        if !fourcc.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            break;
        }

        let (box_size, hdr_len) = if sz32 == 1 {
            if pos + 16 > max_len || reader.read_at(base + pos, &mut hdr).ok()? < 16 {
                break;
            }
            (u64::from_be_bytes(hdr[8..16].try_into().unwrap()), 16u64)
        } else if sz32 == 0 {
            break;
        } else {
            (sz32, 8u64)
        };

        if box_size < hdr_len || pos.saturating_add(box_size) > max_len {
            break;
        }

        match &fourcc {
            b"moov" => {
                saw_moov = true;
                moov_loc = Some((pos + hdr_len, box_size - hdr_len));
            }
            b"meta" => {
                saw_meta = true;
            }
            b"mdat" => {
                saw_mdat = true;
                let dlen = box_size - hdr_len;
                if dlen > mdat_loc.map(|(_, l)| l).unwrap_or(0) {
                    mdat_loc = Some((pos + hdr_len, dlen));
                }
            }
            _ => {}
        }

        pos += box_size;
    }

    if pos < 64 {
        return None;
    }

    if ext == "heic" || ext == "avif" {
        return if saw_meta && saw_mdat {
            Some((ext, pos))
        } else {
            None
        };
    }

    // Strict playability check: BOTH `moov` AND `mdat` MUST be present and non-zero!
    if !(saw_moov && saw_mdat) {
        return None;
    }

    // Confirm `moov` has real movie sub-atoms (mvhd/trak/mvex/udta)
    if let Some((moff, mlen)) = moov_loc {
        let probe = (mlen as usize).min(4096);
        if probe < 16 {
            return None;
        }
        let mut mbuf = vec![0u8; probe];
        let n = reader.read_at(base + moff, &mut mbuf).ok()?;
        mbuf.truncate(n);
        if is_all_zero(&mbuf)
            || !mbuf.windows(4).any(|w| {
                matches!(w, b"mvhd" | b"trak" | b"mvex" | b"udta" | b"cmov" | b"meta")
            })
        {
            return None;
        }
    }

    // Confirm `mdat` is non-zero
    if let Some((doff, dlen)) = mdat_loc {
        if dlen >= 16 {
            let mut sample = [0u8; 512];
            let want = (dlen as usize).min(512);
            let n = reader.read_at(base + doff, &mut sample[..want]).ok()?;
            if n == 0 || is_all_zero(&sample[..n]) {
                return None;
            }
        }
    }

    Some((ext, pos))
}

/// Reads an EBML VINT (variable-size unsigned integer) at `buf`. Returns `(value, bytes_consumed)`.
fn read_ebml_vint(buf: &[u8]) -> Option<(u64, usize)> {
    let first = *buf.first()?;
    if first == 0 {
        return None;
    }
    let width = first.leading_zeros() as usize + 1;
    if width > 8 || width > buf.len() {
        return None;
    }
    let mask = if width == 8 { 0u8 } else { (1u8 << (8 - width)) - 1 };
    let mut val = (first & mask) as u64;
    for &b in &buf[1..width] {
        val = (val << 8) | (b as u64);
    }
    Some((val, width))
}

/// Parses Matroska / WebM EBML header + Segment size.
fn measure_mkv_webm(
    reader: &dyn RawReader,
    base: u64,
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let mut hdr = [0u8; 256];
    let n = reader.read_at(base, &mut hdr).ok()?;
    if n < 32 {
        return None;
    }
    let (ebml_len, vint_w) = read_ebml_vint(&hdr[4..n])?;
    let seg_off = 4u64 + (vint_w as u64) + ebml_len;
    if ebml_len < 8 || ebml_len > 200 || seg_off + 12 > max_len {
        return None;
    }

    let hdr_end = (seg_off as usize).min(n);
    let hdr_slice = &hdr[..hdr_end];
    let ext = if hdr_slice.windows(4).any(|w| w == b"webm") {
        "webm"
    } else if hdr_slice.windows(8).any(|w| w == b"matroska") {
        "mkv"
    } else {
        return None;
    };

    let mut seg_hdr = [0u8; 16];
    if reader.read_at(base + seg_off, &mut seg_hdr).ok()? < 12 {
        return None;
    }
    // Matroska Segment ID = 18 53 80 67
    if &seg_hdr[0..4] != &[0x18, 0x53, 0x80, 0x67] {
        return None;
    }
    let (seg_len, seg_vw) = read_ebml_vint(&seg_hdr[4..])?;
    // Unknown-size VINT (all 1s) cannot be trusted without full cluster walk
    let all_ones = (1u64 << (7 * seg_vw)) - 1;
    if seg_len == 0 || seg_len == all_ones {
        return None;
    }
    let total = seg_off.checked_add(4)?.checked_add(seg_vw as u64)?.checked_add(seg_len)?;
    if total >= 64 && total <= max_len {
        Some((ext, total))
    } else {
        None
    }
}

/// Parses Adobe Photoshop PSD sections (Header 26B -> Color Mode -> Image Resources -> Layer & Mask -> Image Data).
fn measure_psd(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut hdr = [0u8; 26];
    if reader.read_at(base, &mut hdr).ok()? < 26 {
        return None;
    }
    let version = u16::from_be_bytes([hdr[4], hdr[5]]);
    let channels = u16::from_be_bytes([hdr[12], hdr[13]]) as u64;
    let height = u32::from_be_bytes(hdr[14..18].try_into().unwrap()) as u64;
    let width = u32::from_be_bytes(hdr[18..22].try_into().unwrap()) as u64;
    let depth = u16::from_be_bytes([hdr[22], hdr[23]]) as u64;
    if version != 1 || channels == 0 || channels > 56 || width == 0 || height == 0 || !matches!(depth, 1 | 8 | 16 | 32) {
        return None;
    }

    let mut pos = 26u64;
    let mut len4 = [0u8; 4];
    // Walk 3 length-prefixed sections: Color Mode, Image Resources, Layer & Mask
    for _ in 0..3 {
        if pos + 4 > max_len || reader.read_at(base + pos, &mut len4).ok()? < 4 {
            return None;
        }
        let sec_len = u32::from_be_bytes(len4) as u64;
        pos = pos.checked_add(4)?.checked_add(sec_len)?;
        if pos > max_len {
            return None;
        }
    }

    // Image Data section: 2-byte compression method (0=Raw, 1=RLE PackBits)
    let mut comp = [0u8; 2];
    if pos + 2 > max_len || reader.read_at(base + pos, &mut comp).ok()? < 2 {
        return None;
    }
    let method = u16::from_be_bytes(comp);
    pos += 2;

    if method == 0 {
        // Raw uncompressed image data: exact byte size!
        let row_bytes = (width * depth + 7) / 8;
        let data_bytes = row_bytes.checked_mul(height)?.checked_mul(channels)?;
        let total = pos.checked_add(data_bytes)?;
        return if total <= max_len { Some(total) } else { None };
    } else if method == 1 {
        // RLE PackBits: `height * channels` 2-byte scanline byte counts followed by compressed scanlines!
        let scanline_count = height.checked_mul(channels)?;
        if scanline_count > 1_000_000 {
            return None;
        }
        let table_bytes = (scanline_count * 2) as usize;
        if pos + (table_bytes as u64) > max_len {
            return None;
        }
        let mut table = vec![0u8; table_bytes];
        if reader.read_at(base + pos, &mut table).ok()? < table_bytes {
            return None;
        }
        let mut rle_total = 0u64;
        for pair in table.chunks_exact(2) {
            rle_total += u16::from_be_bytes([pair[0], pair[1]]) as u64;
        }
        let total = pos.checked_add(table_bytes as u64)?.checked_add(rle_total)?;
        return if total <= max_len { Some(total) } else { None };
    }

    None
}

/// Parses TIFF & Camera RAW (CR2, NEF, ARW, DNG, TIF) by walking IFDs to find exact highest strip/tile extent.
fn measure_tiff_or_raw(
    reader: &dyn RawReader,
    base: u64,
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let mut hdr = [0u8; 16];
    if reader.read_at(base, &mut hdr).ok()? < 16 {
        return None;
    }
    let le = &hdr[0..4] == &[0x49, 0x49, 0x2A, 0x00];
    let be = &hdr[0..4] == &[0x4D, 0x4D, 0x00, 0x2A];
    if !le && !be {
        return None;
    }

    let r16 = |b: &[u8]| -> u16 {
        if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let r32 = |b: &[u8]| -> u32 {
        if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        }
    };

    let mut ext: &'static str = if &hdr[8..10] == b"CR" && hdr[10] == 2 {
        "cr2"
    } else {
        "tif"
    };

    let first_ifd = r32(&hdr[4..8]) as u64;
    if first_ifd < 8 || first_ifd + 6 > max_len {
        return None;
    }

    let mut max_end = first_ifd + 6;
    let mut ifd_off = first_ifd;
    let mut visited_ifds = 0usize;

    while ifd_off >= 8 && ifd_off + 6 <= max_len && visited_ifds < 16 {
        visited_ifds += 1;
        let mut cnt_buf = [0u8; 2];
        if reader.read_at(base + ifd_off, &mut cnt_buf).ok()? < 2 {
            break;
        }
        let count = r16(&cnt_buf) as usize;
        if count == 0 || count > 256 {
            break;
        }
        let entries_bytes = count * 12;
        if ifd_off + 2 + (entries_bytes as u64) + 4 > max_len {
            break;
        }
        let mut buf = vec![0u8; entries_bytes + 4];
        if reader.read_at(base + ifd_off + 2, &mut buf).ok()? < entries_bytes + 4 {
            break;
        }
        max_end = max_end.max(ifd_off + 2 + entries_bytes as u64 + 4);

        let mut strip_offsets: Vec<u64> = Vec::new();
        let mut strip_counts: Vec<u64> = Vec::new();

        for i in 0..count {
            let e = &buf[i * 12..(i + 1) * 12];
            let tag = r16(&e[0..2]);
            let typ = r16(&e[2..4]);
            let val_cnt = r32(&e[4..8]) as u64;
            let val_raw = r32(&e[8..12]) as u64;

            let elem_sz: u64 = match typ {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => 1,
            };
            let total_val_bytes = val_cnt.saturating_mul(elem_sz);
            if total_val_bytes > 4 && val_raw + total_val_bytes <= max_len {
                max_end = max_end.max(val_raw + total_val_bytes);
            }

            // Detect Camera RAW formats via standard TIFF tags
            if tag == 50706 {
                // DNGVersion tag
                ext = "dng";
            } else if tag == 271 && ext == "tif" && total_val_bytes > 4 && total_val_bytes < 64 {
                // Make string ("NIKON" -> nef, "SONY" -> arw)
                let mut mk = vec![0u8; total_val_bytes as usize];
                if reader.read_at(base + val_raw, &mut mk).unwrap_or(0) > 0 {
                    let s = String::from_utf8_lossy(&mk).to_ascii_uppercase();
                    if s.contains("NIKON") {
                        ext = "nef";
                    } else if s.contains("SONY") {
                        ext = "arw";
                    }
                }
            }

            // StripOffsets (273) / StripByteCounts (279) / TileOffsets (324) / TileByteCounts (325) / JPEGInterchangeFormat (513/514)
            if matches!(tag, 273 | 324 | 513) {
                if val_cnt == 1 {
                    strip_offsets.push(val_raw);
                } else if val_cnt <= 4096 && typ == 4 && val_raw + val_cnt * 4 <= max_len {
                    let mut arr = vec![0u8; (val_cnt * 4) as usize];
                    if reader.read_at(base + val_raw, &mut arr).unwrap_or(0) == arr.len() {
                        for c in arr.chunks_exact(4) {
                            strip_offsets.push(r32(c) as u64);
                        }
                    }
                }
            } else if matches!(tag, 279 | 325 | 514) {
                if val_cnt == 1 {
                    strip_counts.push(val_raw);
                } else if val_cnt <= 4096 && typ == 4 && val_raw + val_cnt * 4 <= max_len {
                    let mut arr = vec![0u8; (val_cnt * 4) as usize];
                    if reader.read_at(base + val_raw, &mut arr).unwrap_or(0) == arr.len() {
                        for c in arr.chunks_exact(4) {
                            strip_counts.push(r32(c) as u64);
                        }
                    }
                }
            }
        }

        for (off, cnt) in strip_offsets.iter().zip(strip_counts.iter()) {
            let end = off.saturating_add(*cnt);
            if end <= max_len {
                max_end = max_end.max(end);
            }
        }

        let next_ifd = r32(&buf[entries_bytes..entries_bytes + 4]) as u64;
        if next_ifd <= ifd_off {
            break;
        }
        ifd_off = next_ifd;
    }

    if max_end >= 256 && max_end <= max_len {
        Some((ext, max_end))
    } else {
        None
    }
}

/// Parses Microsoft Office OLE2 Compound Binary File (DOC, XLS, PPT).
fn measure_ole2(
    reader: &dyn RawReader,
    base: u64,
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let mut hdr = [0u8; 512];
    if reader.read_at(base, &mut hdr).ok()? < 512 {
        return None;
    }
    let byte_order = u16::from_le_bytes([hdr[28], hdr[29]]);
    if byte_order != 0xFFFE {
        return None;
    }
    let sec_shift = u16::from_le_bytes([hdr[30], hdr[31]]);
    if sec_shift != 9 && sec_shift != 12 {
        return None;
    }
    let sec_size = 1u64 << sec_shift;
    let num_fat_sectors = u32::from_le_bytes(hdr[44..48].try_into().unwrap()) as u64;
    let first_dir_sec = u32::from_le_bytes(hdr[48..52].try_into().unwrap()) as u64;
    if num_fat_sectors == 0 || num_fat_sectors > 1024 {
        return None;
    }

    // Read DIFAT[0..109] to find FAT sector numbers and inspect highest used sector
    let mut max_sec: u64 = first_dir_sec;
    let mut fat_secs = Vec::new();
    for i in 0..109usize {
        let s = u32::from_le_bytes(hdr[76 + i * 4..80 + i * 4].try_into().unwrap());
        if s < 0xFFFF_FFFC {
            fat_secs.push(s as u64);
            max_sec = max_sec.max(s as u64);
        }
    }

    let entries_per_fat = (sec_size / 4) as usize;
    let mut fat_buf = vec![0u8; sec_size as usize];
    for (idx, &fsec) in fat_secs.iter().take(64).enumerate() {
        let off = (fsec + 1) * sec_size;
        if off + sec_size > max_len {
            break;
        }
        if reader.read_at(base + off, &mut fat_buf).ok()? < sec_size as usize {
            break;
        }
        for (j, chunk) in fat_buf.chunks_exact(4).enumerate() {
            let val = u32::from_le_bytes(chunk.try_into().unwrap());
            if val != 0xFFFF_FFFF {
                let sec_num = (idx * entries_per_fat + j) as u64;
                max_sec = max_sec.max(sec_num);
            }
        }
    }

    let total_size = (max_sec + 2).saturating_mul(sec_size);
    if total_size < 1024 || total_size > max_len {
        return None;
    }

    // Inspect directory sector(s) for UTF-16LE stream names: WordDocument, Workbook, PowerPoint Document
    let dir_off = (first_dir_sec + 1) * sec_size;
    let probe_len = (4 * sec_size).min(max_len.saturating_sub(dir_off)) as usize;
    let mut dir_buf = vec![0u8; probe_len];
    let _ = reader.read_at(base + dir_off, &mut dir_buf);

    let word_sig: Vec<u8> = "WordDocument"
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    let xls_sig: Vec<u8> = "Workbook"
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    let ppt_sig: Vec<u8> = "PowerPoint Document"
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();

    let ext = if dir_buf.windows(word_sig.len()).any(|w| w == word_sig.as_slice()) {
        "doc"
    } else if dir_buf.windows(xls_sig.len()).any(|w| w == xls_sig.as_slice()) {
        "xls"
    } else if dir_buf.windows(ppt_sig.len()).any(|w| w == ppt_sig.as_slice()) {
        "ppt"
    } else {
        return None;
    };

    Some((ext, total_size))
}

/// Parses Rich Text Format (`{\rtf...}`) by tracking balanced braces `{` and `}` (ignoring escaped `\{`, `\}`).
fn measure_rtf(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut buf = vec![0u8; 128 * 1024];
    let mut scanned = 0u64;
    let mut depth = 0i32;
    let mut escaped = false;

    while scanned < max_len {
        let want = (max_len - scanned).min(buf.len() as u64) as usize;
        let n = reader.read_at(base + scanned, &mut buf[..want]).ok()?;
        if n == 0 {
            break;
        }
        for i in 0..n {
            let b = buf[i];
            if b == 0 {
                return None;
            }
            if escaped {
                escaped = false;
                continue;
            }
            if b == b'\\' {
                escaped = true;
            } else if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
                if depth == 0 {
                    let sz = scanned + (i as u64) + 1;
                    return if sz >= 16 { Some(sz) } else { None };
                } else if depth < 0 {
                    return None;
                }
            }
        }
        scanned += n as u64;
    }
    None
}

/// Parses RAR4 (`Rar!\x1A\x07\x00`) and RAR5 (`Rar!\x1A\x07\x01\x00`) archives by walking block headers.
fn measure_rar(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut sig = [0u8; 8];
    if reader.read_at(base, &mut sig).ok()? < 8 {
        return None;
    }

    if &sig[0..7] == b"Rar!\x1A\x07\x00" {
        // RAR4 block walk
        let mut pos = 7u64;
        let mut bhdr = [0u8; 11];
        for _ in 0..65536 {
            if pos + 7 > max_len || reader.read_at(base + pos, &mut bhdr[..7]).ok()? < 7 {
                break;
            }
            let btype = bhdr[2];
            let flags = u16::from_le_bytes([bhdr[3], bhdr[4]]);
            let hsize = u16::from_le_bytes([bhdr[5], bhdr[6]]) as u64;
            if hsize < 7 {
                break;
            }
            let add_size = if (flags & 0x8000) != 0 || btype == 0x74 {
                if pos + 11 > max_len || reader.read_at(base + pos, &mut bhdr).ok()? < 11 {
                    break;
                }
                u32::from_le_bytes(bhdr[7..11].try_into().unwrap()) as u64
            } else {
                0
            };
            let next = pos.checked_add(hsize)?.checked_add(add_size)?;
            if next > max_len {
                break;
            }
            pos = next;
            if btype == 0x7B {
                // End-of-archive block!
                return Some(pos);
            }
        }
        None
    } else if &sig[0..8] == b"Rar!\x1A\x07\x01\x00" {
        // RAR5 vint-based block walk
        let mut pos = 8u64;
        let mut raw = [0u8; 32];
        for _ in 0..65536 {
            if pos + 7 > max_len {
                break;
            }
            let n = reader.read_at(base + pos, &mut raw).ok()?;
            if n < 7 {
                break;
            }
            // Skip 4-byte CRC32
            let (hdr_size, w1) = read_rar5_vint(&raw[4..n])?;
            let hdr_start = 4 + w1;
            let (htype, w2) = read_rar5_vint(&raw[hdr_start..n])?;
            let (hflags, w3) = read_rar5_vint(&raw[hdr_start + w2..n])?;
            let mut cur = hdr_start + w2 + w3;
            if (hflags & 0x0001) != 0 {
                // extra area size
                let (_, we) = read_rar5_vint(&raw[cur..n])?;
                cur += we;
            }
            let data_size = if (hflags & 0x0002) != 0 {
                let (ds, _) = read_rar5_vint(&raw[cur..n])?;
                ds
            } else {
                0
            };
            let next = pos
                .checked_add(4)?
                .checked_add(w1 as u64)?
                .checked_add(hdr_size)?
                .checked_add(data_size)?;
            if next > max_len || hdr_size == 0 {
                break;
            }
            pos = next;
            if htype == 5 {
                // RAR5 End-of-Archive header!
                return Some(pos);
            }
        }
        None
    } else {
        None
    }
}

fn read_rar5_vint(buf: &[u8]) -> Option<(u64, usize)> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for (i, &b) in buf.iter().take(10).enumerate() {
        val |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((val, i + 1));
        }
        shift += 7;
    }
    None
}

/// Walks Ogg container pages (`OggS`) until End-of-Stream page flag (`header_type & 0x04`).
fn measure_ogg(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 0u64;
    let mut page_hdr = [0u8; 27];
    let mut seg_tbl = [0u8; 255];
    let mut pages = 0u32;

    while pos + 27 <= max_len && pages < 65536 {
        if reader.read_at(base + pos, &mut page_hdr).ok()? < 27 {
            break;
        }
        if &page_hdr[0..4] != b"OggS" || page_hdr[4] != 0 {
            break;
        }
        let header_type = page_hdr[5];
        let seg_count = page_hdr[26] as usize;
        if pos + 27 + (seg_count as u64) > max_len {
            break;
        }
        if seg_count > 0 && reader.read_at(base + pos + 27, &mut seg_tbl[..seg_count]).ok()? < seg_count {
            break;
        }
        let body_len: u64 = seg_tbl[..seg_count].iter().map(|&b| b as u64).sum();
        let next = pos + 27 + (seg_count as u64) + body_len;
        if next > max_len {
            break;
        }
        pos = next;
        pages += 1;
        if (header_type & 0x04) != 0 && pages >= 2 {
            return Some(pos);
        }
    }
    None
}

/// Parses FLAC metadata blocks (`fLaC`) and walks valid FLAC audio frames.
fn measure_flac(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 4u64;
    let mut mb_hdr = [0u8; 4];
    let mut saw_streaminfo = false;
    let mut total_samples = 0u64;
    let mut sample_rate = 0u64;

    for _ in 0..128 {
        if pos + 4 > max_len || reader.read_at(base + pos, &mut mb_hdr).ok()? < 4 {
            return None;
        }
        let is_last = (mb_hdr[0] & 0x80) != 0;
        let btype = mb_hdr[0] & 0x7F;
        let blen = u32::from_be_bytes([0, mb_hdr[1], mb_hdr[2], mb_hdr[3]]) as u64;
        if btype == 0 && blen >= 34 {
            let mut si = [0u8; 34];
            if reader.read_at(base + pos + 4, &mut si).ok()? == 34 {
                saw_streaminfo = true;
                sample_rate = (((si[10] as u64) << 12)
                    | ((si[11] as u64) << 4)
                    | ((si[12] as u64) >> 4)) as u64;
                total_samples = ((((si[13] & 0x0F) as u64) << 32)
                    | ((si[14] as u64) << 24)
                    | ((si[15] as u64) << 16)
                    | ((si[16] as u64) << 8)
                    | (si[17] as u64)) as u64;
            }
        }
        pos = pos.checked_add(4)?.checked_add(blen)?;
        if pos > max_len {
            return None;
        }
        if is_last {
            break;
        }
    }

    if !saw_streaminfo || sample_rate == 0 {
        return None;
    }
    // Check first audio frame sync (FF F8 or FF F9)
    let mut sync = [0u8; 2];
    if reader.read_at(base + pos, &mut sync).ok()? < 2 || sync[0] != 0xFF || (sync[1] & 0xFE) != 0xF8 {
        return None;
    }

    // Estimate upper bound from stream duration (~1.2 Mbps typical FLAC ceiling) and stop at
    // the FIRST run of 1024 consecutive zero bytes after audio frames so we never swallow adjacent files!
    let est_secs = (total_samples / sample_rate).max(1);
    let est_size = (pos + est_secs.saturating_mul(160_000)).min(max_len);
    let mut buf = vec![0u8; 64 * 1024];
    let mut scanned = pos;
    let mut last_nonzero = pos + 2;
    let mut zero_run = 0usize;
    'scan: while scanned < est_size {
        let want = (est_size - scanned).min(buf.len() as u64) as usize;
        let n = reader.read_at(base + scanned, &mut buf[..want]).ok()?;
        if n == 0 {
            break;
        }
        for (i, &b) in buf[..n].iter().enumerate() {
            if b == 0 {
                zero_run += 1;
                if zero_run >= 1024 && last_nonzero > pos + 16 {
                    break 'scan;
                }
            } else {
                zero_run = 0;
                last_nonzero = scanned + (i as u64) + 1;
            }
        }
        scanned += n as u64;
    }

    if last_nonzero > pos + 16 {
        Some(last_nonzero)
    } else {
        None
    }
}

/// Parses MP3 starting with ID3v2 tag followed by contiguous MPEG-1 Layer III frames.
fn measure_mp3(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut id3 = [0u8; 10];
    if reader.read_at(base, &mut id3).ok()? < 10 {
        return None;
    }
    // Syncsafe 28-bit ID3v2 tag size
    if (id3[6] | id3[7] | id3[8] | id3[9]) & 0x80 != 0 {
        return None;
    }
    let tag_size = (((id3[6] as u64) << 21)
        | ((id3[7] as u64) << 14)
        | ((id3[8] as u64) << 7)
        | (id3[9] as u64))
        + 10;
    let mut pos = tag_size;
    if pos + 4 > max_len {
        return None;
    }

    // MPEG1 Layer III bitrates (kbps) & sample rates (Hz)
    const BITRATES_V1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const RATES_V1: [u32; 4] = [44100, 48000, 32000, 0];

    let mut fhdr = [0u8; 4];
    let mut valid_frames = 0u32;
    while pos + 4 <= max_len && valid_frames < 200_000 {
        if reader.read_at(base + pos, &mut fhdr).ok()? < 4 {
            break;
        }
        if fhdr[0] != 0xFF || (fhdr[1] & 0xE0) != 0xE0 {
            // Check optional ID3v1 128-byte footer ("TAG")
            if &fhdr[0..3] == b"TAG" && pos + 128 <= max_len {
                pos += 128;
            }
            break;
        }
        let ver = (fhdr[1] >> 3) & 0x03;
        let layer = (fhdr[1] >> 1) & 0x03;
        let br_idx = ((fhdr[2] >> 4) & 0x0F) as usize;
        let sr_idx = ((fhdr[2] >> 2) & 0x03) as usize;
        let pad = ((fhdr[2] >> 1) & 0x01) as u64;

        // Focus on MPEG1 Layer III (ver == 3, layer == 1)
        if ver != 3 || layer != 1 {
            break;
        }
        let br = BITRATES_V1_L3[br_idx] as u64;
        let sr = RATES_V1[sr_idx] as u64;
        if br == 0 || sr == 0 {
            break;
        }
        let frame_len = (144_000 * br) / sr + pad;
        if frame_len < 24 || pos + frame_len > max_len {
            break;
        }
        pos += frame_len;
        valid_frames += 1;
    }

    if valid_frames >= 3 {
        Some(pos)
    } else {
        None
    }
}

pub(super) fn find_footer_pattern(
    reader: &dyn RawReader,
    base: u64,
    max_len: u64,
    pattern: &[u8],
    include_pattern: bool,
) -> Option<u64> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut scanned = 0u64;
    let plen = pattern.len();

    while scanned < max_len {
        let want = (max_len - scanned).min(buf.len() as u64) as usize;
        let n = reader.read_at(base + scanned, &mut buf[..want]).ok()?;
        if n < plen {
            break;
        }
        if let Some(idx) = buf[..n].windows(plen).position(|w| w == pattern) {
            let end = scanned + (idx as u64) + if include_pattern { plen as u64 } else { 0 };
            return Some(end);
        }
        if n < want {
            break;
        }
        scanned += (n - plen + 1) as u64;
    }
    None
}
