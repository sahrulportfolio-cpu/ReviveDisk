pub mod bitmap;
pub mod bpb;
pub mod datarun;
pub mod lznt1;
pub mod mft;

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::fs::ntfs::bitmap::ClusterBitmap;
use crate::fs::ntfs::bpb::NtfsBootSector;
use crate::fs::ntfs::lznt1::decompress_lznt1;
use crate::fs::ntfs::mft::{
    apply_mft_fixup, filetime_to_unix_secs, parse_mft_record, ParsedData, ParsedDataExtent,
};
use crate::io::RawReader;
use crate::types::{
    DataLocation, DataRun, FileCategory, IntegrityStatus, InternalEntry, RecoveredEntry,
    RecoveryChance, ScanProgress,
};

#[derive(Debug, Clone)]
struct DirNode {
    name: String,
    parent: u64,
}

#[derive(Debug, Clone)]
struct PendingFile {
    mft_record: u64,
    name: String,
    parent_record: u64,
    is_deleted: bool,
    created_unix: Option<i64>,
    modified_unix: Option<i64>,
    fn_real_size: u64,
    data: Option<ParsedData>,
}

/// Complete scanned NTFS session holding volume metadata, MFT layout, and discovered entries.
#[derive(Serialize, Deserialize)]
pub struct NtfsScanSession {
    pub boot: NtfsBootSector,
    pub mft_runs: Vec<DataRun>,
    pub total_mft_records: u64,
    pub entries: Vec<InternalEntry>,
    pub entries_by_id: HashMap<u64, usize>,
    pub deleted_count: usize,
    pub active_count: usize,
    pub elapsed_ms: u64,
}

impl NtfsScanSession {
    /// Reads raw MFT record `record_index` (with USA fixup applied) from the volume.
    pub fn read_mft_record(&self, reader: &dyn RawReader, record_index: u64) -> Result<Vec<u8>> {
        let rec_size = self.boot.mft_record_size;
        let byte_in_mft = record_index.saturating_mul(rec_size as u64);
        let mut buf = vec![0u8; rec_size];
        read_from_runs(
            reader,
            &self.mft_runs,
            self.boot.cluster_size,
            byte_in_mft,
            &mut buf,
        )?;
        let _ = apply_mft_fixup(&mut buf);
        Ok(buf)
    }

    /// Random-access read inside a single entry starting at `file_offset` (used by fast integrity validator).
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
        let avail_len = (total_size - file_offset).min(buf.len() as u64) as usize;
        let out = &mut buf[..avail_len];

