use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use base64::Engine;
use chrono::Utc;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::camera::{scan_camera_recovery, CameraScanSession};
use crate::carver::metadata::{build_smart_carved_name, extract_metadata_from_bytes};
use crate::carver::{
    scan_deep_carve, scan_deep_carve_with_alloc, AllocatedClusterMap, CarvedScanSession,
};
use crate::control::ScanControl;
use crate::error::{RecoveryError, Result};
use crate::fs::apfs_refs::{inspect_apfs, inspect_refs};
use crate::fs::exfat::{load_exfat_allocation_map, scan_exfat, ExFatScanSession};
use crate::fs::ext4::{scan_ext4, Ext4ScanSession};
use crate::fs::fat32::{load_fat32_allocation_map, scan_fat32, Fat32ScanSession};
use crate::fs::hfsplus::{scan_hfsplus, HfsPlusScanSession};
use crate::fs::ntfs::{load_ntfs_allocation_map, scan_ntfs, NtfsScanSession};
use crate::io::bitlocker::inspect_bitlocker_volume;
use crate::io::partition::{detect_partitions, sniff_partition_fs};
use crate::io::safety::{sanitize_relative_path, validate_destination_safe};
use crate::io::{open_source_reader, RawReader, SubRegionReader};
use crate::relevance::{apply_relevance_and_sort, classify_and_score_entry};
use crate::repair::{repair_audio_file, repair_document_file, repair_video_file, RepairReport};
use crate::types::{
    IntegrityStatus, PreviewPayload, RecoveredEntry, RecoveredFileResult, RecoveryChance,
    RecoveryReport, ScanMode, ScanProgress, ScanSummary, VolumeInfo,
};
use crate::validator::verify_entry_integrity;

#[derive(Serialize, Deserialize)]
pub enum FsSession {
    Ntfs(NtfsScanSession),
    Fat32(Fat32ScanSession),
    ExFat(ExFatScanSession),
    Ext4(Ext4ScanSession),
    HfsPlus(HfsPlusScanSession),
    Camera(CameraScanSession),
    Carved(CarvedScanSession),
    Combined {
        primary: Box<FsSession>,
        carved: CarvedScanSession,
        primary_max_id: u64,
    },
}

