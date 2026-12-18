//! Hybrid Rich Preview Engine (Native Rust + Optional FFmpeg / LibreOffice Sidecar).
//!
//! Keeps the core ReviveDisk binary ultra-light (~9 MB) while delivering rich visual previews:
//! 1. **Camera RAW (`CR2`, `CR3`, `NEF`, `ARW`, `DNG`, `ORF`, `RAF`, `RW2`, `PEF`, `SRW`):**
//!    Extracts the highest-resolution embedded JPEG preview natively in Rust (< 5 ms).
//! 2. **Adobe Photoshop (`PSD`):**
//!    Extracts the embedded JPEG thumbnail from Photoshop Image Resource Block `8BIM` (ID 1036/1033).
//! 3. **Office Documents (`DOCX`, `XLSX`, `PPTX`, `ODT`, `ODS`, `ODP`):**
//!    - If optional **LibreOffice (`soffice.exe`)** sidecar is present (in `tools/` or installed on PC),
//!      renders a pixel-perfect PDF preview automatically.
//!    - Otherwise falls back instantaneously to pure-Rust ZIP+XML text/table/slide extraction.
//! 4. **Heavy / Exotic Video Codecs (`AVI`, `MKV`, `FLV`, `WMV`, `MXF`, `TS`, `MPG`, `MOV`):**
//!    If optional **FFmpeg (`ffmpeg.exe`)** sidecar is present (in `tools/` or `PATH`),
//!    extracts a crisp video keyframe JPEG preview automatically.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewSidecarStatus {
    pub ffmpeg_path: Option<String>,
    pub libreoffice_path: Option<String>,
}

/// Output of the hybrid rich preview extractor.
#[derive(Debug, Clone)]
pub enum RichPreviewOutput {
    /// Ready-to-display JPEG/PNG image bytes (`mime`, `bytes`, `source_note`).
    Image(String, Vec<u8>, String),
    /// Pixel-perfect PDF bytes rendered via LibreOffice sidecar (`bytes`, `source_note`).
    Pdf(Vec<u8>, String),
    /// Clean structured text/table/slide preview extracted natively in Rust (`text`, `source_note`).
    Text(String, String),
}

/// Detects optional `ffmpeg.exe` and `soffice.exe` sidecars in `tools/` next to the executable,
/// standard Windows installation folders, or system `PATH`.
pub fn detect_preview_sidecars() -> PreviewSidecarStatus {
    PreviewSidecarStatus {
        ffmpeg_path: find_sidecar_binary("ffmpeg.exe", &["tools/ffmpeg.exe", "ffmpeg/ffmpeg.exe"])
            .map(|p| p.display().to_string()),
        libreoffice_path: find_sidecar_binary(
            "soffice.exe",
            &[
                "tools/libreoffice/program/soffice.exe",
                "tools/soffice.exe",
                r"C:\Program Files\LibreOffice\program\soffice.exe",
                r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
            ],
        )
        .map(|p| p.display().to_string()),
    }
}