        match &entry.data_location {
            DataLocation::Empty => Ok(0),
            DataLocation::Resident {
                mft_record_index,
                data_offset_in_record,
                length,
            } => {
                let rec = self.read_mft_record(reader, *mft_record_index)?;
                let start = file_offset as usize;
                if start >= *length {
                    return Ok(0);
                }
                let take = (*length - start).min(avail_len);
                let src_start = data_offset_in_record + start;
                if src_start + take > rec.len() {
                    return Err(RecoveryError::InvalidStructure(
                        "Resident data melewati batas MFT record".into(),
                    ));
                }
                out[..take].copy_from_slice(&rec[src_start..src_start + take]);
                Ok(take)
            }
            DataLocation::NonResident {
                runs,
                real_size,
                initialized_size,
                is_compressed,
                compression_unit_clusters,
                ..
            } => {
                if *is_compressed && *compression_unit_clusters > 0 {
                    // For compressed files, decompress the prefix/unit covering file_offset
                    let max_need = (file_offset + avail_len as u64).min(*real_size) as usize;
                    if max_need <= 8 * 1024 * 1024 {
                        let mut full = Vec::new();
                        let _ = stream_compressed_runs(
                            reader,
                            runs,
                            self.boot.cluster_size,
                            *compression_unit_clusters,
                            max_need as u64,
                            &mut full,
                        )?;
                        let s = (file_offset as usize).min(full.len());
                        let take = (full.len() - s).min(avail_len);
                        out[..take].copy_from_slice(&full[s..s + take]);
                        return Ok(take);
                    }
                }

                let init_size = if *initialized_size == 0 && *real_size > 0 {
                    *real_size
                } else {
                    (*initialized_size).min(*real_size)
                };

                out.fill(0);
                if file_offset < init_size {
                    let valid_len = (init_size - file_offset).min(avail_len as u64) as usize;
                    read_from_runs(
                        reader,
                        runs,
                        self.boot.cluster_size,
                        file_offset,
                        &mut out[..valid_len],
                    )?;
                }
                Ok(avail_len)
            }
        }
    }

    /// Reads up to `max_bytes` of a recovered entry into memory (used for safe Preview).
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
        let total_size = self.entries[idx].public.size;
        let want = (total_size as usize).min(max_bytes);
        if want == 0 {
            return Ok((Vec::new(), total_size));
        }

        let mut out = vec![0u8; want];
        let n = self.read_entry_at(reader, entry_id, 0, &mut out)?;
        out.truncate(n);
        Ok((out, total_size))
    }

    /// Streams the complete recovered file directly to `writer` (constant ~1 MiB RAM usage).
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

        match &entry.data_location {
            DataLocation::Empty => Ok(0),
            DataLocation::Resident {
                mft_record_index,
                data_offset_in_record,
                length,
            } => {
                let rec = self.read_mft_record(reader, *mft_record_index)?;
                if *data_offset_in_record + *length > rec.len() {
                    return Err(RecoveryError::InvalidStructure(
                        "Resident data melewati batas MFT record".into(),
                    ));
                }
                writer.write_all(&rec[*data_offset_in_record..*data_offset_in_record + *length])?;
                Ok(*length as u64)
            }
            DataLocation::NonResident {
                runs,
                real_size,
                initialized_size,
                is_compressed,
                compression_unit_clusters,
                ..
            } => {
                if *is_compressed && *compression_unit_clusters > 0 {
                    return stream_compressed_runs(
                        reader,
                        runs,
                        self.boot.cluster_size,
                        *compression_unit_clusters,
                        *real_size,
                        writer,
                    );
                }

                let mut remaining = *real_size;
                let mut written_total = 0u64;
                let init_size = if *initialized_size == 0 && *real_size > 0 {
                    *real_size
                } else {
                    (*initialized_size).min(*real_size)
                };

                const BUF_SIZE: usize = 1024 * 1024; // 1 MiB streaming buffer
                let mut buf = vec![0u8; BUF_SIZE];
                let zero_buf = vec![0u8; BUF_SIZE];

                for run in runs {
                    if remaining == 0 {
                        break;
                    }
                    let mut run_bytes = run.cluster_count.saturating_mul(self.boot.cluster_size);
                    let mut run_offset = 0u64;

                    while run_bytes > 0 && remaining > 0 {
                        let step = remaining.min(run_bytes).min(BUF_SIZE as u64) as usize;

                        if written_total >= init_size || run.lcn.is_none() {
                            writer.write_all(&zero_buf[..step])?;
                        } else {
                            let disk_off = run
                                .lcn
                                .unwrap()
                                .saturating_mul(self.boot.cluster_size)
                                .saturating_add(run_offset);
                            let n = reader.read_at(disk_off, &mut buf[..step])?;
                            if n < step {
                                buf[n..step].fill(0);
                            }
                            if written_total + (step as u64) > init_size {
                                let valid_part = (init_size - written_total) as usize;
                                buf[valid_part..step].fill(0);
                            }
                            writer.write_all(&buf[..step])?;
                        }

                        written_total += step as u64;
                        remaining -= step as u64;
                        run_bytes -= step as u64;
                        run_offset += step as u64;
                    }
                }

                // If real_size exceeded total run length, zero-fill remainder
                while remaining > 0 {
                    let step = remaining.min(BUF_SIZE as u64) as usize;
                    writer.write_all(&zero_buf[..step])?;
                    written_total += step as u64;
                    remaining -= step as u64;
                }

                Ok(written_total)
            }
        }
    }

    /// Returns the starting physical byte offsets (within the partition) of all non-resident files
    /// so Combined Scan can deduplicate Deep Scan hits against Quick Scan entries.
    pub fn covered_start_offsets(&self) -> Vec<u64> {
        let csize = self.boot.cluster_size;
        let mut offsets = Vec::new();
        for item in &self.entries {
            if let DataLocation::NonResident { runs, .. } = &item.data_location {
                if let Some(first_lcn) = runs.first().and_then(|r| r.lcn) {
                    offsets.push(first_lcn.saturating_mul(csize));
                }
            }
        }
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }
}