impl FsSession {
    pub fn get_public_entry(&self, entry_id: u64) -> Result<&RecoveredEntry> {
        match self {
            FsSession::Ntfs(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::Fat32(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::ExFat(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::Ext4(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::HfsPlus(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::Camera(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::Carved(s) => {
                let idx = *s
                    .entries_by_id
                    .get(&entry_id)
                    .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                Ok(&s.entries[idx].public)
            }
            FsSession::Combined {
                primary,
                carved,
                primary_max_id,
            } => {
                if entry_id <= *primary_max_id {
                    primary.get_public_entry(entry_id)
                } else {
                    let idx = *carved
                        .entries_by_id
                        .get(&entry_id)
                        .ok_or(RecoveryError::EntryNotFound(entry_id))?;
                    Ok(&carved.entries[idx].public)
                }
            }
        }
    }

    pub fn get_public_entry_mut(&mut self, entry_id: u64) -> Option<&mut RecoveredEntry> {
        match self {
            FsSession::Ntfs(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::Fat32(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::ExFat(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::Ext4(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::HfsPlus(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::Camera(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::Carved(s) => {
                let idx = *s.entries_by_id.get(&entry_id)?;
                Some(&mut s.entries[idx].public)
            }
            FsSession::Combined {
                primary,
                carved,
                primary_max_id,
            } => {
                if entry_id <= *primary_max_id {
                    primary.get_public_entry_mut(entry_id)
                } else {
                    let idx = *carved.entries_by_id.get(&entry_id)?;
                    Some(&mut carved.entries[idx].public)
                }
            }
        }
    }

    pub fn read_entry_at(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        file_offset: u64,
        buf: &mut [u8],
    ) -> Result<usize> {
        match self {
            FsSession::Ntfs(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::Fat32(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::ExFat(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::Ext4(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::HfsPlus(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::Camera(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::Carved(s) => s.read_entry_at(reader, entry_id, file_offset, buf),
            FsSession::Combined {
                primary,
                carved,
                primary_max_id,
            } => {
                if entry_id <= *primary_max_id {
                    primary.read_entry_at(reader, entry_id, file_offset, buf)
                } else {
                    carved.read_entry_at(reader, entry_id, file_offset, buf)
                }
            }
        }
    }

    pub fn read_entry_prefix(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, u64)> {
        match self {
            FsSession::Ntfs(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::Fat32(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::ExFat(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::Ext4(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::HfsPlus(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::Camera(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::Carved(s) => s.read_entry_prefix(reader, entry_id, max_bytes),
            FsSession::Combined {
                primary,
                carved,
                primary_max_id,
            } => {
                if entry_id <= *primary_max_id {
                    primary.read_entry_prefix(reader, entry_id, max_bytes)
                } else {
                    carved.read_entry_prefix(reader, entry_id, max_bytes)
                }
            }
        }
    }

    pub fn stream_entry_to_writer<W: Write>(
        &self,
        reader: &dyn RawReader,
        entry_id: u64,
        writer: &mut W,
    ) -> Result<u64> {
        match self {
            FsSession::Ntfs(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::Fat32(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::ExFat(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::Ext4(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::HfsPlus(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::Camera(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::Carved(s) => s.stream_entry_to_writer(reader, entry_id, writer),
            FsSession::Combined {
                primary,
                carved,
                primary_max_id,
            } => {
                if entry_id <= *primary_max_id {
                    primary.stream_entry_to_writer(reader, entry_id, writer)
                } else {
                    carved.stream_entry_to_writer(reader, entry_id, writer)
                }
            }
        }
    }

    fn covered_start_offsets(&self) -> Vec<u64> {
        match self {
            FsSession::Ntfs(s) => s.covered_start_offsets(),
            FsSession::Fat32(s) => s.covered_start_offsets(),
            FsSession::ExFat(s) => s.covered_start_offsets(),
            FsSession::Ext4(s) => s.covered_start_offsets(),
            FsSession::HfsPlus(s) => s.covered_start_offsets(),
            FsSession::Camera(_) | FsSession::Carved(_) | FsSession::Combined { .. } => Vec::new(),
        }
    }
}

/// Serializable `.rdscan` session snapshot persisted to disk (gzip-compressed JSON).
#[derive(Serialize, Deserialize)]
pub struct SavedScanSession {
    pub version: u32,
    pub saved_at_unix: i64,
    pub volume: VolumeInfo,
    pub partition_offset: u64,
    pub partition_length: u64,
    pub fs_session: FsSession,
    pub summary: ScanSummary,
}

/// Active scan session kept in memory while the user browses, previews, and recovers files.
pub struct ActiveScanSession {
    pub volume_id: String,
    pub device_path: String,
    pub mount_point: Option<String>,
    pub is_disk_image: bool,
    pub partition_offset: u64,
    pub partition_length: u64,
    pub reader: Arc<dyn RawReader>,
    pub fs_session: FsSession,
}

impl ActiveScanSession {
    /// Scans a Windows volume (`\\.\D:`), physical disk, raw disk image (`.img`, `.vhd`, `.dd`),
    /// or a specific discovered lost partition (`partition_override = Some((offset, length))`).
    /// Supports Quick Scan (NTFS/FAT32/exFAT), Multithreaded Deep Scan, and Combined (Quick + Deep
    /// with physical offset deduplication), plus automatic disk-level integrity verification.
    pub fn scan_source<F>(
        volume_id: String,
        device_path: String,
        mount_point: Option<String>,
        is_disk_image: bool,
        mode: ScanMode,
        partition_override: Option<(u64, u64)>,
        control: &ScanControl,
        on_progress: F,
    ) -> Result<(Self, ScanSummary)>
    where
        F: FnMut(ScanProgress),
    {
        let base_reader = open_source_reader(&device_path)?;
        Self::scan_with_reader(
            base_reader,
            volume_id,
            device_path,
            mount_point,
            is_disk_image,
            mode,
            partition_override,
            control,
            on_progress,
        )
    }

    /// Scans any `RawReader` source (physical volume, disk image, or virtual `RaidReader` array).
    pub fn scan_with_reader<F>(
        base_reader: Arc<dyn RawReader>,
        volume_id: String,
        device_path: String,
        mount_point: Option<String>,
        is_disk_image: bool,
        mode: ScanMode,
        partition_override: Option<(u64, u64)>,
        control: &ScanControl,
        mut on_progress: F,
    ) -> Result<(Self, ScanSummary)>
    where
        F: FnMut(ScanProgress),
    {
        let overall_start = Instant::now();
        let base_size = base_reader.size();

        if mode == ScanMode::Camera {
            let (part_offset, part_len, scan_reader): (u64, u64, Arc<dyn RawReader>) =
                if let Some((off, len)) = partition_override {
                    let eff_len = len.min(base_size.saturating_sub(off));
                    (
                        off,
                        eff_len,
                        Arc::new(SubRegionReader::new(base_reader, off, eff_len)),
                    )
                } else {
                    (0, base_size, base_reader)
                };

            let cam = scan_camera_recovery(&scan_reader, control, None, &mut on_progress)?;
            let mut entries: Vec<RecoveredEntry> =
                cam.entries.iter().map(|e| e.public.clone()).collect();
            apply_relevance_and_sort(&mut entries);
            let deleted_files = entries.len();
            let stats = compute_scan_date_stats(&entries);
            let summary = ScanSummary {
                volume_id: volume_id.clone(),
                device_path: device_path.clone(),
                file_system: "Advanced Camera Recovery (MP4/MOV)".into(),
                partition_offset: part_offset,
                cluster_size: cam.cluster_size_used,
                total_mft_records: cam.scanned_bytes / 512,
                deleted_files,
                active_files: 0,
                verified_deleted_files: stats.verified_deleted_files,
                oldest_deleted_unix: stats.oldest_deleted_unix,
                newest_deleted_unix: stats.newest_deleted_unix,
                oldest_verified_unix: stats.oldest_verified_unix,
                oldest_deleted_name: stats.oldest_deleted_name,
                elapsed_ms: overall_start.elapsed().as_millis() as u64,
                entries,
            };
            let session = Self {
                volume_id,
                device_path,
                mount_point,
                is_disk_image,
                partition_offset: part_offset,
                partition_length: part_len,
                reader: scan_reader,
                fs_session: FsSession::Camera(cam),
            };
            return Ok((session, summary));
        }

        if mode == ScanMode::Deep {
            // If this volume contains a live NTFS/FAT32/exFAT filesystem, load its allocation bitmap
            // so Deep Scan ONLY carves unallocated/free clusters (deleted space) and NEVER carves
            // live Windows DLLs, EXEs, browser caches, or game assets!
            // On RAW / formatted / unpartitioned disks, falls back cleanly to full-sector carving.
            let (part_offset, part_len, scan_reader, alloc_map, fs_label): (
                u64,
                u64,
                Arc<dyn RawReader>,
                Option<AllocatedClusterMap>,
                String,
            ) = if let Some((off, len)) = partition_override {
                let eff_len = len.min(base_size.saturating_sub(off));
                let rdr: Arc<dyn RawReader> =
                    Arc::new(SubRegionReader::new(base_reader, off, eff_len));
                let hint = sniff_partition_fs(rdr.as_ref(), 0);
                let amap = load_fs_allocation_map(rdr.as_ref(), hint.as_deref());
                let lbl = if amap.is_some() {
                    format!(
                        "Deep Scan ({} — Unallocated Space)",
                        hint.as_deref().unwrap_or("FS")
                    )
                } else {
                    "Deep Scan (Raw Sectors)".into()
                };
                (off, eff_len, rdr, amap, lbl)
            } else {
                let live_part = detect_partitions(base_reader.as_ref())
                    .ok()
                    .and_then(|parts| {
                        parts
                            .into_iter()
                            .find(|p| matches!(p.fs_hint.as_str(), "NTFS" | "FAT32" | "exFAT"))
                    });
                if let Some(p) = live_part {
                    let rdr: Arc<dyn RawReader> = if p.offset_bytes == 0 && p.length_bytes == base_size {
                        base_reader
                    } else {
                        Arc::new(SubRegionReader::new(
                            base_reader,
                            p.offset_bytes,
                            p.length_bytes,
                        ))
                    };
                    let amap = load_fs_allocation_map(rdr.as_ref(), Some(p.fs_hint.as_str()));
                    let lbl = if amap.is_some() {
                        format!("Deep Scan ({} — Unallocated Space)", p.fs_hint)
                    } else {
                        "Deep Scan (Raw Sectors)".into()
                    };
                    (p.offset_bytes, p.length_bytes, rdr, amap, lbl)
                } else {
                    (0, base_size, base_reader, None, "Deep Scan (Raw Sectors)".into())
                }
            };

            let cluster_sz = alloc_map.as_ref().map(|m| m.cluster_size).unwrap_or(512);
            let carved = scan_deep_carve_with_alloc(
                &scan_reader,
                control,
                &[],
                alloc_map.as_ref(),
                1,
                &mut on_progress,
            )?;
            let mut entries: Vec<RecoveredEntry> =
                carved.entries.iter().map(|e| e.public.clone()).collect();
            apply_relevance_and_sort(&mut entries);
            let deleted_files = entries.len();
            let stats = compute_scan_date_stats(&entries);
            let summary = ScanSummary {
                volume_id: volume_id.clone(),
                device_path: device_path.clone(),
                file_system: fs_label,
                partition_offset: part_offset,
                cluster_size: cluster_sz,
                total_mft_records: carved.scanned_bytes / 512,
                deleted_files,
                active_files: 0,
                verified_deleted_files: stats.verified_deleted_files,
                oldest_deleted_unix: stats.oldest_deleted_unix,
                newest_deleted_unix: stats.newest_deleted_unix,
                oldest_verified_unix: stats.oldest_verified_unix,
                oldest_deleted_name: stats.oldest_deleted_name,
                elapsed_ms: overall_start.elapsed().as_millis() as u64,
                entries,
            };
            let session = Self {
                volume_id,
                device_path,
                mount_point,
                is_disk_image,
                partition_offset: part_offset,
                partition_length: part_len,
                reader: scan_reader,
                fs_session: FsSession::Carved(carved),
            };
            return Ok((session, summary));
        }

        // Determine partition slice (explicit lost partition override OR auto-detect MBR/GPT/direct)
        let (part_offset, part_len, fs_hint) = if let Some((off, len)) = partition_override {
            let eff_len = len.min(base_size.saturating_sub(off));
            let hint =
                sniff_partition_fs(base_reader.as_ref(), off).unwrap_or_else(|| "NTFS".to_string());
            (off, eff_len, hint)
        } else {
            let partitions = detect_partitions(base_reader.as_ref())?;
            // Guard: if volume is BitLocker-encrypted & locked, alert the user immediately!
            if let Some(bl_part) = partitions.iter().find(|p| p.fs_hint == "BitLocker") {
                if let Some(bl_info) =
                    inspect_bitlocker_volume(base_reader.as_ref(), bl_part.offset_bytes)
                {
                    return Err(RecoveryError::UnsupportedFileSystem {
                        details: bl_info.description,
                    });
                }
            }

            let target_part = partitions.iter().find(|p| {
                matches!(
                    p.fs_hint.as_str(),
                    "NTFS" | "FAT32" | "exFAT" | "ext4" | "HFS+" | "APFS" | "ReFS"
                )
            });

            match target_part {
                Some(p) => (p.offset_bytes, p.length_bytes, p.fs_hint.clone()),
                None if mode == ScanMode::Combined => {
                    // Fallback gracefully to Deep Scan when Combined Scan encounters a RAW/formatted drive!
                    let carved = scan_deep_carve(&base_reader, control, &mut on_progress)?;
                    let mut entries: Vec<RecoveredEntry> =
                        carved.entries.iter().map(|e| e.public.clone()).collect();
                    apply_relevance_and_sort(&mut entries);
                    let deleted_files = entries.len();
                    let stats = compute_scan_date_stats(&entries);
                    let summary = ScanSummary {
                        volume_id: volume_id.clone(),
                        device_path: device_path.clone(),
                        file_system: "RAW — Deep Scan Fallback".into(),
                        partition_offset: 0,
                        cluster_size: 512,
                        total_mft_records: carved.scanned_bytes / 512,
                        deleted_files,
                        active_files: 0,
                        verified_deleted_files: stats.verified_deleted_files,
                        oldest_deleted_unix: stats.oldest_deleted_unix,
                        newest_deleted_unix: stats.newest_deleted_unix,
                        oldest_verified_unix: stats.oldest_verified_unix,
                        oldest_deleted_name: stats.oldest_deleted_name,
                        elapsed_ms: overall_start.elapsed().as_millis() as u64,
                        entries,
                    };
                    let session = Self {
                        volume_id,
                        device_path,
                        mount_point,
                        is_disk_image,
                        partition_offset: 0,
                        partition_length: base_size,
                        reader: base_reader,
                        fs_session: FsSession::Carved(carved),
                    };
                    return Ok((session, summary));
                }
                None => {
                    let detected: Vec<String> =
                        partitions.iter().map(|p| p.fs_hint.clone()).collect();
                    return Err(RecoveryError::UnsupportedFileSystem {
                        details: if detected.is_empty() {
                            "Tidak ditemukan partisi NTFS, FAT32, exFAT, ext4, HFS+, APFS, atau ReFS (coba Deep Scan atau Cari Partisi Hilang)".into()
                        } else {
                            format!(
                                "Terdeteksi {} — gunakan Deep Scan untuk sektor mentah",
                                detected.join(", ")
                            )
                        },
                    });
                }
            }
        };

        let part_reader: Arc<dyn RawReader> = if part_offset == 0 && part_len == base_size {
            base_reader
        } else {
            Arc::new(SubRegionReader::new(base_reader, part_offset, part_len))
        };

        // Handle BitLocker explicitly if selected via lost partition override
        if fs_hint == "BitLocker" {
            let desc = inspect_bitlocker_volume(part_reader.as_ref(), 0)
                .map(|b| b.description)
                .unwrap_or_else(|| {
                    "Partisi terenkripsi BitLocker. Buka kunci BitLocker di Windows terlebih dahulu."
                        .into()
                });
            return Err(RecoveryError::UnsupportedFileSystem { details: desc });
        }

        // APFS & ReFS copy-on-write volumes: inspect container metadata & run verified sector carving
        if fs_hint == "APFS" || fs_hint == "ReFS" {
            let fs_label = if fs_hint == "APFS" {
                let info = inspect_apfs(part_reader.as_ref())?;
                if info.is_encrypted_hint {
                    return Err(RecoveryError::UnsupportedFileSystem {
                        details: "Volume APFS terdeteksi terenkripsi Apple FileVault. Dekripsi/buka kunci di macOS terlebih dahulu atau buat image plaintext.".into(),
                    });
                }
                format!("APFS ({} B/blok) — Deep Recovery", info.block_size)
            } else {
                let info = inspect_refs(part_reader.as_ref())?;
                format!(
                    "ReFS v{}.{} — Deep Recovery",
                    info.major_version, info.minor_version
                )
            };

            let carved = scan_deep_carve(&part_reader, control, &mut on_progress)?;
            let mut entries: Vec<RecoveredEntry> =
                carved.entries.iter().map(|e| e.public.clone()).collect();
            apply_relevance_and_sort(&mut entries);
            let deleted_files = entries.len();
            let stats = compute_scan_date_stats(&entries);
            let summary = ScanSummary {
                volume_id: volume_id.clone(),
                device_path: device_path.clone(),
                file_system: fs_label,
                partition_offset: part_offset,
                cluster_size: 4096,
                total_mft_records: carved.scanned_bytes / 512,
                deleted_files,
                active_files: 0,
                verified_deleted_files: stats.verified_deleted_files,
                oldest_deleted_unix: stats.oldest_deleted_unix,
                newest_deleted_unix: stats.newest_deleted_unix,
                oldest_verified_unix: stats.oldest_verified_unix,
                oldest_deleted_name: stats.oldest_deleted_name,
                elapsed_ms: overall_start.elapsed().as_millis() as u64,
                entries,
            };
            let session = Self {
                volume_id,
                device_path,
                mount_point,
                is_disk_image,
                partition_offset: part_offset,
                partition_length: part_len,
                reader: part_reader,
                fs_session: FsSession::Carved(carved),
            };
            return Ok((session, summary));
        }

        // Run Primary Quick Scan (scaling progress to 0..50% if Combined, or 0..92% if Quick)
        let quick_scale = if mode == ScanMode::Combined { 0.45 } else { 0.90 };
        let (primary_session, mut primary_entries, fs_name, cluster_size, total_mft_records, mut deleted_files, active_files) =
            match fs_hint.as_str() {
                "NTFS" => {
                    let ntfs = scan_ntfs(&part_reader, control, |mut p| {
                        p.percent = (p.percent * quick_scale).min(90.0);
                        on_progress(p);
                    })?;
                    let entries: Vec<RecoveredEntry> =
                        ntfs.entries.iter().map(|e| e.public.clone()).collect();
                    let cs = ntfs.boot.cluster_size;
                    let tot = ntfs.total_mft_records;
                    let del = ntfs.deleted_count;
                    let act = ntfs.active_count;
                    (FsSession::Ntfs(ntfs), entries, "NTFS".to_string(), cs, tot, del, act)
                }
                "FAT32" => {
                    let fat32 = scan_fat32(&part_reader, control, |mut p| {
                        p.percent = (p.percent * quick_scale).min(90.0);
                        on_progress(p);
                    })?;
                    let entries: Vec<RecoveredEntry> =
                        fat32.entries.iter().map(|e| e.public.clone()).collect();
                    let cs = fat32.boot.cluster_size;
                    let tot = fat32.boot.total_clusters as u64;
                    let del = fat32.deleted_count;
                    let act = fat32.active_count;
                    (FsSession::Fat32(fat32), entries, "FAT32".to_string(), cs, tot, del, act)
                }
                "exFAT" => {
                    let exfat = scan_exfat(&part_reader, control, |mut p| {
                        p.percent = (p.percent * quick_scale).min(90.0);
                        on_progress(p);
                    })?;
                    let entries: Vec<RecoveredEntry> =
                        exfat.entries.iter().map(|e| e.public.clone()).collect();
                    let cs = exfat.boot.cluster_size;
                    let tot = exfat.boot.cluster_count as u64;
                    let del = exfat.deleted_count;
                    let act = exfat.active_count;
                    (FsSession::ExFat(exfat), entries, "exFAT".to_string(), cs, tot, del, act)
                }
                "ext4" => {
                    let ext4 = scan_ext4(&part_reader, control, |mut p| {
                        p.percent = (p.percent * quick_scale).min(90.0);
                        on_progress(p);
                    })?;
                    let entries: Vec<RecoveredEntry> =
                        ext4.entries.iter().map(|e| e.public.clone()).collect();
                    let cs = ext4.superblock.block_size;
                    let tot = ext4.superblock.inodes_count as u64;
                    let del = ext4.deleted_count;
                    let act = ext4.active_count;
                    (FsSession::Ext4(ext4), entries, "ext4".to_string(), cs, tot, del, act)
                }
                "HFS+" => {
                    let hfs = scan_hfsplus(&part_reader, control, |mut p| {
                        p.percent = (p.percent * quick_scale).min(90.0);
                        on_progress(p);
                    })?;
                    let entries: Vec<RecoveredEntry> =
                        hfs.entries.iter().map(|e| e.public.clone()).collect();
                    let cs = hfs.header.block_size;
                    let tot = hfs.header.total_blocks as u64;
                    let del = hfs.deleted_count;
                    let act = hfs.active_count;
                    (FsSession::HfsPlus(hfs), entries, "HFS+".to_string(), cs, tot, del, act)
                }
                other => {
                    return Err(RecoveryError::UnsupportedFileSystem {
                        details: format!("File system belum didukung: {other}"),
                    });
                }
            };

        // Combined Scan: run multithreaded Deep Scan over UNALLOCATED clusters only, skipping all
        // live/active OS clusters AND all starting offsets already found by Quick Scan!
        let (mut fs_session, mut all_entries, final_fs_label) = if mode == ScanMode::Combined {
            let skip_offsets = primary_session.covered_start_offsets();
            let alloc_map = load_fs_allocation_map(part_reader.as_ref(), Some(fs_hint.as_str()));
            let primary_max_id = primary_entries.iter().map(|e| e.id).max().unwrap_or(0);

            let carved = scan_deep_carve_with_alloc(
                &part_reader,
                control,
                &skip_offsets,
                alloc_map.as_ref(),
                primary_max_id + 1,
                &mut |mut p| {
                    p.percent = (45.0 + p.percent * 0.48).min(93.0);
                    p.phase = format!("Tahap 2/2 — {}", p.phase);
                    on_progress(p);
                },
            )?;

            let carved_count = carved.entries.len();
            deleted_files += carved_count;
            primary_entries.extend(carved.entries.iter().map(|e| e.public.clone()));

            (
                FsSession::Combined {
                    primary: Box::new(primary_session),
                    carved,
                    primary_max_id,
                },
                primary_entries,
                format!("{fs_name} + Deep Scan"),
            )
        } else {
            (primary_session, primary_entries, fs_name)
        };

        // Real disk-level Integrity Verification pass on top non-noise deleted entries!
        // Catches SSD TRIM zero-filled files, overwritten headers, and unplayable MP4s missing `moov`
        // BEFORE showing "Peluang Tinggi" in the UI!
        for e in all_entries.iter_mut() {
            classify_and_score_entry(e);
        }

        let mut verify_indices: Vec<usize> = all_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.is_deleted
                    && !e.is_system_noise
                    && e.size > 0
                    && e.integrity == IntegrityStatus::Unchecked
            })
            .map(|(i, _)| i)
            .collect();

        // Verify highest-relevance deleted user files first (cap at 3,000 so huge HDDs stay snappy;
        // any remaining files are verified automatically on preview or prior to recovery!)
        verify_indices.sort_by(|&a, &b| {
            all_entries[b]
                .relevance_score
                .cmp(&all_entries[a].relevance_score)
        });
        verify_indices.truncate(3_000);

        let verify_total = verify_indices.len();
        if verify_total > 0 {
            on_progress(ScanProgress {
                phase: format!(
                    "Memverifikasi keutuhan header & kontainer ({verify_total} file prioritas)..."
                ),
                scanned_records: 0,
                total_records: verify_total as u64,
                found_deleted: deleted_files as u64,
                found_active: active_files as u64,
                percent: 94.0,
                elapsed_ms: overall_start.elapsed().as_millis() as u64,
            });

            for (step_idx, &entry_idx) in verify_indices.iter().enumerate() {
                if step_idx % 64 == 0 {
                    control.check()?;
                }
                let entry_id = all_entries[entry_idx].id;
                let file_size = all_entries[entry_idx].size;
                let ext = all_entries[entry_idx].extension.clone();

                let (status, note) = verify_entry_integrity(file_size, &ext, |off, buf| {
                    fs_session.read_entry_at(part_reader.as_ref(), entry_id, off, buf)
                });

                let entry = &mut all_entries[entry_idx];
                entry.integrity = status;
                entry.integrity_note = note.clone();
                if matches!(status, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted) {
                    entry.recovery_chance = RecoveryChance::Low;
                }

                // Sync verification result back into internal FsSession entry
                if let Some(internal_pub) = fs_session.get_public_entry_mut(entry_id) {
                    internal_pub.integrity = status;
                    internal_pub.integrity_note = note;
                    if matches!(status, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted) {
                        internal_pub.recovery_chance = RecoveryChance::Low;
                    }
                }
            }
        }

        // Smart Metadata Fallback for orphaned Recycle Bin `$Rxxxxxx.ext` items whose `$I*` was overwritten:
        // recover a meaningful filename & timestamp from EXIF / PDF / DOCX / ID3 / MP4 internal metadata!
        let mut used_recycle_names: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut rb_counter = 0u64;
        for entry in all_entries.iter_mut() {
            if entry.is_deleted
                && !entry.is_system_noise
                && !matches!(entry.integrity, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted)
                && entry.size > 64
                && entry.name.len() > 2
                && (entry.name.starts_with("$R") || entry.name.starts_with("$r"))
            {
                if let Ok((prefix, _)) =
                    fs_session.read_entry_prefix(part_reader.as_ref(), entry.id, 128 * 1024)
                {
                    let meta = extract_metadata_from_bytes(&entry.extension, &prefix);
                    if meta.suggested_stem.is_some() || meta.timestamp_unix.is_some() {
                        rb_counter += 1;
                        let smart_name = build_smart_carved_name(
                            &meta,
                            &entry.extension,
                            entry.category,
                            rb_counter,
                            &mut used_recycle_names,
                        );
                        entry.name = smart_name.clone();
                        entry.full_path = format!("\\$Recycle.Bin\\{smart_name}");
                        if entry.modified_unix.is_none() {
                            entry.modified_unix = meta.timestamp_unix;
                        }
                        if let Some(internal_pub) = fs_session.get_public_entry_mut(entry.id) {
                            internal_pub.name = entry.name.clone();
                            internal_pub.full_path = entry.full_path.clone();
                            internal_pub.modified_unix = entry.modified_unix;
                        }
                    }
                }
            }
        }

        // Re-score & sort with verified integrity factored in (Verified floats to top, Zeroed/Corrupted sinks!)
        apply_relevance_and_sort(&mut all_entries);

        let elapsed_ms = overall_start.elapsed().as_millis() as u64;
        on_progress(ScanProgress {
            phase: "Pemindaian & verifikasi selesai".into(),
            scanned_records: total_mft_records,
            total_records: total_mft_records,
            found_deleted: deleted_files as u64,
            found_active: active_files as u64,
            percent: 100.0,
            elapsed_ms,
        });

        let stats = compute_scan_date_stats(&all_entries);
        let summary = ScanSummary {
            volume_id: volume_id.clone(),
            device_path: device_path.clone(),
            file_system: final_fs_label,
            partition_offset: part_offset,
            cluster_size,
            total_mft_records,
            deleted_files,
            active_files,
            verified_deleted_files: stats.verified_deleted_files,
            oldest_deleted_unix: stats.oldest_deleted_unix,
            newest_deleted_unix: stats.newest_deleted_unix,
            oldest_verified_unix: stats.oldest_verified_unix,
            oldest_deleted_name: stats.oldest_deleted_name,
            elapsed_ms,
            entries: all_entries,
        };

        let session = Self {
            volume_id,
            device_path,
            mount_point,
            is_disk_image,
            partition_offset: part_offset,
            partition_length: part_len,
            reader: part_reader,
            fs_session,
        };

        Ok((session, summary))
    }

    /// Runs real disk-level structural integrity verification on a single entry on demand.
    pub fn verify_entry(&self, entry_id: u64) -> Result<(IntegrityStatus, Option<String>)> {
        let entry = self.fs_session.get_public_entry(entry_id)?;
        // Respect pre-flagged structural failures (e.g. incomplete MFT runs or EFS encryption)
        if matches!(
            entry.integrity,
            IntegrityStatus::Corrupted | IntegrityStatus::Zeroed
        ) {
            return Ok((entry.integrity, entry.integrity_note.clone()));
        }
        Ok(verify_entry_integrity(
            entry.size,
            &entry.extension,
            |off, buf| {
                self.fs_session
                    .read_entry_at(self.reader.as_ref(), entry_id, off, buf)
            },
        ))
    }

    /// Saves the complete scan session (`.rdscan`, gzip-compressed JSON) so long scans never need repeating.
    pub fn save_to_file(
        &self,
        summary: &ScanSummary,
        volume: &VolumeInfo,
        path: &Path,
    ) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let snapshot = SavedScanSession {
            version: 1,
            saved_at_unix: Utc::now().timestamp(),
            volume: volume.clone(),
            partition_offset: self.partition_offset,
            partition_length: self.partition_length,
            fs_session: serde_json::from_value(
                serde_json::to_value(&self.fs_session)
                    .map_err(|e| RecoveryError::InvalidStructure(e.to_string()))?,
            )
            .map_err(|e| RecoveryError::InvalidStructure(e.to_string()))?,
            summary: summary.clone(),
        };

        let file = File::create(path)?;
        let encoder = GzEncoder::new(BufWriter::new(file), Compression::fast());
        serde_json::to_writer(encoder, &snapshot)
            .map_err(|e| RecoveryError::InvalidStructure(format!("Gagal menyimpan sesi: {e}")))?;
        Ok(())
    }

    /// Loads a previously saved `.rdscan` file and re-attaches a strictly read-only source reader.
    pub fn load_from_file(path: &Path) -> Result<(Self, ScanSummary, VolumeInfo)> {
        let file = File::open(path)?;
        let decoder = GzDecoder::new(BufReader::new(file));
        let snapshot: SavedScanSession = serde_json::from_reader(decoder).map_err(|e| {
            RecoveryError::InvalidStructure(format!("File sesi .rdscan tidak valid atau rusak: {e}"))
        })?;

        let base_reader = open_source_reader(&snapshot.volume.device_path)?;
        let base_size = base_reader.size();
        let reader: Arc<dyn RawReader> =
            if snapshot.partition_offset == 0 && snapshot.partition_length >= base_size {
                base_reader
            } else {
                let eff_len = snapshot
                    .partition_length
                    .min(base_size.saturating_sub(snapshot.partition_offset));
                Arc::new(SubRegionReader::new(
                    base_reader,
                    snapshot.partition_offset,
                    eff_len,
                ))
            };

        let is_disk_image =
            snapshot.volume.media_type == crate::types::MediaType::DiskImage;
        let session = Self {
            volume_id: snapshot.volume.id.clone(),
            device_path: snapshot.volume.device_path.clone(),
            mount_point: snapshot.volume.mount_point.clone(),
            is_disk_image,
            partition_offset: snapshot.partition_offset,
            partition_length: snapshot.partition_length,
            reader,
            fs_session: snapshot.fs_session,
        };

        Ok((session, snapshot.summary, snapshot.volume))
    }

    /// Reads an entry safely in memory (zero disk writes) to produce Image, PDF, Video, Audio,
    /// Text, or Hex preview, along with real disk integrity verification!
    pub fn preview_entry(&self, entry_id: u64) -> Result<PreviewPayload> {
        let entry = self.fs_session.get_public_entry(entry_id)?;

        if entry.size == 0 {
            return Ok(PreviewPayload {
                kind: "empty".into(),
                mime: None,
                text_content: None,
                base64_data: None,
                hex_dump: String::new(),
                previewed_bytes: 0,
                total_size: 0,
                truncated: false,
                integrity: IntegrityStatus::Corrupted,
                integrity_note: Some("File kosong 0 byte".into()),
            });
        }

        let (integrity, integrity_note) = self.verify_entry(entry_id)?;
        let ext = entry.extension.to_ascii_lowercase();

        let image_mime = match ext.as_str() {
            "jpg" | "jpeg" => Some("image/jpeg"),
            "png" => Some("image/png"),
            "gif" => Some("image/gif"),
            "webp" => Some("image/webp"),
            "bmp" => Some("image/bmp"),
            "svg" => Some("image/svg+xml"),
            "ico" => Some("image/x-icon"),
            _ => None,
        };

        let video_mime = match ext.as_str() {
            "mp4" | "m4v" | "mov" => Some("video/mp4"),
            "webm" => Some("video/webm"),
            _ => None,
        };

        let audio_mime = match ext.as_str() {
            "mp3" => Some("audio/mpeg"),
            "wav" => Some("audio/wav"),
            "ogg" => Some("audio/ogg"),
            "m4a" => Some("audio/mp4"),
            "flac" => Some("audio/flac"),
            _ => None,
        };

        let is_pdf = ext == "pdf";

        let is_text = matches!(
            ext.as_str(),
            "txt"
                | "md"
                | "json"
                | "csv"
                | "xml"
                | "html"
                | "htm"
                | "css"
                | "js"
                | "ts"
                | "rs"
                | "py"
                | "log"
                | "ini"
                | "toml"
                | "yaml"
                | "yml"
                | "sql"
                | "bat"
                | "ps1"
                | "sh"
                | "c"
                | "cpp"
                | "h"
                | "rtf"
        );

        let is_rich_ext = matches!(
            ext.as_str(),
            "cr2"
                | "cr3"
                | "nef"
                | "arw"
                | "dng"
                | "orf"
                | "raf"
                | "rw2"
                | "pef"
                | "srw"
                | "psd"
                | "docx"
                | "xlsx"
                | "pptx"
                | "odt"
                | "ods"
                | "odp"
                | "doc"
                | "xls"
                | "ppt"
                | "avi"
                | "mkv"
                | "flv"
                | "wmv"
                | "mxf"
                | "ts"
                | "mpg"
                | "mpeg"
                | "3gp"
        );

        let max_bytes = if image_mime.is_some() {
            16 * 1024 * 1024
        } else if is_pdf || is_rich_ext {
            24 * 1024 * 1024
        } else if video_mime.is_some() {
            // Up to 48 MiB so users can directly test-play videos like a 22 MB MP4 before recovery!
            48 * 1024 * 1024
        } else if audio_mime.is_some() {
            24 * 1024 * 1024
        } else if is_text {
            512 * 1024
        } else {
            4096
        };

        let (bytes, total_size) =
            self.fs_session
                .read_entry_prefix(self.reader.as_ref(), entry_id, max_bytes)?;
        let truncated = (bytes.len() as u64) < total_size;
        let hex_dump = format_hex_dump(&bytes[..bytes.len().min(1024)]);

        if let Some(mime) = image_mime {
            if !truncated && integrity != IntegrityStatus::Zeroed {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Ok(PreviewPayload {
                    kind: "image".into(),
                    mime: Some(mime.to_string()),
                    text_content: None,
                    base64_data: Some(encoded),
                    hex_dump,
                    previewed_bytes: bytes.len(),
                    total_size,
                    truncated,
                    integrity,
                    integrity_note,
                });
            }
        }

        if is_pdf && !truncated && integrity != IntegrityStatus::Zeroed {
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            return Ok(PreviewPayload {
                kind: "pdf".into(),
                mime: Some("application/pdf".into()),
                text_content: None,
                base64_data: Some(encoded),
                hex_dump,
                previewed_bytes: bytes.len(),
                total_size,
                truncated,
                integrity,
                integrity_note,
            });
        }

        if let Some(mime) = video_mime {
            if !truncated && integrity == IntegrityStatus::Verified {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Ok(PreviewPayload {
                    kind: "video".into(),
                    mime: Some(mime.to_string()),
                    text_content: None,
                    base64_data: Some(encoded),
                    hex_dump,
                    previewed_bytes: bytes.len(),
                    total_size,
                    truncated,
                    integrity,
                    integrity_note,
                });
            }
        }

        if let Some(mime) = audio_mime {
            if !truncated && integrity != IntegrityStatus::Zeroed {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Ok(PreviewPayload {
                    kind: "audio".into(),
                    mime: Some(mime.to_string()),
                    text_content: None,
                    base64_data: Some(encoded),
                    hex_dump,
                    previewed_bytes: bytes.len(),
                    total_size,
                    truncated,
                    integrity,
                    integrity_note,
                });
            }
        }

        if is_text {
            let text = String::from_utf8_lossy(&bytes).to_string();
            return Ok(PreviewPayload {
                kind: "text".into(),
                mime: Some("text/plain".into()),
                text_content: Some(text),
                base64_data: None,
                hex_dump,
                previewed_bytes: bytes.len(),
                total_size,
                truncated,
                integrity,
                integrity_note,
            });
        }

        // Hybrid Rich Preview (Native RAW/PSD/Office XML + Optional FFmpeg/LibreOffice sidecar)
        if integrity != IntegrityStatus::Zeroed {
            if let Some(rich) = crate::preview::try_rich_preview(&ext, &bytes) {
                match rich {
                    crate::preview::RichPreviewOutput::Image(mime, img_bytes, note) => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&img_bytes);
                        return Ok(PreviewPayload {
                            kind: "image".into(),
                            mime: Some(mime),
                            text_content: None,
                            base64_data: Some(encoded),
                            hex_dump,
                            previewed_bytes: bytes.len(),
                            total_size,
                            truncated,
                            integrity,
                            integrity_note: Some(note),
                        });
                    }
                    crate::preview::RichPreviewOutput::Pdf(pdf_bytes, note) => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&pdf_bytes);
                        return Ok(PreviewPayload {
                            kind: "pdf".into(),
                            mime: Some("application/pdf".into()),
                            text_content: None,
                            base64_data: Some(encoded),
                            hex_dump,
                            previewed_bytes: bytes.len(),
                            total_size,
                            truncated,
                            integrity,
                            integrity_note: Some(note),
                        });
                    }
                    crate::preview::RichPreviewOutput::Text(text, note) => {
                        return Ok(PreviewPayload {
                            kind: "text".into(),
                            mime: Some("text/plain".into()),
                            text_content: Some(text),
                            base64_data: None,
                            hex_dump,
                            previewed_bytes: bytes.len(),
                            total_size,
                            truncated,
                            integrity,
                            integrity_note: Some(note),
                        });
                    }
                }
            }
        }

        Ok(PreviewPayload {
            kind: "hex".into(),
            mime: None,
            text_content: None,
            base64_data: None,
            hex_dump,
            previewed_bytes: bytes.len(),
            total_size,
            truncated,
            integrity,
            integrity_note,
        })
    }

    /// Recovers the selected entry IDs to `destination_dir` (enforcing same-drive protection).
    /// When `only_verified` is `true`, each file is verified against disk structure right before
    /// writing, preventing unplayable/corrupted/TRIM-zeroed files from being written out.
    pub fn recover_entries(
        &self,
        entry_ids: &[u64],
        destination_dir: &Path,
        preserve_structure: bool,
        only_verified: bool,
    ) -> Result<RecoveryReport> {
        validate_destination_safe(
            &self.device_path,
            self.mount_point.as_deref(),
            self.is_disk_image,
            destination_dir,
        )?;

        fs::create_dir_all(destination_dir)?;

        let mut results = Vec::with_capacity(entry_ids.len());
        let mut recovered_count = 0usize;
        let mut failed_count = 0usize;
        let mut skipped_corrupt_count = 0usize;
        let mut total_bytes = 0u64;

        for &entry_id in entry_ids {
            let pub_entry = match self.fs_session.get_public_entry(entry_id) {
                Ok(e) => e,
                Err(_) => {
                    failed_count += 1;
                    results.push(RecoveredFileResult {
                        entry_id,
                        name: format!("entry_{entry_id}"),
                        output_path: String::new(),
                        bytes_written: 0,
                        sha256: String::new(),
                        success: false,
                        skipped_corrupt: false,
                        integrity: IntegrityStatus::Corrupted,
                        error: Some("ID file tidak ditemukan dalam sesi scan".into()),
                    });
                    continue;
                }
            };

            let (integrity, integrity_note) = self
                .verify_entry(entry_id)
                .unwrap_or((pub_entry.integrity, pub_entry.integrity_note.clone()));

            if only_verified
                && matches!(integrity, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted)
            {
                skipped_corrupt_count += 1;
                results.push(RecoveredFileResult {
                    entry_id,
                    name: pub_entry.name.clone(),
                    output_path: String::new(),
                    bytes_written: 0,
                    sha256: String::new(),
                    success: false,
                    skipped_corrupt: true,
                    integrity,
                    error: Some(format!(
                        "Dilewati (tidak layak putar/buka): {}",
                        integrity_note
                            .unwrap_or_else(|| "Struktur file rusak atau kosong nol".into())
                    )),
                });
                continue;
            }

            let rel = if preserve_structure {
                sanitize_relative_path(&pub_entry.full_path, &pub_entry.name)
            } else {
                sanitize_relative_path(&pub_entry.name, &pub_entry.name)
            };

            let target_path = unique_output_path(&destination_dir.join(rel));
            if let Some(parent) = target_path.parent() {
                if let Err(e) = fs::create_dir_all(parent) {
                    failed_count += 1;
                    results.push(RecoveredFileResult {
                        entry_id,
                        name: pub_entry.name.clone(),
                        output_path: target_path.display().to_string(),
                        bytes_written: 0,
                        sha256: String::new(),
                        success: false,
                        skipped_corrupt: false,
                        integrity,
                        error: Some(format!("Gagal membuat folder tujuan: {e}")),
                    });
                    continue;
                }
            }

            match self.extract_single_with_hash(entry_id, &target_path) {
                Ok((bytes, hash)) => {
                    recovered_count += 1;
                    total_bytes += bytes;
                    results.push(RecoveredFileResult {
                        entry_id,
                        name: pub_entry.name.clone(),
                        output_path: target_path.display().to_string(),
                        bytes_written: bytes,
                        sha256: hash,
                        success: true,
                        skipped_corrupt: false,
                        integrity,
                        error: None,
                    });
                }
                Err(e) => {
                    failed_count += 1;
                    results.push(RecoveredFileResult {
                        entry_id,
                        name: pub_entry.name.clone(),
                        output_path: target_path.display().to_string(),
                        bytes_written: 0,
                        sha256: String::new(),
                        success: false,
                        skipped_corrupt: false,
                        integrity,
                        error: Some(e.to_string()),
                    });
                }
            }
        }

        Ok(RecoveryReport {
            destination_dir: destination_dir.display().to_string(),
            recovered_count,
            failed_count,
            skipped_corrupt_count,
            total_bytes,
            files: results,
        })
    }

    /// Safely extracts a single scan entry to a temp staging file on the destination drive
    /// (never touching the source drive!) and runs Video Repair or Document/Photo Repair directly into `output_path`.
    pub fn extract_and_repair_entry(
        &self,
        entry_id: u64,
        output_path: &Path,
        reference_video: Option<&Path>,
    ) -> Result<RepairReport> {
        let out_dir = output_path.parent().unwrap_or_else(|| Path::new("."));
        validate_destination_safe(
            &self.device_path,
            self.mount_point.as_deref(),
            self.is_disk_image,
            out_dir,
        )?;
        fs::create_dir_all(out_dir)?;

        let pub_entry = self.fs_session.get_public_entry(entry_id)?;
        let ext = pub_entry.extension.to_ascii_lowercase();
        let staging_path = out_dir.join(format!(
            ".revivedisk_stage_{}_{}.{}",
            std::process::id(),
            entry_id,
            if ext.is_empty() { "bin" } else { ext.as_str() }
        ));

        self.extract_single_with_hash(entry_id, &staging_path)?;

        let is_video = matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp" | "avi");
        let is_audio = matches!(ext.as_str(), "wav" | "mp3" | "flac");
        let result = if is_video {
            repair_video_file(&staging_path, reference_video, output_path)
        } else if is_audio {
            repair_audio_file(&staging_path, output_path)
        } else {
            repair_document_file(&staging_path, output_path)
        };

        let _ = fs::remove_file(&staging_path);
        result
    }

    fn extract_single_with_hash(&self, entry_id: u64, target_path: &Path) -> Result<(u64, String)> {
        let file = File::create(target_path)?;
        let mut hashing_writer = HashingWriter {
            inner: BufWriter::new(file),
            hasher: Sha256::new(),
        };
        let bytes = self.fs_session.stream_entry_to_writer(
            self.reader.as_ref(),
            entry_id,
            &mut hashing_writer,
        )?;
        hashing_writer.inner.flush()?;
        let hash = hex::encode(hashing_writer.hasher.finalize());
        Ok((bytes, hash))
    }
}

struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn load_fs_allocation_map(
    reader: &dyn RawReader,
    fs_hint: Option<&str>,
) -> Option<AllocatedClusterMap> {
    match fs_hint? {
        "NTFS" => load_ntfs_allocation_map(reader),
        "FAT32" => load_fat32_allocation_map(reader),
        "exFAT" => load_exfat_allocation_map(reader),
        _ => None,
    }
}

fn unique_output_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem}_recovered_{i}{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

fn format_hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let offset = row_idx * 16;
        out.push_str(&format!("{offset:08X}  "));
        for i in 0..16 {
            if let Some(b) = chunk.get(i) {
                out.push_str(&format!("{b:02X} "));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push_str("|\n");
    }
    out
}

struct ScanDateStats {
    verified_deleted_files: usize,
    oldest_deleted_unix: Option<i64>,
    newest_deleted_unix: Option<i64>,
    oldest_verified_unix: Option<i64>,
    oldest_deleted_name: Option<String>,
}

/// Computes realistic oldest/newest deleted file dates (ignoring corrupt pre-1995 or far-future
/// timestamps) and counts intact/verified deleted user files for the post-scan notification card.
fn compute_scan_date_stats(entries: &[RecoveredEntry]) -> ScanDateStats {
    // Valid range: 1995-01-01 .. now + 48 hours (guards against zeroed/corrupt MFT FILETIME)
    const MIN_VALID_UNIX: i64 = 788_918_400;
    let max_valid_unix = Utc::now().timestamp() + 172_800;

    let mut verified_deleted_files = 0usize;
    let mut oldest_any: Option<(i64, String)> = None;
    let mut newest_any: Option<i64> = None;
    let mut oldest_good: Option<(i64, String)> = None;

    for e in entries {
        if !e.is_deleted {
            continue;
        }
        let is_broken = matches!(e.integrity, IntegrityStatus::Zeroed | IntegrityStatus::Corrupted);
        if !is_broken && !e.is_system_noise && e.size > 0 {
            if e.integrity == IntegrityStatus::Verified || e.recovery_chance == RecoveryChance::High
            {
                verified_deleted_files += 1;
            }
        }

        // Use the realistic on-disk timestamp: if a file was extracted from an old archive/installer
        // (e.g. modified=2006, created_on_disk=2025), `modified_unix` reflects the archive's original
        // date rather than how old the data on this storage actually is. Taking the newer of
        // `created_unix` and `modified_unix` (when both are valid) prevents bogus pre-drive-age dates!
        let valid_mod = e
            .modified_unix
            .filter(|&t| (MIN_VALID_UNIX..=max_valid_unix).contains(&t));
        let valid_cre = e
            .created_unix
            .filter(|&t| (MIN_VALID_UNIX..=max_valid_unix).contains(&t));
        let ts_opt = match (valid_cre, valid_mod) {
            (Some(c), Some(m)) => Some(c.max(m)),
            (Some(c), None) => Some(c),
            (None, Some(m)) => Some(m),
            (None, None) => None,
        };

        if let Some(ts) = ts_opt {
            if !e.is_system_noise {
                if oldest_any.as_ref().map(|(old, _)| ts < *old).unwrap_or(true) {
                    oldest_any = Some((ts, e.name.clone()));
                }
                if newest_any.map(|new| ts > new).unwrap_or(true) {
                    newest_any = Some(ts);
                }
                if !is_broken {
                    if oldest_good
                        .as_ref()
                        .map(|(old, _)| ts < *old)
                        .unwrap_or(true)
                    {
                        oldest_good = Some((ts, e.name.clone()));
                    }
                }
            }
        }
    }

    // Fallback: if all timestamped deleted files were flagged system noise, scan all deleted files
    if oldest_any.is_none() {
        for e in entries {
            if !e.is_deleted {
                continue;
            }
            let ts_opt = e
                .modified_unix
                .filter(|&t| (MIN_VALID_UNIX..=max_valid_unix).contains(&t))
                .or_else(|| {
                    e.created_unix
                        .filter(|&t| (MIN_VALID_UNIX..=max_valid_unix).contains(&t))
                });
            if let Some(ts) = ts_opt {
                if oldest_any.as_ref().map(|(old, _)| ts < *old).unwrap_or(true) {
                    oldest_any = Some((ts, e.name.clone()));
                }
                if newest_any.map(|new| ts > new).unwrap_or(true) {
                    newest_any = Some(ts);
                }
            }
        }
    }

    let chosen_oldest = oldest_good.clone().or(oldest_any.clone());
    ScanDateStats {
        verified_deleted_files,
        oldest_deleted_unix: oldest_any.map(|(t, _)| t),
        newest_deleted_unix: newest_any,
        oldest_verified_unix: oldest_good.map(|(t, _)| t),
        oldest_deleted_name: chosen_oldest.map(|(_, n)| n),
    }
}

#[cfg(test)]
mod date_stats_tests {
    use super::*;
    use crate::types::FileCategory;

    #[test]
    fn computes_oldest_and_newest_deleted_dates_ignoring_corrupt_timestamps() {
        let mk = |name: &str, ts: Option<i64>, integrity: IntegrityStatus| RecoveredEntry {
            id: 1,
            mft_record: 1,
            name: name.into(),
            full_path: format!("\\Docs\\{name}"),
            extension: "jpg".into(),
            category: FileCategory::Pictures,
            size: 50_000,
            is_deleted: true,
            is_directory: false,
            is_resident: false,
            created_unix: ts,
            modified_unix: ts,
            recovery_chance: RecoveryChance::High,
            overwritten_clusters: 0,
            total_clusters: 1,
            source_method: "NTFS MFT".into(),
            is_system_noise: false,
            relevance_score: 200,
            integrity,
            integrity_note: None,
        };

        let entries = vec![
            mk("corrupt_1970.jpg", Some(0), IntegrityStatus::Verified),
            mk("future_2099.jpg", Some(4_070_908_800), IntegrityStatus::Verified),
            mk("lama_2022.jpg", Some(1_650_000_000), IntegrityStatus::Verified),
            mk("baru_2026.jpg", Some(1_790_000_000), IntegrityStatus::Verified),
            mk("trim_2020.jpg", Some(1_590_000_000), IntegrityStatus::Zeroed),
        ];

        let stats = compute_scan_date_stats(&entries);
        assert_eq!(stats.oldest_deleted_unix, Some(1_590_000_000));
        assert_eq!(stats.oldest_verified_unix, Some(1_650_000_000));
        assert_eq!(stats.newest_deleted_unix, Some(1_790_000_000));
        assert_eq!(stats.oldest_deleted_name.as_deref(), Some("lama_2022.jpg"));
        assert_eq!(stats.verified_deleted_files, 4);
    }
}