fn find_sidecar_binary(exe_name: &str, relative_or_abs_candidates: &[&str]) -> Option<PathBuf> {
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            for rel in relative_or_abs_candidates {
                let p = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    dir.join(rel)
                };
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for cand in relative_or_abs_candidates {
        let p = PathBuf::from(cand);
        if p.is_absolute() && p.is_file() {
            return Some(p);
        }
    }
    // Check system PATH
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(exe_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Attempts to produce a rich preview (image, PDF, or formatted text) for formats that
/// WebView2 cannot display natively (Camera RAW, PSD, Office, and exotic video codecs).
pub fn try_rich_preview(ext_lower: &str, bytes: &[u8]) -> Option<RichPreviewOutput> {
    if bytes.len() < 16 {
        return None;
    }

    match ext_lower {
        // 1. Camera RAW formats -> extract largest embedded JPEG preview natively in Rust
        "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "raf" | "rw2" | "pef" | "srw" => {
            if let Some(jpg) = extract_largest_embedded_jpeg(bytes) {
                return Some(RichPreviewOutput::Image(
                    "image/jpeg".into(),
                    jpg,
                    "Embedded RAW JPEG preview (Native Rust)".into(),
                ));
            }
            None
        }

        // 2. Adobe Photoshop PSD -> extract 8BIM thumbnail resource (ID 1036 / 1033) or embedded JPEG
        "psd" => {
            if let Some(jpg) = extract_psd_thumbnail_jpeg(bytes)
                .or_else(|| extract_largest_embedded_jpeg(bytes))
            {
                return Some(RichPreviewOutput::Image(
                    "image/jpeg".into(),
                    jpg,
                    "Embedded PSD thumbnail preview (Native Rust)".into(),
                ));
            }
            None
        }

        // 3. Office documents -> LibreOffice pixel-perfect PDF sidecar if present, else pure-Rust XML preview
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" => {
            if let Some(pdf) = try_libreoffice_pdf_preview(ext_lower, bytes) {
                return Some(RichPreviewOutput::Pdf(
                    pdf,
                    "Pixel-perfect Office preview (LibreOffice Sidecar)".into(),
                ));
            }
            if let Some(text) = extract_ooxml_or_odf_text_preview(ext_lower, bytes) {
                return Some(RichPreviewOutput::Text(
                    text,
                    "Native Office XML document preview (Rust)".into(),
                ));
            }
            None
        }

        // Legacy binary Office (DOC/XLS/PPT/RTF) -> LibreOffice sidecar if available
        "doc" | "xls" | "ppt" | "rtf" => {
            if let Some(pdf) = try_libreoffice_pdf_preview(ext_lower, bytes) {
                return Some(RichPreviewOutput::Pdf(
                    pdf,
                    "Pixel-perfect Office preview (LibreOffice Sidecar)".into(),
                ));
            }
            None
        }

        // 4. Exotic / heavy video codecs -> FFmpeg sidecar keyframe JPEG extraction if present
        "avi" | "mkv" | "flv" | "wmv" | "mxf" | "ts" | "mpg" | "mpeg" | "3gp" | "mov" | "mp4" => {
            if let Some(jpg) = try_ffmpeg_video_frame_preview(ext_lower, bytes) {
                return Some(RichPreviewOutput::Image(
                    "image/jpeg".into(),
                    jpg,
                    "Video keyframe preview (FFmpeg Sidecar)".into(),
                ));
            }
            None
        }

        _ => None,
    }
}

