//! Smart Metadata Naming & Timestamp Recovery for carved files and orphaned Recycle Bin items.
//!
//! When filesystem metadata (`$MFT` / directory entries) is overwritten, raw file carving alone
//! produces generic names (`carved_00001.jpg`) with no timestamps. This module inspects the
//! internal headers/metadata of recovered files (zero external dependencies) to extract:
//! - **JPEG / TIFF / Camera RAW**: EXIF `DateTimeOriginal`, `DateTime`, camera `Make`/`Model`
//! - **PNG**: `tIME` timestamp chunk and `tEXt` (`Title`)
//! - **PDF**: `/Title` and `/CreationDate` / `/ModDate`
//! - **Office OOXML / OpenDocument / EPUB**: `docProps/core.xml` / `meta.xml` (`dc:title`, `dcterms:modified`)
//! - **MP4 / MOV / M4V / M4A / 3GP**: `moov -> mvhd` creation/modification time & `©nam` title
//! - **MP3**: ID3v2 (`TIT2` / `TPE1`) and ID3v1 title/artist tags
//! - **FLAC**: `VORBIS_COMMENT` (`ARTIST` / `TITLE`)

use std::collections::HashSet;
use std::io::Read;

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use flate2::read::DeflateDecoder;

use crate::io::RawReader;
use crate::types::FileCategory;

#[derive(Debug, Clone, Default)]
pub struct ExtractedFileMetadata {
    /// Human-readable sanitized filename stem (without extension), if found in internal metadata.
    pub suggested_stem: Option<String>,
    /// Original creation or modification timestamp (Unix seconds) recovered from file metadata.
    pub timestamp_unix: Option<i64>,
}

/// Inspects a carved file on disk (reading only small targeted header/tail slices, never loading
/// huge videos into RAM) to recover meaningful metadata for naming & timestamps.
pub fn extract_file_metadata(
    reader: &dyn RawReader,
    offset: u64,
    size: u64,
    ext: &str,
) -> ExtractedFileMetadata {
    if size < 16 {
        return ExtractedFileMetadata::default();
    }
    let ext_lower = ext.to_ascii_lowercase();
    match ext_lower.as_str() {
        "jpg" | "jpeg" => {
            let len = size.min(128 * 1024) as usize;
            let mut buf = vec![0u8; len];
            if let Ok(n) = reader.read_at(offset, &mut buf) {
                buf.truncate(n);
                return extract_jpeg_exif(&buf);
            }
            ExtractedFileMetadata::default()
        }
        "tif" | "tiff" | "cr2" | "nef" | "arw" | "dng" | "orf" | "rw2" => {
            let len = size.min(128 * 1024) as usize;
            let mut buf = vec![0u8; len];
            if let Ok(n) = reader.read_at(offset, &mut buf) {
                buf.truncate(n);
                return parse_tiff_exif(&buf);
            }
            ExtractedFileMetadata::default()
        }
        "png" => {
            let len = size.min(64 * 1024) as usize;
            let mut buf = vec![0u8; len];
            if let Ok(n) = reader.read_at(offset, &mut buf) {
                buf.truncate(n);
                return extract_png_metadata(&buf);
            }
            ExtractedFileMetadata::default()
        }
        "pdf" => extract_pdf_metadata_reader(reader, offset, size),
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" => {
            let len = size.min(4 * 1024 * 1024) as usize;
            let mut buf = vec![0u8; len];
            if let Ok(n) = reader.read_at(offset, &mut buf) {
                buf.truncate(n);
                return extract_zip_xml_metadata(&buf);
            }
            ExtractedFileMetadata::default()
        }
        "mp4" | "mov" | "m4v" | "m4a" | "3gp" => extract_mp4_metadata_reader(reader, offset, size),
        "mp3" => extract_mp3_metadata_reader(reader, offset, size),
        "flac" => {
            let len = size.min(128 * 1024) as usize;
            let mut buf = vec![0u8; len];
            if let Ok(n) = reader.read_at(offset, &mut buf) {
                buf.truncate(n);
                return extract_flac_metadata(&buf);
            }
            ExtractedFileMetadata::default()
        }
        _ => ExtractedFileMetadata::default(),
    }
}

/// Inspects an already-loaded byte slice (useful for orphaned Recycle Bin `$R*` entries).
pub fn extract_metadata_from_bytes(ext: &str, data: &[u8]) -> ExtractedFileMetadata {
    if data.len() < 16 {
        return ExtractedFileMetadata::default();
    }
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => extract_jpeg_exif(data),
        "tif" | "tiff" | "cr2" | "nef" | "arw" | "dng" | "orf" | "rw2" => parse_tiff_exif(data),
        "png" => extract_png_metadata(data),
        "pdf" => extract_pdf_metadata_bytes(data),
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" => extract_zip_xml_metadata(data),
        "mp4" | "mov" | "m4v" | "m4a" | "3gp" => extract_mp4_metadata_bytes(data),
        "mp3" => extract_mp3_metadata_bytes(data),
        "flac" => extract_flac_metadata(data),
        _ => ExtractedFileMetadata::default(),
    }
}