/// Streams an NTFS LZNT1-compressed file unit-by-unit (`compression_unit_clusters` clusters per unit).
fn stream_compressed_runs<W: Write>(
    reader: &dyn RawReader,
    runs: &[DataRun],
    cluster_size: u64,
    cu_clusters: u64,
    real_size: u64,
    writer: &mut W,
) -> Result<u64> {
    let cu = cu_clusters.max(1);
    let cu_bytes = cu.saturating_mul(cluster_size) as usize;
    let mut written = 0u64;

    // Expand runs into per-unit slices of (Option<lcn>, count) summing to `cu` clusters each
    let mut run_idx = 0usize;
    let mut run_consumed = 0u64;

    while written < real_size && run_idx < runs.len() {
        let mut unit_needed = cu;
        let mut unit_parts: Vec<(Option<u64>, u64)> = Vec::new();

        while unit_needed > 0 && run_idx < runs.len() {
            let r = &runs[run_idx];
            let avail = r.cluster_count.saturating_sub(run_consumed);
            if avail == 0 {
                run_idx += 1;
                run_consumed = 0;
                continue;
            }
            let take = avail.min(unit_needed);
            let lcn = r.lcn.map(|base| base + run_consumed);
            unit_parts.push((lcn, take));
            run_consumed += take;
            unit_needed -= take;
            if run_consumed >= r.cluster_count {
                run_idx += 1;
                run_consumed = 0;
            }
        }

        let alloc_clusters: u64 = unit_parts
            .iter()
            .filter(|(lcn, _)| lcn.is_some())
            .map(|(_, c)| *c)
            .sum();
        let remaining = (real_size - written) as usize;
        let out_want = remaining.min(cu_bytes);

        if alloc_clusters == 0 {
            // Pure sparse unit -> zeros
            let zeros = vec![0u8; out_want];
            writer.write_all(&zeros)?;
            written += out_want as u64;
        } else if alloc_clusters >= cu {
            // Stored uncompressed
            let mut raw = vec![0u8; cu_bytes];
            let mut dst = 0usize;
            for (lcn_opt, cnt) in &unit_parts {
                let len = (*cnt * cluster_size) as usize;
                if let Some(lcn) = lcn_opt {
                    let _ = reader.read_at(lcn * cluster_size, &mut raw[dst..dst + len])?;
                }
                dst += len;
            }
            writer.write_all(&raw[..out_want])?;
            written += out_want as u64;
        } else {
            // Compressed unit: read allocated clusters and LZNT1-decompress
            let comp_bytes = (alloc_clusters * cluster_size) as usize;
            let mut comp_buf = vec![0u8; comp_bytes];
            let mut dst = 0usize;
            for (lcn_opt, cnt) in &unit_parts {
                if let Some(lcn) = lcn_opt {
                    let len = (*cnt * cluster_size) as usize;
                    let _ = reader.read_at(lcn * cluster_size, &mut comp_buf[dst..dst + len])?;
                    dst += len;
                }
            }
            let mut decomp = decompress_lznt1(&comp_buf, out_want);
            if decomp.len() < out_want {
                decomp.resize(out_want, 0);
            }
            writer.write_all(&decomp[..out_want])?;
            written += out_want as u64;
        }
    }

    if written < real_size {
        let mut left = real_size - written;
        let zeros = vec![0u8; 65536];
        while left > 0 {
            let step = left.min(zeros.len() as u64) as usize;
            writer.write_all(&zeros[..step])?;
            written += step as u64;
            left -= step as u64;
        }
    }

    Ok(written)
}

/// Helper to read `buf.len()` bytes starting at virtual byte offset `v_offset` across NTFS data runs.
fn read_from_runs(
    reader: &dyn RawReader,
    runs: &[DataRun],
    cluster_size: u64,
    v_offset: u64,
    buf: &mut [u8],
) -> Result<()> {
    let mut target_off = v_offset;
    let mut out_pos = 0usize;
    let mut cur_vbyte = 0u64;

    for run in runs {
        if out_pos >= buf.len() {
            break;
        }
        let run_len = run.cluster_count.saturating_mul(cluster_size);
        let run_end = cur_vbyte.saturating_add(run_len);

        if target_off < run_end {
            let offset_in_run = target_off - cur_vbyte;
            let avail = (run_end - target_off).min((buf.len() - out_pos) as u64) as usize;

            match run.lcn {
                Some(lcn) => {
                    let disk_off = lcn
                        .saturating_mul(cluster_size)
                        .saturating_add(offset_in_run);
                    let n = reader.read_at(disk_off, &mut buf[out_pos..out_pos + avail])?;
                    if n < avail {
                        buf[out_pos + n..out_pos + avail].fill(0);
                    }
                }
                None => {
                    buf[out_pos..out_pos + avail].fill(0);
                }
            }

            out_pos += avail;
            target_off += avail as u64;
        }

        cur_vbyte = run_end;
    }

    if out_pos < buf.len() {
        buf[out_pos..].fill(0);
    }

    Ok(())
}

/// Parses a Windows Recycle Bin `$Ixxxxxx.ext` metadata file to recover original filename & full path.
/// Supports both Version 1 (Vista/7/8, 544 bytes) and Version 2 (Windows 10/11, variable length).
pub fn parse_recycle_i_metadata(raw: &[u8]) -> Option<(String, String, Option<i64>)> {
    if raw.len() < 28 {
        return None;
    }
    let version = u64::from_le_bytes(raw[0..8].try_into().ok()?);
    let deleted_ft = u64::from_le_bytes(raw[16..24].try_into().ok()?);
    let deleted_unix = filetime_to_unix_secs(deleted_ft);

    let utf16_slice = if version == 2 {
        let char_count = u32::from_le_bytes(raw[24..28].try_into().ok()?) as usize;
        if char_count == 0 || char_count > 4096 {
            return None;
        }
        let byte_end = (28 + char_count * 2).min(raw.len());
        &raw[28..byte_end]
    } else if version == 1 {
        let byte_end = raw.len().min(544);
        &raw[24..byte_end]
    } else {
        return None;
    };

    let mut units = Vec::with_capacity(utf16_slice.len() / 2);
    for pair in utf16_slice.chunks_exact(2) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if ch == 0 {
            break;
        }
        units.push(ch);
    }
    if units.is_empty() {
        return None;
    }

    let orig_full_path = String::from_utf16_lossy(&units).trim().to_string();
    if orig_full_path.is_empty() {
        return None;
    }

    let orig_name = orig_full_path
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&orig_full_path)
        .to_string();

    Some((orig_name, orig_full_path, deleted_unix))
}