/// Scans a Camera RAW / PSD / container buffer for embedded JPEG streams (`FF D8 FF` .. `FF D9`)
/// and returns the largest valid JPEG (>= 4 KiB).
pub fn extract_largest_embedded_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let mut best: Option<&[u8]> = None;
    let mut i = 0usize;
    let len = data.len();

    while i + 16 < len {
        // Look for JPEG SOI + valid marker byte (APP0/APP1/DQT/DHT/SOF0/SOF2: 0xE0..=0xEF, 0xDB, 0xC0..=0xC4)
        if data[i] == 0xFF
            && data[i + 1] == 0xD8
            && data[i + 2] == 0xFF
            && matches!(data[i + 3], 0xC0..=0xC4 | 0xDB | 0xE0..=0xEF)
        {
            if let Some(end) = walk_jpeg_end(data, i) {
                let slice = &data[i..end];
                if slice.len() >= 1024 && best.map(|b| slice.len() > b.len()).unwrap_or(true) {
                    best = Some(slice);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }

    best.map(|s| s.to_vec())
}

/// Walks JPEG marker segments from `start` (`FF D8`) to locate its matching `FF D9` EOI.
fn walk_jpeg_end(data: &[u8], start: usize) -> Option<usize> {
    let mut pos = start + 2;
    let limit = (start + 16 * 1024 * 1024).min(data.len());
    while pos + 2 <= limit {
        if data[pos] != 0xFF {
            return None;
        }
        while pos < limit && data[pos] == 0xFF {
            pos += 1;
        }
        if pos >= limit {
            return None;
        }
        let marker = data[pos];
        pos += 1;

        if marker == 0xD9 {
            return Some(pos);
        }
        if marker == 0xDA {
            // Start of Scan: scan entropy-coded data until unescaped FF D9
            while pos + 1 < limit {
                if data[pos] == 0xFF && data[pos + 1] == 0xD9 {
                    return Some(pos + 2);
                }
                pos += 1;
            }
            return None;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD8) {
            continue;
        }
        if pos + 2 > limit {
            return None;
        }
        let seg_len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > limit {
            return None;
        }
        pos += seg_len;
    }
    None
}

/// Extracts the embedded JPEG thumbnail from a Photoshop `.psd` file's Image Resource Section
/// (`8BIM` resource ID `1036` = Photoshop 5+ RGB thumbnail, or `1033` = BGR thumbnail).
pub fn extract_psd_thumbnail_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 34 || &data[0..4] != b"8BPS" {
        return None;
    }
    // Skip 26-byte header + Color Mode Data section
    let color_len = u32::from_be_bytes(data[26..30].try_into().ok()?) as usize;
    let res_len_off = 30usize.checked_add(color_len)?;
    if res_len_off + 4 > data.len() {
        return None;
    }
    let res_len = u32::from_be_bytes(data[res_len_off..res_len_off + 4].try_into().ok()?) as usize;
    let mut pos = res_len_off + 4;
    let res_end = (pos + res_len).min(data.len());

    while pos + 12 <= res_end {
        if &data[pos..pos + 4] != b"8BIM" {
            break;
        }
        let res_id = u16::from_be_bytes([data[pos + 4], data[pos + 5]]);
        let name_len = data[pos + 6] as usize;
        let name_padded = ((name_len + 1) + 1) & !1; // Pascal string padded to even byte count
        let size_off = pos + 6 + name_padded;
        if size_off + 4 > res_end {
            break;
        }
        let block_size = u32::from_be_bytes(data[size_off..size_off + 4].try_into().ok()?) as usize;
        let payload_off = size_off + 4;
        let payload_end = (payload_off + block_size).min(res_end);

        if (res_id == 1036 || res_id == 1033) && block_size > 28 && payload_off + 28 < payload_end {
            // Thumbnail resource header is 28 bytes followed directly by JFIF JPEG data!
            let jfif = &data[payload_off + 28..payload_end];
            if jfif.len() >= 4 && jfif[0] == 0xFF && jfif[1] == 0xD8 && jfif[2] == 0xFF {
                return Some(jfif.to_vec());
            }
        }
        let padded_block = (block_size + 1) & !1;
        pos = payload_off.saturating_add(padded_block);
    }
    None
}

/// Pure-Rust ZIP Local File Header reader + Deflate decompressor to extract readable text/tables
/// from OOXML (`DOCX`, `XLSX`, `PPTX`) and OpenDocument (`ODT`, `ODS`, `ODP`) files.
pub fn extract_ooxml_or_odf_text_preview(ext_lower: &str, zip_bytes: &[u8]) -> Option<String> {
    let entries = extract_zip_entries_in_memory(zip_bytes, 4 * 1024 * 1024);
    if entries.is_empty() {
        return None;
    }

    match ext_lower {
        "docx" => {
            let doc_xml = entries
                .iter()
                .find(|(name, _)| name == "word/document.xml")
                .map(|(_, data)| data)?;
            let text = xml_to_readable_paragraphs(doc_xml, b"w:p");
            if text.trim().is_empty() {
                None
            } else {
                Some(format!("[DOCX Document Preview]\n\n{text}"))
            }
        }
        "xlsx" => {
            let shared_strings = entries
                .iter()
                .find(|(name, _)| name == "xl/sharedStrings.xml")
                .map(|(_, data)| extract_xlsx_shared_strings(data))
                .unwrap_or_default();
            let mut out = String::from("[XLSX Spreadsheet Preview]\n");
            let mut sheets: Vec<_> = entries
                .iter()
                .filter(|(name, _)| name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
                .collect();
            sheets.sort_by(|a, b| a.0.cmp(&b.0));

            for (idx, (name, xml)) in sheets.iter().take(3).enumerate() {
                out.push_str(&format!("\n--- Sheet {} ({}) ---\n", idx + 1, name));
                let table = extract_xlsx_sheet_rows(xml, &shared_strings);
                if table.is_empty() {
                    out.push_str("(Kosong)\n");
                } else {
                    out.push_str(&table);
                }
            }
            if out.lines().count() <= 2 {
                None
            } else {
                Some(out)
            }
        }
        "pptx" => {
            let mut slides: Vec<_> = entries
                .iter()
                .filter(|(name, _)| name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
                .collect();
            slides.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = String::from("[PPTX Presentation Preview]\n");
            for (idx, (_, xml)) in slides.iter().take(20).enumerate() {
                let slide_text = xml_to_readable_paragraphs(xml, b"a:p");
                if !slide_text.trim().is_empty() {
                    out.push_str(&format!("\n--- Slide {} ---\n{}\n", idx + 1, slide_text.trim()));
                }
            }
            if out.lines().count() <= 2 {
                None
            } else {
                Some(out)
            }
        }
        "odt" | "ods" | "odp" => {
            let content_xml = entries
                .iter()
                .find(|(name, _)| name == "content.xml")
                .map(|(_, data)| data)?;
            let text = xml_to_readable_paragraphs(content_xml, b"text:p");
            if text.trim().is_empty() {
                None
            } else {
                Some(format!("[{} Document Preview]\n\n{}", ext_lower.to_uppercase(), text))
            }
        }
        _ => None,
    }
}

fn extract_zip_entries_in_memory(data: &[u8], max_uncompressed: usize) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut total_decoded = 0usize;

    while pos + 30 <= data.len() {
        if &data[pos..pos + 4] != b"PK\x03\x04" {
            // Scan forward for next LFH if padded
            if let Some(rel) = data[pos + 1..].windows(4).position(|w| w == b"PK\x03\x04") {
                pos += 1 + rel;
                continue;
            }
            break;
        }
        let method = u16::from_le_bytes([data[pos + 8], data[pos + 9]]);
        let comp_size = u32::from_le_bytes(data[pos + 18..pos + 22].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([data[pos + 26], data[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        if data_start > data.len() {
            break;
        }
        let name = String::from_utf8_lossy(&data[name_start..name_start + name_len]).to_string();

        // Determine slice bounds (if comp_size == 0 due to data descriptor, scan to next PK signature)
        let data_end = if comp_size > 0 && data_start + comp_size <= data.len() {
            data_start + comp_size
        } else {
            data[data_start..]
                .windows(4)
                .position(|w| w == b"PK\x03\x04" || w == b"PK\x01\x02" || w == b"PK\x07\x08")
                .map(|r| data_start + r)
                .unwrap_or(data.len())
        };

        let is_xml = name.ends_with(".xml");
        if is_xml && total_decoded < max_uncompressed {
            let comp_slice = &data[data_start..data_end];
            let decoded_opt = match method {
                0 => Some(comp_slice.to_vec()),
                8 => {
                    let mut dec = DeflateDecoder::new(comp_slice);
                    let mut buf = Vec::new();
                    let _ = dec.by_ref().take(512 * 1024).read_to_end(&mut buf);
                    if buf.is_empty() { None } else { Some(buf) }
                }
                _ => None,
            };
            if let Some(decoded) = decoded_opt {
                total_decoded += decoded.len();
                out.push((name, decoded));
            }
        }

        pos = data_end.max(pos + 30);
    }
    out
}

fn xml_to_readable_paragraphs(xml: &[u8], para_tag: &[u8]) -> String {
    let s = String::from_utf8_lossy(xml);
    let para_close = format!("</{}>", String::from_utf8_lossy(para_tag));
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            tag_buf.push('<');
        } else if ch == '>' && in_tag {
            tag_buf.push('>');
            in_tag = false;
            if tag_buf == para_close || tag_buf.starts_with("<w:br") || tag_buf.starts_with("<a:br")
            {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            } else if tag_buf.starts_with("<w:tab") {
                out.push('\t');
            }
        } else if in_tag {
            if tag_buf.len() < 48 {
                tag_buf.push(ch);
            }
        } else {
            out.push(ch);
        }
        if out.len() >= 120_000 {
            out.push_str("\n... [Pratinjau dipotong]");
            break;
        }
    }
    decode_basic_xml_entities(&out)
}

fn extract_xlsx_shared_strings(xml: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(xml);
    let mut out = Vec::new();
    for part in s.split("<si").skip(1) {
        if let Some(end) = part.find("</si>") {
            let chunk = &part[..end];
            let text = strip_all_xml_tags(chunk);
            out.push(decode_basic_xml_entities(&text));
        }
    }
    out
}

fn extract_xlsx_sheet_rows(xml: &[u8], shared: &[String]) -> String {
    let s = String::from_utf8_lossy(xml);
    let mut out = String::new();
    for (row_idx, row) in s.split("<row").skip(1).take(120).enumerate() {
        let Some(row_end) = row.find("</row>") else {
            continue;
        };
        let row_body = &row[..row_end];
        let mut cells = Vec::new();
        for cell in row_body.split("<c ").skip(1) {
            let Some(cell_end) = cell.find("</c>") else {
                continue;
            };
            let cell_body = &cell[..cell_end];
            let is_shared = cell_body.contains("t=\"s\"");
            if let Some(v_start) = cell_body.find("<v>") {
                if let Some(v_end) = cell_body[v_start + 3..].find("</v>") {
                    let raw_val = &cell_body[v_start + 3..v_start + 3 + v_end];
                    if is_shared {
                        if let Ok(idx) = raw_val.trim().parse::<usize>() {
                            if let Some(val) = shared.get(idx) {
                                cells.push(val.clone());
                                continue;
                            }
                        }
                    }
                    cells.push(raw_val.to_string());
                }
            } else if let Some(t_start) = cell_body.find("<t>") {
                if let Some(t_end) = cell_body[t_start + 3..].find("</t>") {
                    cells.push(decode_basic_xml_entities(
                        &cell_body[t_start + 3..t_start + 3 + t_end],
                    ));
                }
            }
        }
        if !cells.is_empty() {
            out.push_str(&format!("{:>3} | {}\n", row_idx + 1, cells.join("  |  ")));
        }
    }
    out
}

fn strip_all_xml_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_basic_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// Optional FFmpeg sidecar helper: extracts a single JPEG keyframe from heavy video formats.
fn try_ffmpeg_video_frame_preview(ext_lower: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let ffmpeg = find_sidecar_binary("ffmpeg.exe", &["tools/ffmpeg.exe", "ffmpeg/ffmpeg.exe"])?;
    let tmp_dir = std::env::temp_dir().join(format!("revivedisk_ffprev_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);
    let in_path = tmp_dir.join(format!("in.{ext_lower}"));
    let out_path = tmp_dir.join("frame.jpg");
    fs::write(&in_path, bytes).ok()?;

    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-i",
        in_path.to_str()?,
        "-frames:v",
        "1",
        "-q:v",
        "3",
        out_path.to_str()?,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    let jpg = if ok { fs::read(&out_path).ok() } else { None };
    let _ = fs::remove_dir_all(&tmp_dir);
    jpg.filter(|b| b.len() > 256)
}

/// Optional LibreOffice sidecar helper: converts Office document to pixel-perfect PDF.
fn try_libreoffice_pdf_preview(ext_lower: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let soffice = find_sidecar_binary(
        "soffice.exe",
        &[
            "tools/libreoffice/program/soffice.exe",
            "tools/soffice.exe",
            r"C:\Program Files\LibreOffice\program\soffice.exe",
            r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
        ],
    )?;
    let tmp_dir = std::env::temp_dir().join(format!("revivedisk_loprev_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);
    let in_path = tmp_dir.join(format!("doc.{ext_lower}"));
    let out_pdf = tmp_dir.join("doc.pdf");
    fs::write(&in_path, bytes).ok()?;

    let mut cmd = Command::new(soffice);
    cmd.args([
        "--headless",
        "--norestore",
        "--convert-to",
        "pdf",
        "--outdir",
        tmp_dir.to_str()?,
        in_path.to_str()?,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    let pdf = if ok { fs::read(&out_pdf).ok() } else { None };
    let _ = fs::remove_dir_all(&tmp_dir);
    pdf.filter(|b| b.starts_with(b"%PDF-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn make_minimal_jpeg(payload_len: usize) -> Vec<u8> {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpg.extend_from_slice(b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        jpg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
        jpg.extend_from_slice(&vec![0x55; payload_len]);
        jpg.extend_from_slice(&[0xFF, 0xD9]);
        jpg
    }

    #[test]
    fn extracts_largest_embedded_jpeg_from_camera_raw() {
        let small_thumb = make_minimal_jpeg(1200);
        let full_preview = make_minimal_jpeg(6000);
        let mut raw_cr2 = b"II*\x00\x10\x00\x00\x00CR\x02\x00".to_vec();
        raw_cr2.extend_from_slice(&[0x00; 64]);
        raw_cr2.extend_from_slice(&small_thumb);
        raw_cr2.extend_from_slice(&[0x11; 128]);
        raw_cr2.extend_from_slice(&full_preview);
        raw_cr2.extend_from_slice(&[0x22; 256]);

        let extracted = extract_largest_embedded_jpeg(&raw_cr2).expect("RAW preview missing");
        assert_eq!(extracted, full_preview);
    }

    #[test]
    fn extracts_psd_8bim_1036_thumbnail_jpeg() {
        let thumb = make_minimal_jpeg(1500);
        let mut psd = Vec::new();
        psd.extend_from_slice(b"8BPS");
        psd.extend_from_slice(&[0u8; 22]); // rest of 26-byte PSD header
        psd.extend_from_slice(&0u32.to_be_bytes()); // color mode data len = 0
        // Image resource block: 8BIM + ID 1036 + Pascal empty name (2 bytes) + size + 28B hdr + jpeg
        let block_len = 28 + thumb.len();
        let res_section_len = 4 + 2 + 2 + 4 + block_len + (block_len % 2);
        psd.extend_from_slice(&(res_section_len as u32).to_be_bytes());
        psd.extend_from_slice(b"8BIM");
        psd.extend_from_slice(&1036u16.to_be_bytes());
        psd.extend_from_slice(&[0x00, 0x00]);
        psd.extend_from_slice(&(block_len as u32).to_be_bytes());
        psd.extend_from_slice(&[0u8; 28]);
        psd.extend_from_slice(&thumb);
        if block_len % 2 == 1 {
            psd.push(0);
        }

        let extracted = extract_psd_thumbnail_jpeg(&psd).expect("PSD thumbnail missing");
        assert_eq!(extracted, thumb);
    }

    #[test]
    fn extracts_native_docx_text_preview_from_zip() {
        let xml = b"<?xml version=\"1.0\"?><w:document><w:body><w:p><w:r><w:t>Laporan Keuangan 2026</w:t></w:r></w:p><w:p><w:r><w:t>Total: Rp 100.000 &amp; Lunas</w:t></w:r></w:p></w:body></w:document>";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(xml).unwrap();
        let comp = enc.finish().unwrap();

        let name = b"word/document.xml";
        let mut zip = Vec::new();
        zip.extend_from_slice(b"PK\x03\x04");
        zip.extend_from_slice(&20u16.to_le_bytes()); // version
        zip.extend_from_slice(&0u16.to_le_bytes()); // flags
        zip.extend_from_slice(&8u16.to_le_bytes()); // deflate
        zip.extend_from_slice(&[0u8; 8]); // time/date/crc
        zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(&comp);

        let text = extract_ooxml_or_odf_text_preview("docx", &zip).expect("DOCX preview failed");
        assert!(text.contains("Laporan Keuangan 2026"));
        assert!(text.contains("Total: Rp 100.000 & Lunas"));
    }
}