/// Builds a clean, unique, human-friendly filename for a carved file using recovered metadata.
pub fn build_smart_carved_name(
    meta: &ExtractedFileMetadata,
    ext: &str,
    cat: FileCategory,
    counter: u64,
    used_names_lower: &mut HashSet<String>,
) -> String {
    let prefix = match cat {
        FileCategory::Pictures => "Photo",
        FileCategory::Videos => "Video",
        FileCategory::Documents => "Document",
        FileCategory::Audio => "Audio",
        FileCategory::Archives => "Archive",
        FileCategory::Other => "File",
    };

    let base_stem = if let Some(stem) = meta.suggested_stem.as_deref() {
        stem.to_string()
    } else if let Some(ts) = meta.timestamp_unix {
        if let Some(dt) = Utc.timestamp_opt(ts, 0).single() {
            format!("{}_{}_{:04}", dt.format("%Y-%m-%d_%H%M%S"), prefix, counter)
        } else {
            format!("{prefix}_{counter:05}")
        }
    } else {
        format!("{prefix}_{counter:05}")
    };

    let candidate = format!("{base_stem}.{ext}");
    if used_names_lower.insert(candidate.to_ascii_lowercase()) {
        return candidate;
    }

    for suffix in 2..100_000u64 {
        let dedup = format!("{base_stem}_{suffix}.{ext}");
        if used_names_lower.insert(dedup.to_ascii_lowercase()) {
            return dedup;
        }
    }
    format!("{prefix}_{counter:05}.{ext}")
}

// ==================== Helpers: sanitization & timestamps ====================

const MIN_VALID_UNIX: i64 = 788_918_400; // 1995-01-01

fn validate_unix_ts(ts: i64) -> Option<i64> {
    let max_valid = Utc::now().timestamp() + 172_800;
    if (MIN_VALID_UNIX..=max_valid).contains(&ts) {
        Some(ts)
    } else {
        None
    }
}

fn sanitize_meta_stem(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('\0').trim();
    if trimmed.len() < 2 {
        return None;
    }
    // Reject generic boilerplate titles injected by editors/cameras
    let lower = trimmed.to_ascii_lowercase();
    const GENERIC_TITLES: &[&str] = &[
        "untitled",
        "document",
        "document1",
        "doc1",
        "book1",
        "sheet1",
        "presentation1",
        "slide 1",
        "microsoft word",
        "microsoft excel",
        "microsoft powerpoint",
        "powerpoint presentation",
        "word document",
        "no title",
        "unknown",
        "track",
        "track 1",
        "audio",
        "video",
        "image",
        "default",
        "null",
        "none",
    ];
    if GENERIC_TITLES.contains(&lower.as_str()) {
        return None;
    }

    let mut out = String::with_capacity(trimmed.len().min(64));
    let mut prev_sep = false;
    for ch in trimmed.chars() {
        if out.len() >= 60 {
            break;
        }
        if ch.is_control() {
            continue;
        }
        let mapped = match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if mapped == ' ' || mapped == '_' {
            if !prev_sep && !out.is_empty() {
                out.push(mapped);
                prev_sep = true;
            }
        } else {
            out.push(mapped);
            prev_sep = false;
        }
    }

    let cleaned = out.trim_matches([' ', '_', '.', '-']).to_string();
    if cleaned.len() < 2 {
        return None;
    }
    // Must contain at least 2 alphanumeric characters
    let alnum_count = cleaned.chars().filter(|c| c.is_alphanumeric()).count();
    if alnum_count < 2 {
        return None;
    }
    Some(cleaned)
}

fn parse_exif_datetime(s: &str) -> Option<i64> {
    // Standard EXIF format: "YYYY:MM:DD HH:MM:SS"
    let clean = s.trim().trim_matches('\0');
    if clean.len() < 19 {
        return None;
    }
    let dt = NaiveDateTime::parse_from_str(&clean[..19], "%Y:%m:%d %H:%M:%S").ok()?;
    validate_unix_ts(dt.and_utc().timestamp())
}

fn parse_iso8601_datetime(s: &str) -> Option<i64> {
    let clean = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(clean) {
        return validate_unix_ts(dt.timestamp());
    }
    if clean.len() >= 19 {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(&clean[..19], "%Y-%m-%dT%H:%M:%S") {
            return validate_unix_ts(ndt.and_utc().timestamp());
        }
    }
    if clean.len() >= 10 {
        if let Ok(nd) = NaiveDate::parse_from_str(&clean[..10], "%Y-%m-%d") {
            if let Some(ndt) = nd.and_hms_opt(0, 0, 0) {
                return validate_unix_ts(ndt.and_utc().timestamp());
            }
        }
    }
    None
}

// ==================== 1. JPEG & TIFF / RAW EXIF ====================

fn extract_jpeg_exif(data: &[u8]) -> ExtractedFileMetadata {
    if data.len() < 16 || data[0] != 0xFF || data[1] != 0xD8 {
        return ExtractedFileMetadata::default();
    }
    let mut pos = 2usize;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            break;
        }
        while pos < data.len() && data[pos] == 0xFF {
            pos += 1;
        }
        if pos >= data.len() {
            break;
        }
        let marker = data[pos];
        pos += 1;
        // SOS or EOI -> stop scanning metadata segments
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if matches!(marker, 0xD0..=0xD7 | 0x01) {
            continue;
        }
        if pos + 2 > data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > data.len() {
            break;
        }
        let payload = &data[pos + 2..pos + seg_len];
        if marker == 0xE1 && payload.len() > 14 && &payload[..6] == b"Exif\0\0" {
            let meta = parse_tiff_exif(&payload[6..]);
            if meta.timestamp_unix.is_some() || meta.suggested_stem.is_some() {
                return meta;
            }
        }
        pos += seg_len;
    }
    ExtractedFileMetadata::default()
}