/// Performs a full NTFS Quick Scan: reads BPB, decodes fragmented `$MFT` runs, loads `$Bitmap`,
/// streams all MFT records with Pause/Resume/Cancel support, restores original Recycle Bin `$I* -> $R*`
/// filenames, checks cluster-run completeness & EFS encryption, and computes `$Bitmap` recovery chance.
pub fn scan_ntfs<F>(
    reader: &Arc<dyn RawReader>,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<NtfsScanSession>
where
    F: FnMut(ScanProgress),
{
    let start_time = Instant::now();

    // 1. Read & parse NTFS Boot Sector (BPB)
    let mut boot_buf = [0u8; 512];
    let n = reader.read_at(0, &mut boot_buf)?;
    if n < 512 {
        return Err(RecoveryError::InvalidStructure(
            "Gagal membaca boot sector NTFS".into(),
        ));
    }
    let boot = NtfsBootSector::parse(&boot_buf)?;

    // 2. Read MFT Record #0 (`$MFT`) to obtain the complete (possibly fragmented) data run list of `$MFT`
    let mut rec0 = vec![0u8; boot.mft_record_size];
    reader.read_at(boot.mft_byte_offset(), &mut rec0)?;
    let parsed_mft0 = parse_mft_record(0, &mut rec0).ok_or_else(|| {
        RecoveryError::InvalidStructure("Record $MFT #0 tidak valid atau rusak".into())
    })?;

    let (mft_runs, mft_real_size) = match parsed_mft0.unnamed_data {
        Some(ParsedData::NonResident(ext)) if !ext.runs.is_empty() => (ext.runs, ext.real_size),
        _ => {
            return Err(RecoveryError::InvalidStructure(
                "Atribut $DATA pada $MFT #0 tidak ditemukan".into(),
            ));
        }
    };

    let mft_total_bytes: u64 = if mft_real_size > 0 {
        mft_real_size
    } else {
        mft_runs
            .iter()
            .map(|r| r.cluster_count.saturating_mul(boot.cluster_size))
            .sum()
    };
    let total_records = mft_total_bytes / (boot.mft_record_size as u64);

    on_progress(ScanProgress {
        phase: "Membaca $Bitmap untuk analisis peluang recovery...".into(),
        scanned_records: 0,
        total_records,
        found_deleted: 0,
        found_active: 0,
        percent: 1.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    // 3. Load $Bitmap (MFT record #6) for cluster allocation health evaluation
    let bitmap = load_volume_bitmap(reader.as_ref(), &boot, &mft_runs);

    // 4. Stream through ALL $MFT runs sequentially in large aligned chunks (2 MiB)
    let mut dirs: HashMap<u64, DirNode> = HashMap::new();
    let mut pending_files: Vec<PendingFile> = Vec::new();
    let mut extension_extents: HashMap<u64, Vec<ParsedDataExtent>> = HashMap::new();
    // Recycle Bin `$Ixxxxxx` metadata cache keyed by `(parent_dir_record, suffix_lower)`
    // plus a suffix-only fallback in case the parent `$Recycle.Bin\S-1-5-...` folder was orphaned/reused.
    let mut recycle_i_map: HashMap<(u64, String), (String, String, Option<i64>)> = HashMap::new();
    let mut recycle_i_by_suffix: HashMap<String, (String, String, Option<i64>)> = HashMap::new();

    let rec_size = boot.mft_record_size;
    let chunk_records = (2 * 1024 * 1024 / rec_size).max(64);
    let mut chunk_buf = vec![0u8; chunk_records * rec_size];

    let mut current_record_idx = 0u64;
    let mut found_deleted = 0u64;
    let mut found_active = 0u64;
    let mut last_report_record = 0u64;

    for run in &mft_runs {
        control.check()?;

        let run_bytes = run.cluster_count.saturating_mul(boot.cluster_size);
        let run_records = run_bytes / (rec_size as u64);

        let Some(start_lcn) = run.lcn else {
            current_record_idx += run_records;
            continue;
        };

        let run_disk_base = start_lcn.saturating_mul(boot.cluster_size);
        let mut offset_in_run_recs = 0u64;

        while offset_in_run_recs < run_records && current_record_idx < total_records {
            control.check()?;

            let batch_recs = (run_records - offset_in_run_recs)
                .min(total_records - current_record_idx)
                .min(chunk_records as u64) as usize;
            let batch_bytes = batch_recs * rec_size;
            let disk_off = run_disk_base + offset_in_run_recs * (rec_size as u64);

            let read_n = reader.read_at(disk_off, &mut chunk_buf[..batch_bytes])?;
            let valid_recs = read_n / rec_size;

            for i in 0..valid_recs {
                let rec_idx = current_record_idx + i as u64;
                let slice = &mut chunk_buf[i * rec_size..(i + 1) * rec_size];
                let Some(parsed) = parse_mft_record(rec_idx, slice) else {
                    continue;
                };

                // Handle extension MFT record (belongs to a fragmented base record)
                if parsed.base_record != 0 {
                    if let Some(ParsedData::NonResident(ext)) = parsed.unnamed_data {
                        extension_extents
                            .entry(parsed.base_record)
                            .or_default()
                            .push(ext);
                    }
                    continue;
                }

                // Skip NTFS system metafiles (0..23), EXCEPT record #5 (Root Directory ".")
                if rec_idx == 5 {
                    dirs.insert(
                        5,
                        DirNode {
                            name: String::new(),
                            parent: 5,
                        },
                    );
                    continue;
                }
                if rec_idx < 24 {
                    continue;
                }

                let Some(fn_attr) = parsed.file_name.clone() else {
                    continue;
                };

                // Record directories (both active and deleted!) so we can reconstruct full paths
                if parsed.is_directory() {
                    dirs.insert(
                        rec_idx,
                        DirNode {
                            name: fn_attr.name,
                            parent: fn_attr.parent_record,
                        },
                    );
                    continue;
                }

                // Skip system metafiles starting with '$' in root directory (e.g. $Extend entries)
                if fn_attr.name.starts_with('$') && fn_attr.parent_record == 5 {
                    continue;
                }

                // Capture Windows Recycle Bin `$Ixxxxxx.ext` metadata right from MFT buffer (zero extra seek!)
                if fn_attr.name.len() > 2
                    && (fn_attr.name.starts_with("$I") || fn_attr.name.starts_with("$i"))
                {
                    let suffix = fn_attr.name[2..].to_ascii_lowercase();
                    let raw_meta_opt: Option<Vec<u8>> = match &parsed.unnamed_data {
                        Some(ParsedData::Resident {
                            offset_in_record,
                            length,
                        }) if *offset_in_record + *length <= slice.len() => {
                            Some(slice[*offset_in_record..*offset_in_record + *length].to_vec())
                        }
                        Some(ParsedData::NonResident(ext)) if ext.real_size <= 4096 => {
                            let sz = (ext.real_size as usize).min(1024);
                            let mut tmp = vec![0u8; sz];
                            if read_from_runs(reader.as_ref(), &ext.runs, boot.cluster_size, 0, &mut tmp).is_ok() {
                                Some(tmp)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(raw_meta) = raw_meta_opt {
                        if let Some(decoded) = parse_recycle_i_metadata(&raw_meta) {
                            recycle_i_by_suffix
                                .entry(suffix.clone())
                                .or_insert_with(|| decoded.clone());
                            recycle_i_map.insert((fn_attr.parent_record, suffix), decoded);
                        }
                    }
                }

                let is_deleted = !parsed.is_in_use();
                if is_deleted {
                    found_deleted += 1;
                } else {
                    found_active += 1;
                }

                pending_files.push(PendingFile {
                    mft_record: rec_idx,
                    name: fn_attr.name,
                    parent_record: fn_attr.parent_record,
                    is_deleted,
                    created_unix: parsed.created_unix,
                    modified_unix: parsed.modified_unix,
                    fn_real_size: fn_attr.real_size,
                    data: parsed.unnamed_data,
                });
            }

            current_record_idx += batch_recs as u64;
            offset_in_run_recs += batch_recs as u64;

            if current_record_idx - last_report_record >= 2048 || current_record_idx >= total_records
            {
                last_report_record = current_record_idx;
                let pct = if total_records > 0 {
                    ((current_record_idx as f32 / total_records as f32) * 90.0).min(90.0)
                } else {
                    90.0
                };
                on_progress(ScanProgress {
                    phase: format!(
                        "Memindai Master File Table ({} / {} record)...",
                        current_record_idx, total_records
                    ),
                    scanned_records: current_record_idx,
                    total_records,
                    found_deleted,
                    found_active,
                    percent: pct,
                    elapsed_ms: start_time.elapsed().as_millis() as u64,
                });
            }
        }
    }

    on_progress(ScanProgress {
        phase: "Merekonstruksi struktur folder, nama Recycle Bin & menghitung peluang recovery..."
            .into(),
        scanned_records: total_records,
        total_records,
        found_deleted,
        found_active,
        percent: 94.0,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    });

    // 5. Merge extension extents, resolve directory paths + Recycle Bin names, compute health
    let mut entries = Vec::with_capacity(pending_files.len());
    let mut entries_by_id = HashMap::with_capacity(pending_files.len());
    let mut final_deleted = 0usize;
    let mut final_active = 0usize;

    for (idx, pf) in pending_files.into_iter().enumerate() {
        let entry_id = (idx as u64) + 1;
        let mut display_name = pf.name.clone();
        let mut full_path = reconstruct_path(&dirs, pf.parent_record, &pf.name);
        let mut modified_unix = pf.modified_unix;

        // Resolve original filename & path for Recycle Bin `$Rxxxxxx.ext` entries via paired `$Ixxxxxx.ext`!
        // Works even when the parent `$Recycle.Bin\S-1-5-...` folder became orphaned.
        // Formats full_path as `\$Recycle.Bin\<orig_rel_path>` so preserving folder structure on recovery
        // keeps the exact original filename & file extension intact!
        if pf.name.len() > 2 && (pf.name.starts_with("$R") || pf.name.starts_with("$r")) {
            let suffix = pf.name[2..].to_ascii_lowercase();
            let resolved = recycle_i_map
                .get(&(pf.parent_record, suffix.clone()))
                .or_else(|| recycle_i_by_suffix.get(&suffix));
            if let Some((orig_name, orig_path, deleted_unix)) = resolved {
                display_name = orig_name.clone();
                let norm = orig_path.replace('/', "\\");
                let rel_orig = if norm.len() >= 2 && norm.as_bytes()[1] == b':' {
                    norm[2..].trim_start_matches('\\')
                } else {
                    norm.trim_start_matches('\\')
                };
                full_path = if rel_orig.is_empty() {
                    format!("\\$Recycle.Bin\\{orig_name}")
                } else {
                    format!("\\$Recycle.Bin\\{rel_orig}")
                };
                if let Some(del_ts) = *deleted_unix {
                    modified_unix = Some(del_ts);
                }
            }
        }

        let extension = display_name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        let category = FileCategory::from_extension(&extension);

        // Assemble DataLocation (including any extension MFT extents sorted by lowest_vcn)
        let extra_extents = extension_extents.remove(&pf.mft_record);
        let (data_location, size, is_resident) = match (pf.data, extra_extents) {
            (
                Some(ParsedData::Resident {
                    offset_in_record,
                    length,
                }),
                _,
            ) => (
                DataLocation::Resident {
                    mft_record_index: pf.mft_record,
                    data_offset_in_record: offset_in_record,
                    length,
                },
                length as u64,
                true,
            ),
            (Some(ParsedData::NonResident(mut base_ext)), extras) => {
                if let Some(mut exts) = extras {
                    exts.push(base_ext);
                    exts.sort_by_key(|e| e.lowest_vcn);
                    let real_size = exts
                        .iter()
                        .find(|e| e.lowest_vcn == 0)
                        .map(|e| e.real_size)
                        .unwrap_or(pf.fn_real_size);
                    let init_size = exts
                        .iter()
                        .find(|e| e.lowest_vcn == 0)
                        .map(|e| e.initialized_size)
                        .unwrap_or(real_size);
                    let is_comp = exts.iter().any(|e| e.is_compressed);
                    let is_enc = exts.iter().any(|e| e.is_encrypted);
                    let cu_clusters = exts
                        .iter()
                        .map(|e| e.compression_unit_clusters)
                        .max()
                        .unwrap_or(0);
                    let merged_runs: Vec<DataRun> =
                        exts.into_iter().flat_map(|e| e.runs).collect();
                    (
                        DataLocation::NonResident {
                            runs: merged_runs,
                            real_size,
                            initialized_size: init_size,
                            is_compressed: is_comp,
                            is_encrypted: is_enc,
                            compression_unit_clusters: cu_clusters,
                        },
                        real_size,
                        false,
                    )
                } else {
                    let sz = if base_ext.real_size > 0 {
                        base_ext.real_size
                    } else {
                        pf.fn_real_size
                    };
                    if base_ext.real_size == 0 {
                        base_ext.real_size = sz;
                    }
                    (
                        DataLocation::NonResident {
                            runs: base_ext.runs,
                            real_size: base_ext.real_size,
                            initialized_size: base_ext.initialized_size,
                            is_compressed: base_ext.is_compressed,
                            is_encrypted: base_ext.is_encrypted,
                            compression_unit_clusters: base_ext.compression_unit_clusters,
                        },
                        sz,
                        false,
                    )
                }
            }
            (None, Some(mut exts)) => {
                exts.sort_by_key(|e| e.lowest_vcn);
                let real_size = exts
                    .iter()
                    .find(|e| e.lowest_vcn == 0)
                    .map(|e| e.real_size)
                    .unwrap_or(pf.fn_real_size);
                let init_size = exts
                    .iter()
                    .find(|e| e.lowest_vcn == 0)
                    .map(|e| e.initialized_size)
                    .unwrap_or(real_size);
                let is_comp = exts.iter().any(|e| e.is_compressed);
                let is_enc = exts.iter().any(|e| e.is_encrypted);
                let cu_clusters = exts
                    .iter()
                    .map(|e| e.compression_unit_clusters)
                    .max()
                    .unwrap_or(0);
                let merged_runs: Vec<DataRun> = exts.into_iter().flat_map(|e| e.runs).collect();
                (
                    DataLocation::NonResident {
                        runs: merged_runs,
                        real_size,
                        initialized_size: init_size,
                        is_compressed: is_comp,
                        is_encrypted: is_enc,
                        compression_unit_clusters: cu_clusters,
                    },
                    real_size,
                    false,
                )
            }
            (None, None) => (DataLocation::Empty, pf.fn_real_size, false),
        };

        // Calculate recovery health via $Bitmap + structural run completeness & EFS checks
        let mut integrity = IntegrityStatus::Unchecked;
        let mut integrity_note: Option<String> = None;

        let (mut recovery_chance, overwritten_clusters, total_clusters) = if !pf.is_deleted {
            (RecoveryChance::High, 0, 0)
        } else {
            match &data_location {
                DataLocation::Resident { .. } => (RecoveryChance::High, 0, 0),
                DataLocation::Empty => {
                    if size > 0 {
                        integrity = IntegrityStatus::Corrupted;
                        integrity_note = Some(
                            "Atribut $DATA hilang dari MFT — pointer data sudah terhapus"
                                .to_string(),
                        );
                        (RecoveryChance::Low, 0, 0)
                    } else {
                        (RecoveryChance::Unknown, 0, 0)
                    }
                }
                DataLocation::NonResident {
                    runs,
                    real_size,
                    is_compressed,
                    is_encrypted,
                    ..
                } => {
                    let (mut ch, ov, tot) = if let Some(bm) = &bitmap {
                        bm.evaluate_deleted_runs(runs)
                    } else {
                        let tot: u64 = runs
                            .iter()
                            .filter(|r| r.lcn.is_some())
                            .map(|r| r.cluster_count)
                            .sum();
                        (RecoveryChance::Unknown, 0, tot)
                    };

                    if *is_encrypted {
                        ch = RecoveryChance::Low;
                        integrity = IntegrityStatus::Corrupted;
                        integrity_note = Some(
                            "File terenkripsi Windows EFS (memerlukan kunci sertifikat asli)"
                                .to_string(),
                        );
                    } else if !*is_compressed && *real_size > 0 {
                        // Verify that the decoded data runs actually cover the entire real_size!
                        // If an extension MFT record was lost/reused, missing clusters would zero-pad the tail!
                        let covered_bytes: u64 = runs
                            .iter()
                            .map(|r| r.cluster_count.saturating_mul(boot.cluster_size))
                            .sum();
                        if covered_bytes < *real_size {
                            ch = RecoveryChance::Low;
                            integrity = IntegrityStatus::Corrupted;
                            integrity_note = Some(format!(
                                "Peta cluster tidak lengkap ({} / {} byte) — fragmen MFT sebagian hilang",
                                covered_bytes, real_size
                            ));
                        }
                    }

                    (ch, ov, tot)
                }
            }
        };

        if matches!(integrity, IntegrityStatus::Corrupted | IntegrityStatus::Zeroed) {
            recovery_chance = RecoveryChance::Low;
        }

        if pf.is_deleted {
            final_deleted += 1;
        } else {
            final_active += 1;
        }

        let public = RecoveredEntry {
            id: entry_id,
            mft_record: pf.mft_record,
            name: display_name,
            full_path,
            extension,
            category,
            size,
            is_deleted: pf.is_deleted,
            is_directory: false,
            is_resident,
            created_unix: pf.created_unix,
            modified_unix,
            recovery_chance,
            overwritten_clusters,
            total_clusters,
            source_method: "NTFS MFT".to_string(),
            is_system_noise: false,
            relevance_score: 0,
            integrity,
            integrity_note,
        };

        entries_by_id.insert(entry_id, entries.len());
        entries.push(InternalEntry {
            public,
            data_location,
        });
    }

    // Sort deleted files first, then High recovery chance first, then newest modified
    entries.sort_by(|a, b| {
        b.public
            .is_deleted
            .cmp(&a.public.is_deleted)
            .then_with(|| {
                chance_rank(b.public.recovery_chance).cmp(&chance_rank(a.public.recovery_chance))
            })
            .then_with(|| b.public.modified_unix.cmp(&a.public.modified_unix))
    });

    // Rebuild lookup index after sorting
    entries_by_id.clear();
    for (idx, item) in entries.iter().enumerate() {
        entries_by_id.insert(item.public.id, idx);
    }

    let elapsed_ms = start_time.elapsed().as_millis() as u64;
    on_progress(ScanProgress {
        phase: "Pemindaian selesai".into(),
        scanned_records: total_records,
        total_records,
        found_deleted: final_deleted as u64,
        found_active: final_active as u64,
        percent: 100.0,
        elapsed_ms,
    });

    Ok(NtfsScanSession {
        boot,
        mft_runs,
        total_mft_records: total_records,
        entries,
        entries_by_id,
        deleted_count: final_deleted,
        active_count: final_active,
        elapsed_ms,
    })
}

fn chance_rank(c: RecoveryChance) -> u8 {
    match c {
        RecoveryChance::High => 3,
        RecoveryChance::Medium => 2,
        RecoveryChance::Unknown => 1,
        RecoveryChance::Low => 0,
    }
}

fn reconstruct_path(dirs: &HashMap<u64, DirNode>, parent_id: u64, file_name: &str) -> String {
    let mut parts = vec![file_name.to_string()];
    let mut cur = parent_id;
    let mut depth = 0usize;
    let mut orphaned = false;

    while cur != 5 && depth < 64 {
        depth += 1;
        match dirs.get(&cur) {
            Some(node) => {
                if !node.name.is_empty() {
                    parts.push(node.name.clone());
                }
                if node.parent == cur {
                    break;
                }
                cur = node.parent;
            }
            None => {
                orphaned = true;
                break;
            }
        }
    }

    if orphaned {
        parts.push("$Orphaned".to_string());
    }
    parts.reverse();
    format!("\\{}", parts.join("\\"))
}

fn load_volume_bitmap(
    reader: &dyn RawReader,
    boot: &NtfsBootSector,
    mft_runs: &[DataRun],
) -> Option<ClusterBitmap> {
    let rec_size = boot.mft_record_size;
    let mut rec6 = vec![0u8; rec_size];
    read_from_runs(
        reader,
        mft_runs,
        boot.cluster_size,
        6 * rec_size as u64,
        &mut rec6,
    )
    .ok()?;
    let parsed = parse_mft_record(6, &mut rec6)?;

    match parsed.unnamed_data? {
        ParsedData::Resident {
            offset_in_record,
            length,
        } => {
            if offset_in_record + length <= rec6.len() {
                Some(ClusterBitmap::new(
                    rec6[offset_in_record..offset_in_record + length].to_vec(),
                ))
            } else {
                None
            }
        }
        ParsedData::NonResident(ext) => {
            let size = ext.real_size.min(64 * 1024 * 1024) as usize;
            if size == 0 {
                return None;
            }
            let mut bm_bytes = vec![0u8; size];
            read_from_runs(reader, &ext.runs, boot.cluster_size, 0, &mut bm_bytes).ok()?;
            Some(ClusterBitmap::new(bm_bytes))
        }
    }
}

/// Fast read-only loader for NTFS `$Bitmap` (MFT record #6) as an `AllocatedClusterMap`,
/// enabling Deep Scan to skip all live/active OS & application clusters.
pub fn load_ntfs_allocation_map(
    reader: &dyn RawReader,
) -> Option<crate::carver::AllocatedClusterMap> {
    let mut boot_buf = [0u8; 512];
    if reader.read_at(0, &mut boot_buf).ok()? < 512 {
        return None;
    }
    let boot = NtfsBootSector::parse(&boot_buf).ok()?;
    let mut rec0 = vec![0u8; boot.mft_record_size];
    reader.read_at(boot.mft_byte_offset(), &mut rec0).ok()?;
    let parsed0 = parse_mft_record(0, &mut rec0)?;
    let mft_runs = match parsed0.unnamed_data? {
        ParsedData::NonResident(ext) if !ext.runs.is_empty() => ext.runs,
        _ => return None,
    };
    let bm = load_volume_bitmap(reader, &boot, &mft_runs)?;
    let bits = bm.into_bytes();
    let total_clusters = (bits.len() as u64) * 8;
    Some(crate::carver::AllocatedClusterMap {
        cluster_size: boot.cluster_size,
        data_start_offset: 0,
        total_clusters,
        bits,
    })
}

#[cfg(test)]
mod recycle_tests {
    use super::*;

    #[test]
    fn parses_windows10_recycle_bin_v2_metadata() {
        let orig = r"D:\Video\Liburan_Bali_2026.mp4";
        let utf16: Vec<u16> = orig.encode_utf16().chain(std::iter::once(0)).collect();
        let mut raw = Vec::new();
        raw.extend_from_slice(&2u64.to_le_bytes()); // version 2
        raw.extend_from_slice(&22_500_000u64.to_le_bytes()); // orig size
        raw.extend_from_slice(&133_800_000_000_000_000u64.to_le_bytes()); // FILETIME
        raw.extend_from_slice(&(utf16.len() as u32).to_le_bytes());
        for ch in utf16 {
            raw.extend_from_slice(&ch.to_le_bytes());
        }

        let (name, path, ts) = parse_recycle_i_metadata(&raw).expect("Failed to parse $I v2");
        assert_eq!(name, "Liburan_Bali_2026.mp4");
        assert_eq!(path, orig);
        assert!(ts.is_some());
    }
}