fn parse_tiff_exif(tiff: &[u8]) -> ExtractedFileMetadata {
    if tiff.len() < 16 {
        return ExtractedFileMetadata::default();
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return ExtractedFileMetadata::default(),
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let s = tiff.get(off..off + 2)?;
        Some(if le {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            u16::from_be_bytes([s[0], s[1]])
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let s = tiff.get(off..off + 4)?;
        Some(if le {
            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
        } else {
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        })
    };
    let read_ascii = |count: u32, val_off: usize| -> Option<String> {
        if count == 0 || count > 256 {
            return None;
        }
        let start = if count <= 4 {
            val_off
        } else {
            read_u32(val_off)? as usize
        };
        let end = start.checked_add(count as usize)?;
        let raw = tiff.get(start..end)?;
        let end_nul = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let s = String::from_utf8_lossy(&raw[..end_nul]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };

    let ifd0_off = match read_u32(4) {
        Some(v) => v as usize,
        None => return ExtractedFileMetadata::default(),
    };

    let mut model: Option<String> = None;
    let mut dt_ifd0: Option<i64> = None;
    let mut dt_orig: Option<i64> = None;
    let mut exif_sub_ifd: Option<usize> = None;

    if let Some(count) = read_u16(ifd0_off) {
        let entries = (count as usize).min(128);
        for i in 0..entries {
            let e_off = ifd0_off + 2 + i * 12;
            let Some(tag) = read_u16(e_off) else { break };
            let Some(typ) = read_u16(e_off + 2) else { break };
            let Some(cnt) = read_u32(e_off + 4) else { break };
            match tag {
                0x0110 if typ == 2 => {
                    model = read_ascii(cnt, e_off + 8);
                }
                0x0132 if typ == 2 => {
                    if let Some(s) = read_ascii(cnt, e_off + 8) {
                        dt_ifd0 = parse_exif_datetime(&s);
                    }
                }
                0x8769 => {
                    if let Some(ptr) = read_u32(e_off + 8) {
                        exif_sub_ifd = Some(ptr as usize);
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(sub_off) = exif_sub_ifd {
        if let Some(count) = read_u16(sub_off) {
            let entries = (count as usize).min(128);
            for i in 0..entries {
                let e_off = sub_off + 2 + i * 12;
                let Some(tag) = read_u16(e_off) else { break };
                let Some(typ) = read_u16(e_off + 2) else { break };
                let Some(cnt) = read_u32(e_off + 4) else { break };
                if (tag == 0x9003 || tag == 0x9004) && typ == 2 {
                    if let Some(s) = read_ascii(cnt, e_off + 8) {
                        if let Some(ts) = parse_exif_datetime(&s) {
                            dt_orig = Some(ts);
                            if tag == 0x9003 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let timestamp_unix = dt_orig.or(dt_ifd0);
    let clean_model = model
        .as_deref()
        .and_then(sanitize_meta_stem)
        .map(|m| m.replace(' ', "_"));

    let suggested_stem = match (timestamp_unix, clean_model) {
        (Some(ts), Some(m)) => Utc
            .timestamp_opt(ts, 0)
            .single()
            .map(|dt| format!("{}_{}", dt.format("%Y-%m-%d_%H%M%S"), m)),
        (Some(ts), None) => Utc
            .timestamp_opt(ts, 0)
            .single()
            .map(|dt| format!("IMG_{}", dt.format("%Y%m%d_%H%M%S"))),
        (None, Some(m)) => Some(format!("Photo_{m}")),
        (None, None) => None,
    };

    ExtractedFileMetadata {
        suggested_stem,
        timestamp_unix,
    }
}

// ==================== 2. PNG Metadata ====================

fn extract_png_metadata(data: &[u8]) -> ExtractedFileMetadata {
    if data.len() < 33 || !data.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return ExtractedFileMetadata::default();
    }
    let mut pos = 8usize;
    let mut title: Option<String> = None;
    let mut ts: Option<i64> = None;

    while pos + 12 <= data.len() {
        let len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let ctype = &data[pos + 4..pos + 8];
        let payload_start = pos + 8;
        let Some(payload_end) = payload_start.checked_add(len) else {
            break;
        };
        if payload_end > data.len() {
            break;
        }
        let payload = &data[payload_start..payload_end];

        if ctype == b"tIME" && payload.len() == 7 {
            let year = u16::from_be_bytes([payload[0], payload[1]]) as i32;
            let month = payload[2] as u32;
            let day = payload[3] as u32;
            let hour = payload[4] as u32;
            let min = payload[5] as u32;
            let sec = payload[6] as u32;
            if let Some(nd) = NaiveDate::from_ymd_opt(year, month, day) {
                if let Some(ndt) = nd.and_hms_opt(hour, min, sec) {
                    ts = validate_unix_ts(ndt.and_utc().timestamp());
                }
            }
        } else if ctype == b"tEXt" && title.is_none() {
            if let Some(nul) = payload.iter().position(|&b| b == 0) {
                let key = &payload[..nul];
                if key.eq_ignore_ascii_case(b"Title") {
                    let val = String::from_utf8_lossy(&payload[nul + 1..]);
                    title = sanitize_meta_stem(&val);
                }
            }
        } else if ctype == b"IDAT" || ctype == b"IEND" {
            if title.is_some() && ts.is_some() {
                break;
            }
        }

        let Some(next) = payload_end.checked_add(4) else {
            break;
        };
        pos = next;
    }

    ExtractedFileMetadata {
        suggested_stem: title,
        timestamp_unix: ts,
    }
}

// ==================== 3. PDF Metadata ====================

fn extract_pdf_metadata_reader(reader: &dyn RawReader, offset: u64, size: u64) -> ExtractedFileMetadata {
    let head_len = size.min(32 * 1024) as usize;
    let mut buf = vec![0u8; head_len];
    if let Ok(n) = reader.read_at(offset, &mut buf) {
        buf.truncate(n);
    }
    let mut meta = extract_pdf_metadata_bytes(&buf);
    if (meta.suggested_stem.is_none() || meta.timestamp_unix.is_none()) && size > 32 * 1024 {
        let tail_len = size.min(64 * 1024) as usize;
        let tail_off = offset + size - tail_len as u64;
        let mut tail = vec![0u8; tail_len];
        if let Ok(n) = reader.read_at(tail_off, &mut tail) {
            tail.truncate(n);
            let tail_meta = extract_pdf_metadata_bytes(&tail);
            if meta.suggested_stem.is_none() {
                meta.suggested_stem = tail_meta.suggested_stem;
            }
            if meta.timestamp_unix.is_none() {
                meta.timestamp_unix = tail_meta.timestamp_unix;
            }
        }
    }
    meta
}

fn extract_pdf_metadata_bytes(data: &[u8]) -> ExtractedFileMetadata {
    let title = find_pdf_dict_string(data, b"/Title").and_then(|s| sanitize_meta_stem(&s));
    let ts = find_pdf_dict_string(data, b"/ModDate")
        .or_else(|| find_pdf_dict_string(data, b"/CreationDate"))
        .and_then(|s| parse_pdf_date(&s));

    ExtractedFileMetadata {
        suggested_stem: title,
        timestamp_unix: ts,
    }
}

fn find_pdf_dict_string(data: &[u8], key: &[u8]) -> Option<String> {
    let mut search_from = 0usize;
    while search_from + key.len() + 2 < data.len() {
        let rel = data[search_from..]
            .windows(key.len())
            .position(|w| w == key)?;
        let mut idx = search_from + rel + key.len();
        search_from = idx;

        while idx < data.len() && data[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= data.len() {
            return None;
        }
        if data[idx] == b'(' {
            idx += 1;
            let mut raw = Vec::new();
            let mut depth = 1usize;
            while idx < data.len() && raw.len() < 256 {
                let b = data[idx];
                idx += 1;
                if b == b'\\' && idx < data.len() {
                    let next = data[idx];
                    idx += 1;
                    raw.push(next);
                    continue;
                }
                if b == b'(' {
                    depth += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                raw.push(b);
            }
            if let Some(decoded) = decode_pdf_bytes(&raw) {
                return Some(decoded);
            }
        } else if data[idx] == b'<' && idx + 1 < data.len() && data[idx + 1] != b'<' {
            idx += 1;
            let start = idx;
            while idx < data.len() && data[idx] != b'>' && idx - start < 512 {
                idx += 1;
            }
            let hex_str: String = data[start..idx]
                .iter()
                .filter(|b| b.is_ascii_hexdigit())
                .map(|&b| b as char)
                .collect();
            if let Ok(bytes) = hex::decode(hex_str) {
                if let Some(decoded) = decode_pdf_bytes(&bytes) {
                    return Some(decoded);
                }
            }
        }
    }
    None
}

fn decode_pdf_bytes(raw: &[u8]) -> Option<String> {
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let s = String::from_utf16_lossy(&units);
        return Some(s);
    }
    Some(String::from_utf8_lossy(raw).to_string())
}

fn parse_pdf_date(s: &str) -> Option<i64> {
    // Format: D:YYYYMMDDHHmmSS...
    let clean = s.trim().strip_prefix("D:").unwrap_or(s.trim());
    let digits: String = clean.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year: i32 = digits[0..4].parse().ok()?;
    let month: u32 = digits[4..6].parse().ok()?;
    let day: u32 = digits[6..8].parse().ok()?;
    let hour: u32 = digits.get(8..10).and_then(|v| v.parse().ok()).unwrap_or(0);
    let min: u32 = digits.get(10..12).and_then(|v| v.parse().ok()).unwrap_or(0);
    let sec: u32 = digits.get(12..14).and_then(|v| v.parse().ok()).unwrap_or(0);
    let nd = NaiveDate::from_ymd_opt(year, month, day)?;
    let ndt = nd.and_hms_opt(hour.min(23), min.min(59), sec.min(59))?;
    validate_unix_ts(ndt.and_utc().timestamp())
}

// ==================== 4. Office OOXML / ODF / EPUB (ZIP + XML) ====================

fn extract_zip_xml_metadata(data: &[u8]) -> ExtractedFileMetadata {
    let targets: &[&str] = &["docProps/core.xml", "meta.xml"];
    let mut pos = 0usize;
    while pos + 30 <= data.len() {
        let Some(rel) = data[pos..].windows(4).position(|w| w == b"PK\x03\x04") else {
            break;
        };
        let hdr = pos + rel;
        if hdr + 30 > data.len() {
            break;
        }
        let method = u16::from_le_bytes([data[hdr + 8], data[hdr + 9]]);
        let comp_size = u32::from_le_bytes(data[hdr + 18..hdr + 22].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([data[hdr + 26], data[hdr + 27]]) as usize;
        let extra_len = u16::from_le_bytes([data[hdr + 28], data[hdr + 29]]) as usize;
        let name_start = hdr + 30;
        let Some(name_end) = name_start.checked_add(name_len) else {
            break;
        };
        let Some(data_start) = name_end.checked_add(extra_len) else {
            break;
        };
        if data_start > data.len() {
            break;
        }
        let entry_name = String::from_utf8_lossy(&data[name_start..name_end]);
        let is_target = targets.iter().any(|t| entry_name.eq_ignore_ascii_case(t))
            || entry_name.ends_with(".opf");

        if is_target {
            let max_slice_end = if comp_size > 0 && data_start + comp_size <= data.len() {
                data_start + comp_size
            } else {
                // Data descriptor mode: search up to 64 KB for next PK header
                let limit = (data_start + 64 * 1024).min(data.len());
                data[data_start..limit]
                    .windows(4)
                    .position(|w| w == b"PK\x03\x04" || w == b"PK\x01\x02" || w == b"PK\x07\x08")
                    .map(|p| data_start + p)
                    .unwrap_or(limit)
            };
            let raw_payload = &data[data_start..max_slice_end];
            let xml_bytes = if method == 0 {
                Some(raw_payload.to_vec())
            } else if method == 8 {
                let mut dec = DeflateDecoder::new(raw_payload);
                let mut out = Vec::new();
                let mut limited = dec.by_ref().take(128 * 1024);
                if limited.read_to_end(&mut out).is_ok() && !out.is_empty() {
                    Some(out)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(xml) = xml_bytes {
                let text = String::from_utf8_lossy(&xml);
                let title = extract_xml_tag(&text, "dc:title")
                    .or_else(|| extract_xml_tag(&text, "title"))
                    .and_then(|t| sanitize_meta_stem(&unescape_xml_basic(&t)));
                let ts = extract_xml_tag(&text, "dcterms:modified")
                    .or_else(|| extract_xml_tag(&text, "dcterms:created"))
                    .or_else(|| extract_xml_tag(&text, "dc:date"))
                    .or_else(|| extract_xml_tag(&text, "meta:creation-date"))
                    .and_then(|d| parse_iso8601_datetime(&d));
                if title.is_some() || ts.is_some() {
                    return ExtractedFileMetadata {
                        suggested_stem: title,
                        timestamp_unix: ts,
                    };
                }
            }
        }

        pos = if comp_size > 0 && data_start + comp_size > hdr + 4 {
            data_start + comp_size
        } else {
            data_start.max(hdr + 4)
        };
    }
    ExtractedFileMetadata::default()
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let start_idx = xml.find(&open_prefix)?;
    let after_open = &xml[start_idx + open_prefix.len()..];
    let gt = after_open.find('>')?;
    // Self-closing tag `<dc:title/>`
    if gt > 0 && after_open.as_bytes()[gt - 1] == b'/' {
        return None;
    }
    let body = &after_open[gt + 1..];
    let end = body.find(&close_tag)?;
    let val = body[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn unescape_xml_basic(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

// ==================== 5. MP4 / MOV (`moov/mvhd` + `©nam`) ====================

fn extract_mp4_metadata_reader(reader: &dyn RawReader, offset: u64, size: u64) -> ExtractedFileMetadata {
    let mut cur = 0u64;
    let mut hdr = [0u8; 16];
    let mut atoms = 0usize;

    while cur + 8 <= size && atoms < 64 {
        atoms += 1;
        let Ok(n) = reader.read_at(offset + cur, &mut hdr) else {
            break;
        };
        if n < 8 {
            break;
        }
        let sz32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let kind = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (box_size, header_len) = if sz32 == 1 {
            if n < 16 {
                break;
            }
            (u64::from_be_bytes(hdr[8..16].try_into().unwrap()), 16u64)
        } else if sz32 == 0 {
            (size - cur, 8u64)
        } else {
            (sz32, 8u64)
        };
        if box_size < header_len || cur + box_size > size {
            break;
        }

        if &kind == b"moov" {
            let moov_len = (box_size - header_len).min(2 * 1024 * 1024) as usize;
            let mut moov_buf = vec![0u8; moov_len];
            if let Ok(rn) = reader.read_at(offset + cur + header_len, &mut moov_buf) {
                moov_buf.truncate(rn);
                return parse_moov_metadata(&moov_buf);
            }
            break;
        }
        cur += box_size;
    }
    ExtractedFileMetadata::default()
}

fn extract_mp4_metadata_bytes(data: &[u8]) -> ExtractedFileMetadata {
    let mut cur = 0usize;
    let mut atoms = 0usize;
    while cur + 8 <= data.len() && atoms < 64 {
        atoms += 1;
        let sz32 = u32::from_be_bytes(data[cur..cur + 4].try_into().unwrap()) as usize;
        let kind = &data[cur + 4..cur + 8];
        let (box_size, header_len) = if sz32 == 1 && cur + 16 <= data.len() {
            (
                u64::from_be_bytes(data[cur + 8..cur + 16].try_into().unwrap()) as usize,
                16usize,
            )
        } else if sz32 == 0 {
            (data.len() - cur, 8usize)
        } else {
            (sz32, 8usize)
        };
        if box_size < header_len || cur + box_size > data.len() {
            break;
        }
        if kind == b"moov" {
            return parse_moov_metadata(&data[cur + header_len..cur + box_size]);
        }
        cur += box_size;
    }
    ExtractedFileMetadata::default()
}

fn parse_moov_metadata(moov: &[u8]) -> ExtractedFileMetadata {
    const MP4_EPOCH_DELTA: i64 = 2_082_844_800; // 1904-01-01 to 1970-01-01
    let mut ts: Option<i64> = None;
    let mut title: Option<String> = None;

    let mut pos = 0usize;
    while pos + 8 <= moov.len() {
        let sz = u32::from_be_bytes(moov[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &moov[pos + 4..pos + 8];
        if sz < 8 || pos + sz > moov.len() {
            break;
        }
        let body = &moov[pos + 8..pos + sz];
        if kind == b"mvhd" && body.len() >= 12 {
            let version = body[0];
            if version == 0 && body.len() >= 12 {
                let created = u32::from_be_bytes(body[4..8].try_into().unwrap()) as i64;
                let modified = u32::from_be_bytes(body[8..12].try_into().unwrap()) as i64;
                let chosen = if created > MP4_EPOCH_DELTA {
                    created
                } else {
                    modified
                };
                ts = validate_unix_ts(chosen - MP4_EPOCH_DELTA);
            } else if version == 1 && body.len() >= 20 {
                let created = u64::from_be_bytes(body[4..12].try_into().unwrap()) as i64;
                let modified = u64::from_be_bytes(body[12..20].try_into().unwrap()) as i64;
                let chosen = if created > MP4_EPOCH_DELTA {
                    created
                } else {
                    modified
                };
                ts = validate_unix_ts(chosen - MP4_EPOCH_DELTA);
            }
        } else if kind == b"udta" {
            // Search for `©nam` (\xA9nam) atom inside udta/meta/ilst
            if let Some(p) = body.windows(4).position(|w| w == [0xA9, b'n', b'a', b'm']) {
                if let Some(dpos) = body[p..].windows(4).position(|w| w == b"data") {
                    let abs = p + dpos;
                    if abs >= 4 && abs + 12 <= body.len() {
                        let dsz = u32::from_be_bytes(body[abs - 4..abs].try_into().unwrap()) as usize;
                        if dsz > 16 && abs - 4 + dsz <= body.len() {
                            let raw_str = &body[abs + 12..abs - 4 + dsz];
                            let s = String::from_utf8_lossy(raw_str);
                            title = sanitize_meta_stem(&s);
                        }
                    }
                }
            }
        }
        pos += sz;
    }

    let suggested_stem = title.or_else(|| {
        ts.and_then(|t| {
            Utc.timestamp_opt(t, 0)
                .single()
                .map(|dt| format!("VID_{}", dt.format("%Y%m%d_%H%M%S")))
        })
    });

    ExtractedFileMetadata {
        suggested_stem,
        timestamp_unix: ts,
    }
}

// ==================== 6. MP3 (ID3v2 + ID3v1) ====================

fn extract_mp3_metadata_reader(reader: &dyn RawReader, offset: u64, size: u64) -> ExtractedFileMetadata {
    let head_len = size.min(64 * 1024) as usize;
    let mut head = vec![0u8; head_len];
    if let Ok(n) = reader.read_at(offset, &mut head) {
        head.truncate(n);
    }
    let meta = parse_id3v2(&head);
    if meta.suggested_stem.is_some() {
        return meta;
    }
    if size >= 128 {
        let mut tail = [0u8; 128];
        if let Ok(128) = reader.read_at(offset + size - 128, &mut tail) {
            return parse_id3v1(&tail);
        }
    }
    ExtractedFileMetadata::default()
}

fn extract_mp3_metadata_bytes(data: &[u8]) -> ExtractedFileMetadata {
    let meta = parse_id3v2(data);
    if meta.suggested_stem.is_some() {
        return meta;
    }
    if data.len() >= 128 {
        return parse_id3v1(&data[data.len() - 128..]);
    }
    ExtractedFileMetadata::default()
}

fn parse_id3v2(data: &[u8]) -> ExtractedFileMetadata {
    if data.len() < 20 || &data[0..3] != b"ID3" {
        return ExtractedFileMetadata::default();
    }
    let ver_major = data[3];
    if ver_major != 3 && ver_major != 4 {
        return ExtractedFileMetadata::default();
    }
    let tag_size = (((data[6] & 0x7F) as usize) << 21)
        | (((data[7] & 0x7F) as usize) << 14)
        | (((data[8] & 0x7F) as usize) << 7)
        | ((data[9] & 0x7F) as usize);
    let end = (10 + tag_size).min(data.len());
    let mut pos = 10usize;
    let mut title: Option<String> = None;
    let mut artist: Option<String> = None;

    while pos + 10 <= end {
        let frame_id = &data[pos..pos + 4];
        if frame_id[0] == 0 {
            break;
        }
        let frame_size = if ver_major == 4 {
            (((data[pos + 4] & 0x7F) as usize) << 21)
                | (((data[pos + 5] & 0x7F) as usize) << 14)
                | (((data[pos + 6] & 0x7F) as usize) << 7)
                | ((data[pos + 7] & 0x7F) as usize)
        } else {
            u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize
        };
        if frame_size == 0 || pos + 10 + frame_size > end {
            break;
        }
        let payload = &data[pos + 10..pos + 10 + frame_size];
        if frame_id == b"TIT2" && title.is_none() {
            title = decode_id3_text(payload).and_then(|s| sanitize_meta_stem(&s));
        } else if frame_id == b"TPE1" && artist.is_none() {
            artist = decode_id3_text(payload).and_then(|s| sanitize_meta_stem(&s));
        }
        pos += 10 + frame_size;
    }

    let suggested_stem = match (artist, title) {
        (Some(a), Some(t)) => sanitize_meta_stem(&format!("{a} - {t}")),
        (None, Some(t)) => Some(t),
        (Some(a), None) => Some(a),
        (None, None) => None,
    };

    ExtractedFileMetadata {
        suggested_stem,
        timestamp_unix: None,
    }
}

fn decode_id3_text(payload: &[u8]) -> Option<String> {
    if payload.len() < 2 {
        return None;
    }
    let encoding = payload[0];
    let body = &payload[1..];
    match encoding {
        0 | 3 => {
            let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
            Some(String::from_utf8_lossy(&body[..end]).to_string())
        }
        1 => {
            // UTF-16 with BOM
            if body.len() < 2 {
                return None;
            }
            let (le, slice) = if body[0] == 0xFF && body[1] == 0xFE {
                (true, &body[2..])
            } else if body[0] == 0xFE && body[1] == 0xFF {
                (false, &body[2..])
            } else {
                (true, body)
            };
            let mut units = Vec::new();
            for pair in slice.chunks_exact(2) {
                let u = if le {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                };
                if u == 0 {
                    break;
                }
                units.push(u);
            }
            Some(String::from_utf16_lossy(&units))
        }
        2 => {
            // UTF-16BE without BOM
            let mut units = Vec::new();
            for pair in body.chunks_exact(2) {
                let u = u16::from_be_bytes([pair[0], pair[1]]);
                if u == 0 {
                    break;
                }
                units.push(u);
            }
            Some(String::from_utf16_lossy(&units))
        }
        _ => None,
    }
}

fn parse_id3v1(tail: &[u8]) -> ExtractedFileMetadata {
    if tail.len() < 128 || &tail[0..3] != b"TAG" {
        return ExtractedFileMetadata::default();
    }
    let title = sanitize_meta_stem(&String::from_utf8_lossy(&tail[3..33]));
    let artist = sanitize_meta_stem(&String::from_utf8_lossy(&tail[33..63]));
    let suggested_stem = match (artist, title) {
        (Some(a), Some(t)) => sanitize_meta_stem(&format!("{a} - {t}")),
        (None, Some(t)) => Some(t),
        (Some(a), None) => Some(a),
        (None, None) => None,
    };
    ExtractedFileMetadata {
        suggested_stem,
        timestamp_unix: None,
    }
}

// ==================== 7. FLAC Vorbis Comment ====================

fn extract_flac_metadata(data: &[u8]) -> ExtractedFileMetadata {
    if data.len() < 12 || &data[0..4] != b"fLaC" {
        return ExtractedFileMetadata::default();
    }
    let mut pos = 4usize;
    let mut blocks = 0usize;
    while pos + 4 <= data.len() && blocks < 32 {
        blocks += 1;
        let header = data[pos];
        let is_last = (header & 0x80) != 0;
        let btype = header & 0x7F;
        let len = ((data[pos + 1] as usize) << 16)
            | ((data[pos + 2] as usize) << 8)
            | (data[pos + 3] as usize);
        pos += 4;
        if pos + len > data.len() {
            break;
        }
        if btype == 4 {
            // VORBIS_COMMENT
            let block = &data[pos..pos + len];
            if block.len() >= 8 {
                let vendor_len = u32::from_le_bytes(block[0..4].try_into().unwrap()) as usize;
                let mut cur = 4 + vendor_len;
                if cur + 4 <= block.len() {
                    let count = u32::from_le_bytes(block[cur..cur + 4].try_into().unwrap()) as usize;
                    cur += 4;
                    let mut artist: Option<String> = None;
                    let mut title: Option<String> = None;
                    for _ in 0..count.min(64) {
                        if cur + 4 > block.len() {
                            break;
                        }
                        let clen =
                            u32::from_le_bytes(block[cur..cur + 4].try_into().unwrap()) as usize;
                        cur += 4;
                        if cur + clen > block.len() {
                            break;
                        }
                        let entry = String::from_utf8_lossy(&block[cur..cur + clen]);
                        cur += clen;
                        if let Some((k, v)) = entry.split_once('=') {
                            if k.eq_ignore_ascii_case("TITLE") && title.is_none() {
                                title = sanitize_meta_stem(v);
                            } else if k.eq_ignore_ascii_case("ARTIST") && artist.is_none() {
                                artist = sanitize_meta_stem(v);
                            }
                        }
                    }
                    let suggested_stem = match (artist, title) {
                        (Some(a), Some(t)) => sanitize_meta_stem(&format!("{a} - {t}")),
                        (None, Some(t)) => Some(t),
                        (Some(a), None) => Some(a),
                        (None, None) => None,
                    };
                    return ExtractedFileMetadata {
                        suggested_stem,
                        timestamp_unix: None,
                    };
                }
            }
        }
        pos += len;
        if is_last {
            break;
        }
    }
    ExtractedFileMetadata::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_pdf_title_and_creation_date() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Title (Skripsi Bab 3 Revisi) /CreationDate (D:20250814193205+07'00') >>\nendobj\n%%EOF\n";
        let meta = extract_metadata_from_bytes("pdf", pdf);
        assert_eq!(meta.suggested_stem.as_deref(), Some("Skripsi Bab 3 Revisi"));
        assert!(meta.timestamp_unix.is_some());
    }

    #[test]
    fn extracts_mp3_id3v2_artist_and_title() {
        let mut mp3 = Vec::new();
        let mut frames = Vec::new();
        // TPE1 frame
        let artist_payload = b"\x03Sheila On 7";
        frames.extend_from_slice(b"TPE1");
        frames.extend_from_slice(&(artist_payload.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(artist_payload);
        // TIT2 frame
        let title_payload = b"\x03Dan";
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&(title_payload.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(title_payload);

        mp3.extend_from_slice(b"ID3\x03\x00\x00");
        let sz = frames.len();
        mp3.push(((sz >> 21) & 0x7F) as u8);
        mp3.push(((sz >> 14) & 0x7F) as u8);
        mp3.push(((sz >> 7) & 0x7F) as u8);
        mp3.push((sz & 0x7F) as u8);
        mp3.extend_from_slice(&frames);
        mp3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);

        let meta = extract_metadata_from_bytes("mp3", &mp3);
        assert_eq!(meta.suggested_stem.as_deref(), Some("Sheila On 7 - Dan"));
    }

    #[test]
    fn extracts_mp4_mvhd_creation_timestamp_and_name() {
        // 2025-11-02 14:10:00 UTC => unix 1762092600 => mp4 epoch + 2_082_844_800 = 3_844_937_400
        let unix_expected: i64 = 1_762_092_600;
        let mp4_time = (unix_expected + 2_082_844_800) as u32;

        let mut mvhd = vec![0u8; 108];
        mvhd[0..4].copy_from_slice(&(108u32).to_be_bytes());
        mvhd[4..8].copy_from_slice(b"mvhd");
        mvhd[12..16].copy_from_slice(&mp4_time.to_be_bytes());
        mvhd[16..20].copy_from_slice(&mp4_time.to_be_bytes());

        let mut moov = Vec::new();
        moov.extend_from_slice(&((8 + mvhd.len()) as u32).to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&mvhd);

        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&20u32.to_be_bytes());
        mp4.extend_from_slice(b"ftypisom\x00\x00\x02\x00isom");
        mp4.extend_from_slice(&moov);

        let meta = extract_metadata_from_bytes("mp4", &mp4);
        assert_eq!(meta.timestamp_unix, Some(unix_expected));
        assert_eq!(meta.suggested_stem.as_deref(), Some("VID_20251102_141000"));
    }

    #[test]
    fn extracts_jpeg_exif_date_and_camera_model() {
        // Build minimal little-endian TIFF EXIF inside JPEG APP1
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at offset 8
        // IFD0: 2 entries (Model=0x0110, DateTime=0x0132)
        tiff.extend_from_slice(&2u16.to_le_bytes());
        let data_start = 8 + 2 + 2 * 12 + 4; // 38
        let model_bytes = b"Canon EOS R6\0";
        let date_bytes = b"2025:08:14 19:32:05\0";
        // Entry 1: Model
        tiff.extend_from_slice(&0x0110u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(model_bytes.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&(data_start as u32).to_le_bytes());
        // Entry 2: DateTime
        tiff.extend_from_slice(&0x0132u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(date_bytes.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&((data_start + model_bytes.len()) as u32).to_le_bytes());
        // Next IFD = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(model_bytes);
        tiff.extend_from_slice(date_bytes);

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let seg_len = (2 + 6 + tiff.len()) as u16;
        jpg.extend_from_slice(&seg_len.to_be_bytes());
        jpg.extend_from_slice(b"Exif\0\0");
        jpg.extend_from_slice(&tiff);
        jpg.extend_from_slice(&[0xFF, 0xD9]);

        let meta = extract_metadata_from_bytes("jpg", &jpg);
        assert_eq!(
            meta.suggested_stem.as_deref(),
            Some("2025-08-14_193205_Canon_EOS_R6")
        );
        assert!(meta.timestamp_unix.is_some());
    }
}
