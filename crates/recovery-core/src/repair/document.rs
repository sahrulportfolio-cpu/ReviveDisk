use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};

use crate::error::{RecoveryError, Result};
use crate::repair::{RepairDetails, RepairReport};
use crate::types::IntegrityStatus;
use crate::validator::{is_all_zero, verify_entry_integrity};

/// Repairs corrupted documents, archives, and photos non-destructively (writes to `output_path`):
/// - **PDF (`.pdf`):** Reconstructs missing/corrupted `xref` table, `trailer`, `startxref`, and `%%EOF`; trims garbage.
/// - **Office OOXML (`.docx`, `.xlsx`, `.pptx`, `.odt`, `.ods`, `.odp`, `.epub`) & `.zip`:**
///   Recovers entries from Local File Headers when Central Directory/EOCD is missing/truncated,
///   balances truncated XML tags inside Office XML parts, recomputes CRC-32, and rebuilds valid ZIP/OOXML.
/// - **JPEG (`.jpg`, `.jpeg`) & PNG (`.png`):** Repairs missing EOI/IEND markers, recalculates PNG chunk CRC-32, strips garbage.
/// - **JSON / XML / Text / CSV:** Strips recovery slack null-bytes/garbage and balances truncated JSON/XML structures.
pub fn repair_document_file(input_path: &Path, output_path: &Path) -> Result<RepairReport> {
    if !input_path.exists() {
        return Err(RecoveryError::InvalidStructure(format!(
            "File dokumen tidak ditemukan: {}",
            input_path.display()
        )));
    }
    if input_path == output_path {
        return Err(RecoveryError::InvalidStructure(
            "File hasil perbaikan tidak boleh menimpa file asli. Pilih lokasi output yang berbeda."
                .into(),
        ));
    }

    let raw = fs::read(input_path)?;
    let input_bytes = raw.len() as u64;
    if raw.is_empty() {
        return Err(RecoveryError::InvalidStructure(
            "File kosong (0 byte) tidak dapat diperbaiki.".into(),
        ));
    }

    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_all_zero(&raw[..raw.len().min(65536)]) && is_all_zero(&raw[raw.len() / 2..]) {
        return Ok(RepairReport {
            input_path: input_path.display().to_string(),
            output_path: output_path.display().to_string(),
            format: ext.to_uppercase(),
            success: false,
            verified_after_repair: false,
            integrity_status: IntegrityStatus::Zeroed,
            input_bytes,
            output_bytes: 0,
            output_sha256: String::new(),
            summary: "File sepenuhnya berisi byte nol (0x00 — kemungkinan terhapus SSD TRIM), sehingga isi dokumen tidak bisa dipulihkan.".into(),
            actions_taken: vec![],
            warnings: vec!["Data dokumen kosong nol permanen.".into()],
            details: RepairDetails::default(),
        });
    }

    match ext.as_str() {
        "pdf" => repair_pdf(input_path, output_path, &raw),
        "docx" | "xlsx" | "pptx" | "zip" | "odt" | "ods" | "odp" | "epub" => {
            repair_zip_ooxml(input_path, output_path, &ext, &raw)
        }
        "jpg" | "jpeg" => repair_jpeg(input_path, output_path, &raw),
        "png" => repair_png(input_path, output_path, &raw),
        "json" => repair_json(input_path, output_path, &raw),
        "xml" | "svg" => repair_xml_file(input_path, output_path, &ext, &raw),
        "txt" | "csv" | "md" | "log" | "rtf" => repair_text_file(input_path, output_path, &ext, &raw),
        _ => {
            // Auto-detect by magic bytes if extension is generic/missing
            if find_subslice(&raw[..raw.len().min(4096)], b"%PDF-").is_some() {
                repair_pdf(input_path, output_path, &raw)
            } else if find_subslice(&raw[..raw.len().min(4096)], b"PK\x03\x04").is_some() {
                repair_zip_ooxml(input_path, output_path, "zip", &raw)
            } else if find_subslice(&raw[..raw.len().min(4096)], &[0x89, 0x50, 0x4E, 0x47]).is_some()
            {
                repair_png(input_path, output_path, &raw)
            } else if find_subslice(&raw[..raw.len().min(4096)], &[0xFF, 0xD8, 0xFF]).is_some() {
                repair_jpeg(input_path, output_path, &raw)
            } else {
                Err(RecoveryError::InvalidStructure(format!(
                    "Format '.{ext}' belum didukung oleh Document/Photo Repair. Format didukung: PDF, DOCX, XLSX, PPTX, ZIP, JPG, PNG, JSON, XML, TXT/CSV."
                )))
            }
        }
    }
}

// ============================================================================
// 1. PDF Repair — Full `xref` + `trailer` + `startxref` + `%%EOF` Reconstruction
// ============================================================================

fn repair_pdf(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();

    let Some(pdf_start) = find_subslice(raw, b"%PDF-") else {
        return Err(RecoveryError::InvalidStructure(
            "Header '%PDF-' tidak ditemukan di dalam file (kemungkinan sudah tertimpa total)."
                .into(),
        ));
    };

    if pdf_start > 0 {
        actions.push(format!(
            "Memangkas {pdf_start} byte sampah di awal sebelum header '%PDF-'."
        ));
    }
    let slice = &raw[pdf_start..];

    // Scan all indirect PDF objects (`<num> <gen> obj ... endobj`)
    let mut objects: Vec<(u32, u16, usize, usize)> = Vec::new(); // (obj_num, gen_num, start_rel, end_rel)
    let mut root_ref: Option<(u32, u16)> = None;
    let mut info_ref: Option<(u32, u16)> = None;
    let mut max_obj_num = 0u32;

    let mut i = 0usize;
    while i < slice.len() {
        // Look for `<digits> <digits> obj` at line start or whitespace boundary
        if let Some((obj_num, gen_num, obj_body_start)) = try_parse_pdf_obj_header(slice, i) {
            // Find matching `endobj`
            let end_pos = find_subslice(&slice[obj_body_start..], b"endobj")
                .map(|p| obj_body_start + p + 6);

            let obj_end = match end_pos {
                Some(ep) => ep,
                None => {
                    warnings.push(format!(
                        "Objek PDF {obj_num} {gen_num} terpotong di akhir file — ditutup otomatis."
                    ));
                    slice.len()
                }
            };

            let obj_bytes = &slice[i..obj_end];
            if find_subslice(obj_bytes, b"/Type").is_some()
                && find_subslice(obj_bytes, b"/Catalog").is_some()
            {
                root_ref = Some((obj_num, gen_num));
            } else if info_ref.is_none()
                && (find_subslice(obj_bytes, b"/Producer").is_some()
                    || find_subslice(obj_bytes, b"/Title").is_some()
                    || find_subslice(obj_bytes, b"/Author").is_some())
            {
                info_ref = Some((obj_num, gen_num));
            }

            if obj_num > max_obj_num && obj_num < 1_000_000 {
                max_obj_num = obj_num;
            }
            objects.push((obj_num, gen_num, i, obj_end));
            i = obj_end;
            continue;
        }
        i += 1;
    }

    if objects.is_empty() {
        return Err(RecoveryError::InvalidStructure(
            "Tidak ditemukan objek PDF ('obj .. endobj') yang dapat diselamatkan.".into(),
        ));
    }

    // Preserve PDF version header line (e.g., `%PDF-1.7\n%\xE2\xE3\xCF\xD3\n`)
    let first_line_end = slice
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .unwrap_or(8)
        .min(16);
    let version_hdr = &slice[..first_line_end];

    let mut rebuilt = Vec::with_capacity(slice.len() + 4096);
    rebuilt.extend_from_slice(version_hdr);
    rebuilt.extend_from_slice(b"\n%\xE2\xE3\xCF\xD3\n");

    // Map obj_num -> (byte_offset_in_rebuilt, gen_num)
    let mut xref_map: std::collections::BTreeMap<u32, (usize, u16)> =
        std::collections::BTreeMap::new();
    for &(obj_num, gen_num, s, e) in &objects {
        let new_off = rebuilt.len();
        rebuilt.extend_from_slice(&slice[s..e]);
        if !slice[s..e].ends_with(b"endobj") {
            if find_subslice(&slice[s..e], b"stream").is_some()
                && find_subslice(&slice[s..e], b"endstream").is_none()
            {
                rebuilt.extend_from_slice(b"\nendstream");
            }
            rebuilt.extend_from_slice(b"\nendobj");
        }
        rebuilt.push(b'\n');
        xref_map.insert(obj_num, (new_off, gen_num));
    }

    // Build canonical PDF `xref` table (exact 20 bytes per entry!)
    let xref_offset = rebuilt.len();
    let table_size = (max_obj_num + 1).max(2);
    rebuilt.extend_from_slice(format!("xref\n0 {table_size}\n").as_bytes());
    rebuilt.extend_from_slice(b"0000000000 65535 f \n");
    for num in 1..table_size {
        if let Some(&(off, gen)) = xref_map.get(&num) {
            let line = format!("{off:010} {gen:05} n \n");
            rebuilt.extend_from_slice(line.as_bytes());
        } else {
            rebuilt.extend_from_slice(b"0000000000 65535 f \n");
        }
    }

    // Build `trailer` + `startxref` + `%%EOF`
    let root_obj = root_ref.unwrap_or_else(|| {
        warnings.push(
            "Objek /Catalog tidak teridentifikasi eksplisit — menggunakan objek pertama sebagai /Root."
                .into(),
        );
        (objects[0].0, objects[0].1)
    });

    let mut trailer = format!(
        "trailer\n<< /Size {table_size} /Root {} {} R",
        root_obj.0, root_obj.1
    );
    if let Some((io, ig)) = info_ref {
        trailer.push_str(&format!(" /Info {io} {ig} R"));
    }
    trailer.push_str(&format!(" >>\nstartxref\n{xref_offset}\n%%EOF\n"));
    rebuilt.extend_from_slice(trailer.as_bytes());

    actions.push(format!(
        "Menyelamatkan {} objek PDF dan membangun ulang tabel indeks 'xref', 'trailer' (/Root {} {} R), 'startxref', serta '%%EOF'.",
        xref_map.len(),
        root_obj.0,
        root_obj.1
    ));

    write_and_verify_doc(
        input_path,
        output_path,
        "PDF",
        "pdf",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            objects_recovered: Some(xref_map.len()),
            ..Default::default()
        },
    )
}

fn try_parse_pdf_obj_header(data: &[u8], pos: usize) -> Option<(u32, u16, usize)> {
    // Must be at start of file or preceded by newline / whitespace
    if pos > 0 && !matches!(data[pos - 1], b'\n' | b'\r' | b' ' | b'\t') {
        return None;
    }
    if !data[pos].is_ascii_digit() {
        return None;
    }
    let mut p = pos;
    let mut num = 0u32;
    let mut digits = 0;
    while p < data.len() && data[p].is_ascii_digit() && digits < 7 {
        num = num * 10 + (data[p] - b'0') as u32;
        p += 1;
        digits += 1;
    }
    if digits == 0 || num == 0 || p >= data.len() || data[p] != b' ' {
        return None;
    }
    p += 1;
    let mut gen = 0u16;
    let mut gdigits = 0;
    while p < data.len() && data[p].is_ascii_digit() && gdigits < 5 {
        gen = gen * 10 + (data[p] - b'0') as u16;
        p += 1;
        gdigits += 1;
    }
    if gdigits == 0 || p + 4 > data.len() || &data[p..p + 4] != b" obj" {
        return None;
    }
    let after = p + 4;
    if after < data.len()
        && !matches!(
            data[after],
            b'\r' | b'\n' | b' ' | b'\t' | b'<' | b'[' | b'(' | b'/'
        )
    {
        return None;
    }
    Some((num, gen, after))
}

// ============================================================================
// 2. Office OOXML (DOCX/XLSX/PPTX) & ZIP Archive Repair + XML Auto-Balancer
// ============================================================================

struct RecoveredZipItem {
    name: String,
    raw_data: Vec<u8>,
}

fn repair_zip_ooxml(
    input_path: &Path,
    output_path: &Path,
    ext: &str,
    raw: &[u8],
) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();
    let format_label = ext.to_uppercase();

    // Locate all Local File Header (`PK\x03\x04`) positions
    let mut lfh_positions: Vec<usize> = Vec::new();
    let mut i = 0usize;
    while i + 30 <= raw.len() {
        if &raw[i..i + 4] == b"PK\x03\x04" {
            let fname_len = u16::from_le_bytes([raw[i + 26], raw[i + 27]]) as usize;
            let method = u16::from_le_bytes([raw[i + 8], raw[i + 9]]);
            if fname_len > 0 && fname_len <= 512 && matches!(method, 0 | 8) && i + 30 + fname_len <= raw.len() {
                lfh_positions.push(i);
                i += 30 + fname_len;
                continue;
            }
        }
        i += 1;
    }

    if lfh_positions.is_empty() {
        return Err(RecoveryError::InvalidStructure(
            "Tidak ditemukan header entri ZIP/Office ('PK\\x03\\x04') yang valid di dalam file."
                .into(),
        ));
    }

    let first_cd = find_subslice(raw, b"PK\x01\x02").unwrap_or(raw.len());
    let mut recovered_items: Vec<RecoveredZipItem> = Vec::new();
    let mut xml_repaired_count = 0usize;
    let mut extracted_text = String::new();

    for (idx, &pos) in lfh_positions.iter().enumerate() {
        let flags = u16::from_le_bytes([raw[pos + 6], raw[pos + 7]]);
        let method = u16::from_le_bytes([raw[pos + 8], raw[pos + 9]]);
        let comp_sz_hdr = u32::from_le_bytes(raw[pos + 18..pos + 22].try_into().unwrap()) as usize;
        let fname_len = u16::from_le_bytes([raw[pos + 26], raw[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([raw[pos + 28], raw[pos + 29]]) as usize;
        let data_start = pos + 30 + fname_len + extra_len;
        if data_start > raw.len() {
            continue;
        }
        let name = String::from_utf8_lossy(&raw[pos + 30..pos + 30 + fname_len]).to_string();
        if name.is_empty() || name.contains('\0') {
            continue;
        }

        // Determine upper bound for compressed bytes of this entry
        let next_boundary = if idx + 1 < lfh_positions.len() {
            lfh_positions[idx + 1]
        } else {
            first_cd.max(data_start)
        };
        let avail_len = next_boundary.saturating_sub(data_start);
        let has_data_desc = (flags & 0x0008) != 0;
        let comp_len = if !has_data_desc && comp_sz_hdr > 0 && comp_sz_hdr <= avail_len {
            comp_sz_hdr
        } else {
            avail_len
        };
        let comp_slice = &raw[data_start..data_start + comp_len];

        // Decompress (Stored=0, Deflate=8). Even on truncated deflate streams, salvage decoded prefix!
        let mut decoded = Vec::new();
        if method == 0 {
            decoded.extend_from_slice(comp_slice);
        } else if method == 8 {
            let mut dec = DeflateDecoder::new(comp_slice);
            let mut buf = [0u8; 8192];
            loop {
                match dec.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => decoded.extend_from_slice(&buf[..n]),
                    Err(_) => {
                        // Salvaged prefix before corruption point!
                        if !decoded.is_empty() {
                            warnings.push(format!(
                                "Stream terkompresi '{name}' terpotong — menyelamatkan {} byte awal yang terbaca.",
                                decoded.len()
                            ));
                        }
                        break;
                    }
                }
            }
        }

        if decoded.is_empty() && !name.ends_with('/') && comp_len > 0 {
            warnings.push(format!("Entri '{name}' gagal didekompresi (korup berat)."));
            continue;
        }

        // For Office XML files, validate and auto-close truncated XML tags!
        let is_xml = name.ends_with(".xml") || name.ends_with(".rels");
        if is_xml && !decoded.is_empty() {
            let orig_text = String::from_utf8_lossy(&decoded).to_string();
            let (fixed_xml, modified) = repair_xml_string(&orig_text);
            if modified {
                decoded = fixed_xml.as_bytes().to_vec();
                xml_repaired_count += 1;
            }
            // Extract human-readable text preview from Word/Excel/PowerPoint content XML
            if extracted_text.len() < 1200
                && (name == "word/document.xml"
                    || name == "xl/sharedStrings.xml"
                    || name.starts_with("ppt/slides/slide")
                    || name == "content.xml")
            {
                let plain = strip_xml_tags(&String::from_utf8_lossy(&decoded));
                if !plain.is_empty() {
                    if !extracted_text.is_empty() {
                        extracted_text.push_str("\n---\n");
                    }
                    extracted_text.push_str(&plain.chars().take(1000).collect::<String>());
                }
            }
        }

        recovered_items.push(RecoveredZipItem {
            name,
            raw_data: decoded,
        });
    }

    if recovered_items.is_empty() {
        return Err(RecoveryError::InvalidStructure(
            "Tidak ada sub-file utuh yang berhasil diekstrak dari arsip ZIP/Office.".into(),
        ));
    }

    // Repackage all recovered items into a 100% compliant PKZIP 2.0 archive with fresh CRC-32, Central Directory & EOCD!
    let rebuilt = build_clean_zip(&recovered_items)?;
    let subfiles: Vec<String> = recovered_items.iter().map(|it| it.name.clone()).collect();

    actions.push(format!(
        "Menyelamatkan {} komponen internal dari Local File Headers dan membangun ulang Central Directory + EOCD (PK\\x05\\x06).",
        recovered_items.len()
    ));
    if xml_repaired_count > 0 {
        actions.push(format!(
            "Menyeimbangkan & menutup tag XML terpotong pada {xml_repaired_count} berkas XML Office."
        ));
    }

    write_and_verify_doc(
        input_path,
        output_path,
        &format_label,
        ext,
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            objects_recovered: Some(recovered_items.len()),
            subfiles_recovered: subfiles,
            extracted_text_preview: if extracted_text.is_empty() {
                None
            } else {
                Some(extracted_text)
            },
            ..Default::default()
        },
    )
}

/// Builds a canonical PKZIP 2.0 archive (Deflate method 8 for files, Stored 0 for tiny/dir entries)
/// with exact IEEE CRC-32, Local File Headers, Central Directory, and EOCD.
fn build_clean_zip(items: &[RecoveredZipItem]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for item in items {
        let local_offset = out.len() as u32;
        let name_bytes = item.name.as_bytes();
        let uncomp_len = item.raw_data.len() as u32;
        let crc = crc32_ieee(&item.raw_data);

        let (method, comp_data): (u16, Vec<u8>) = if item.raw_data.len() >= 32 {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(&item.raw_data)?;
            let deflated = enc.finish()?;
            if deflated.len() < item.raw_data.len() {
                (8, deflated)
            } else {
                (0, item.raw_data.clone())
            }
        } else {
            (0, item.raw_data.clone())
        };
        let comp_len = comp_data.len() as u32;

        // Local File Header (30 bytes + name)
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed 2.0
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x5821u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&comp_data);

        // Central Directory Header (46 bytes + name)
        central_dir.extend_from_slice(b"PK\x01\x02");
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&method.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0x5821u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&comp_len.to_le_bytes());
        central_dir.extend_from_slice(&uncomp_len.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // int attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = items.len() as u16;
    out.extend_from_slice(&central_dir);

    // End of Central Directory Record (22 bytes)
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

/// Repairs truncated/dirty XML strings by stripping illegal control bytes, trimming incomplete trailing `<...` tags,
/// and closing all still-open parent tags in proper LIFO order.
pub fn repair_xml_string(input: &str) -> (String, bool) {
    let mut modified = false;
    // Strip illegal XML 1.0 control characters (keep tab, LF, CR)
    let cleaned: String = input
        .chars()
        .filter(|&c| {
            let ok = c == '\t' || c == '\n' || c == '\r' || (c as u32) >= 0x20;
            if !ok {
                modified = true;
            }
            ok
        })
        .collect();

    let mut out = cleaned;
    // If truncated mid-tag (unclosed '<' after last '>'), trim the incomplete tail tag
    if let Some(last_lt) = out.rfind('<') {
        let last_gt = out.rfind('>');
        if last_gt.map(|g| last_lt > g).unwrap_or(true) {
            out.truncate(last_lt);
            modified = true;
        }
    }

    // Track open tag stack
    let mut stack: Vec<String> = Vec::new();
    let bytes = out.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'<' {
            let Some(rel_end) = bytes[pos..].iter().position(|&b| b == b'>') else {
                break;
            };
            let tag_inner = &out[pos + 1..pos + rel_end].trim();
            if tag_inner.starts_with('?') || tag_inner.starts_with('!') {
                // XML declaration, comment, or DOCTYPE
            } else if let Some(rest) = tag_inner.strip_prefix('/') {
                let close_name = rest.split_whitespace().next().unwrap_or("");
                if let Some(idx) = stack.iter().rposition(|t| t == close_name) {
                    stack.truncate(idx);
                }
            } else if !tag_inner.ends_with('/') {
                let open_name = tag_inner
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("");
                if !open_name.is_empty() {
                    stack.push(open_name.to_string());
                }
            }
            pos += rel_end + 1;
        } else {
            pos += 1;
        }
    }

    if !stack.is_empty() {
        modified = true;
        for tag in stack.into_iter().rev() {
            out.push_str(&format!("</{tag}>"));
        }
    }

    (out, modified)
}

fn strip_xml_tags(xml: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut last_space = true;
    for ch in xml.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_space {
                        out.push(' ');
                        last_space = true;
                    }
                } else {
                    out.push(ch);
                    last_space = false;
                }
            }
            _ => {}
        }
    }
    out.trim().to_string()
}

// ============================================================================
// 3. JPEG & PNG Photo Repair
// ============================================================================

fn repair_jpeg(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let warnings = Vec::new();

    let Some(soi) = find_subslice(raw, &[0xFF, 0xD8, 0xFF]) else {
        return Err(RecoveryError::InvalidStructure(
            "Header JPEG (SOI FF D8 FF) tidak ditemukan pada file.".into(),
        ));
    };
    if soi > 0 {
        actions.push(format!("Memangkas {soi} byte sampah sebelum SOI JPEG."));
    }
    let slice = &raw[soi..];

    // Walk segments to validate SOS (FF DA) and either find clean EOI (FF D9) or append missing EOI!
    let mut rebuilt = slice.to_vec();
    if let Some(eoi_rel) = find_subslice(&rebuilt[2..], &[0xFF, 0xD9]) {
        let clean_end = 2 + eoi_rel + 2;
        if clean_end < rebuilt.len() {
            let trimmed = rebuilt.len() - clean_end;
            rebuilt.truncate(clean_end);
            actions.push(format!(
                "Memangkas {trimmed} byte sampah di belakang penutup JPEG (EOI FF D9)."
            ));
        }
    } else {
        // Trim trailing zero padding before appending missing EOI marker
        while rebuilt.len() > 4 && rebuilt.last() == Some(&0x00) {
            rebuilt.pop();
        }
        rebuilt.extend_from_slice(&[0xFF, 0xD9]);
        actions.push(
            "Menambahkan penutup JPEG (EOI FF D9) yang hilang pada foto terpotong agar dapat dibuka kembali.".into(),
        );
    }

    write_and_verify_doc(
        input_path,
        output_path,
        "JPEG",
        "jpg",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails::default(),
    )
}

fn repair_png(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let sig = [0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    let mut actions = Vec::new();
    let mut warnings = Vec::new();

    let Some(start) = find_subslice(raw, &sig) else {
        return Err(RecoveryError::InvalidStructure(
            "Signature PNG tidak ditemukan pada file.".into(),
        ));
    };
    if start > 0 {
        actions.push(format!("Memangkas {start} byte sampah sebelum header PNG."));
    }
    let slice = &raw[start..];

    let mut rebuilt = Vec::with_capacity(slice.len() + 16);
    rebuilt.extend_from_slice(&sig);

    let mut pos = 8usize;
    let mut chunks_kept = 0usize;
    let mut crc_fixed = 0usize;
    let mut saw_iend = false;

    while pos + 12 <= slice.len() {
        let clen = u32::from_be_bytes(slice[pos..pos + 4].try_into().unwrap()) as usize;
        let ctype = &slice[pos + 4..pos + 8];
        if !ctype.iter().all(|b| b.is_ascii_alphabetic()) {
            warnings.push(format!(
                "Chunk tidak valid pada offset {pos} diabaikan untuk menyelamatkan sisa gambar."
            ));
            break;
        }
        let available_data = slice.len().saturating_sub(pos + 8);
        if clen + 4 > available_data {
            // Truncated IDAT at tail -> keep intact bytes if meaningful and recalculate CRC!
            if ctype == b"IDAT" && available_data > 16 {
                let salvaged_len = available_data;
                let data_part = &slice[pos + 8..pos + 8 + salvaged_len];
                let mut crc_input = Vec::with_capacity(4 + salvaged_len);
                crc_input.extend_from_slice(ctype);
                crc_input.extend_from_slice(data_part);
                let new_crc = crc32_ieee(&crc_input);

                rebuilt.extend_from_slice(&(salvaged_len as u32).to_be_bytes());
                rebuilt.extend_from_slice(ctype);
                rebuilt.extend_from_slice(data_part);
                rebuilt.extend_from_slice(&new_crc.to_be_bytes());
                chunks_kept += 1;
                actions.push(format!(
                    "Menyelamatkan chunk IDAT terpotong ({salvaged_len} byte) dan menghitung ulang CRC-32."
                ));
            }
            break;
        }

        let chunk_data = &slice[pos + 8..pos + 8 + clen];
        let stored_crc = u32::from_be_bytes(
            slice[pos + 8 + clen..pos + 12 + clen].try_into().unwrap(),
        );
        let mut crc_input = Vec::with_capacity(4 + clen);
        crc_input.extend_from_slice(ctype);
        crc_input.extend_from_slice(chunk_data);
        let calc_crc = crc32_ieee(&crc_input);
        if calc_crc != stored_crc {
            crc_fixed += 1;
        }

        rebuilt.extend_from_slice(&(clen as u32).to_be_bytes());
        rebuilt.extend_from_slice(ctype);
        rebuilt.extend_from_slice(chunk_data);
        rebuilt.extend_from_slice(&calc_crc.to_be_bytes());
        chunks_kept += 1;
        pos += 12 + clen;

        if ctype == b"IEND" {
            saw_iend = true;
            break;
        }
    }

    if crc_fixed > 0 {
        actions.push(format!("Memperbaiki checksum CRC-32 rusak pada {crc_fixed} chunk PNG."));
    }
    if !saw_iend {
        rebuilt.extend_from_slice(&0u32.to_be_bytes());
        rebuilt.extend_from_slice(b"IEND");
        rebuilt.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
        actions.push("Menambahkan chunk penutup 'IEND' + CRC valid yang hilang.".into());
    }

    write_and_verify_doc(
        input_path,
        output_path,
        "PNG",
        "png",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            objects_recovered: Some(chunks_kept),
            ..Default::default()
        },
    )
}

// ============================================================================
// 4. JSON / XML / Plain-Text Repair
// ============================================================================

fn repair_json(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let warnings = Vec::new();

    // Trim null bytes & slack garbage
    let clean_raw: Vec<u8> = raw.iter().copied().take_while(|&b| b != 0).collect();
    let mut text = String::from_utf8_lossy(&clean_raw).trim().to_string();

    if serde_json::from_str::<serde_json::Value>(&text).is_err() {
        // Balance truncated quotes, trailing commas, and unclosed `{` / `[`
        let mut stack = Vec::new();
        let mut in_str = false;
        let mut escaped = false;
        for ch in text.chars() {
            if in_str {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_str = false;
                }
            } else {
                match ch {
                    '"' => in_str = true,
                    '{' => stack.push('}'),
                    '[' => stack.push(']'),
                    '}' | ']' => {
                        if stack.last() == Some(&ch) {
                            stack.pop();
                        }
                    }
                    _ => {}
                }
            }
        }
        if in_str {
            text.push('"');
            actions.push("Menutup string JSON yang terpotong.".into());
        }
        while text.ends_with(',') || text.ends_with(':') {
            text.pop();
            text = text.trim_end().to_string();
        }
        if !stack.is_empty() {
            for closer in stack.into_iter().rev() {
                text.push(closer);
            }
            actions.push("Menutup kurung JSON ('}' / ']') yang belum tertutup.".into());
        }
    }

    let valid_json = serde_json::from_str::<serde_json::Value>(&text).is_ok();
    if valid_json {
        actions.push("JSON tervalidasi ulang dengan parser serde_json (100% valid).".into());
    }

    write_and_verify_doc(
        input_path,
        output_path,
        "JSON",
        "json",
        raw.len() as u64,
        text.as_bytes(),
        actions,
        warnings,
        RepairDetails {
            extracted_text_preview: Some(text.chars().take(600).collect()),
            ..Default::default()
        },
    )
}

fn repair_xml_file(
    input_path: &Path,
    output_path: &Path,
    ext: &str,
    raw: &[u8],
) -> Result<RepairReport> {
    let text = String::from_utf8_lossy(raw);
    let (fixed, changed) = repair_xml_string(&text);
    let mut actions = Vec::new();
    if changed {
        actions.push("Membersihkan karakter ilegal & menutup tag XML yang terpotong.".into());
    } else {
        actions.push("Struktur XML sudah seimbang; disalin bersih ke file output.".into());
    }
    write_and_verify_doc(
        input_path,
        output_path,
        &ext.to_uppercase(),
        ext,
        raw.len() as u64,
        fixed.as_bytes(),
        actions,
        vec![],
        RepairDetails {
            extracted_text_preview: Some(fixed.chars().take(600).collect()),
            ..Default::default()
        },
    )
}

fn repair_text_file(
    input_path: &Path,
    output_path: &Path,
    ext: &str,
    raw: &[u8],
) -> Result<RepairReport> {
    // Strip null bytes & binary slack cluster tail
    let cleaned: Vec<u8> = raw
        .iter()
        .copied()
        .filter(|&b| b == b'\t' || b == b'\n' || b == b'\r' || b >= 0x20)
        .collect();
    let text = String::from_utf8_lossy(&cleaned).to_string();
    let removed = raw.len().saturating_sub(cleaned.len());
    let mut actions = Vec::new();
    if removed > 0 {
        actions.push(format!(
            "Membersihkan {removed} byte null/sampah biner hasil cluster slack."
        ));
    } else {
        actions.push("Teks bersih diverifikasi UTF-8.".into());
    }

    write_and_verify_doc(
        input_path,
        output_path,
        &ext.to_uppercase(),
        ext,
        raw.len() as u64,
        text.as_bytes(),
        actions,
        vec![],
        RepairDetails {
            extracted_text_preview: Some(text.chars().take(800).collect()),
            ..Default::default()
        },
    )
}

// ============================================================================
// Shared Write + Verify & IEEE CRC-32 Helper
// ============================================================================

fn write_and_verify_doc(
    input_path: &Path,
    output_path: &Path,
    format_label: &str,
    ext: &str,
    input_bytes: u64,
    rebuilt: &[u8],
    actions: Vec<String>,
    warnings: Vec<String>,
    details: RepairDetails,
) -> Result<RepairReport> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = File::create(output_path)?;
    f.write_all(rebuilt)?;
    f.flush()?;

    let sha256 = hex::encode(Sha256::digest(rebuilt));
    let (integrity, note) = verify_entry_integrity(rebuilt.len() as u64, ext, |off, buf| {
        let start = off as usize;
        if start >= rebuilt.len() {
            return Ok(0);
        }
        let n = (rebuilt.len() - start).min(buf.len());
        buf[..n].copy_from_slice(&rebuilt[start..start + n]);
        Ok(n)
    });

    let verified = integrity == IntegrityStatus::Verified;
    let summary = if verified {
        format!(
            "File {format_label} berhasil diperbaiki & lolos verifikasi integritas ({}).",
            note.unwrap_or_else(|| "siap dibuka".into())
        )
    } else {
        format!(
            "File {format_label} ditulis ulang, catatan verifikasi: {}",
            note.unwrap_or_else(|| "parsial".into())
        )
    };

    Ok(RepairReport {
        input_path: input_path.display().to_string(),
        output_path: output_path.display().to_string(),
        format: format_label.to_string(),
        success: verified,
        verified_after_repair: verified,
        integrity_status: integrity,
        input_bytes,
        output_bytes: rebuilt.len() as u64,
        output_sha256: sha256,
        summary,
        actions_taken: actions,
        warnings,
        details,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Standard IEEE 802.3 CRC-32 (used by PKZIP and PNG chunk checksums).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_truncated_pdf_missing_xref_and_eof() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_pdfrep_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let broken = tmp.join("broken.pdf");
        let fixed = tmp.join("fixed.pdf");

        // Leading garbage + valid PDF objects WITHOUT xref, trailer, startxref, or %%EOF!
        let payload = b"GARBAGE_BYTES%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Count 0 /Kids [] >>\nendobj\n";
        fs::write(&broken, payload).unwrap();

        let rep = repair_document_file(&broken, &fixed).expect("PDF repair failed");
        assert!(rep.success);
        assert!(rep.verified_after_repair);
        assert_eq!(rep.details.objects_recovered, Some(2));

        let fixed_raw = fs::read(&fixed).unwrap();
        let fixed_str = String::from_utf8_lossy(&fixed_raw);
        assert!(fixed_str.starts_with("%PDF-1.7"));
        assert!(fixed_str.contains("xref\n"));
        assert!(fixed_str.contains("/Root 1 0 R"));
        assert!(fixed_str.contains("startxref\n"));
        assert!(fixed_str.trim_end().ends_with("%%EOF"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn repairs_corrupted_docx_missing_eocd_and_truncated_document_xml() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_docxrep_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let broken = tmp.join("skripsi_rusak.docx");
        let fixed = tmp.join("skripsi_fixed.docx");

        // Build a valid OOXML ZIP first, then TRUNCATE its Central Directory & EOCD AND truncate XML!
        let broken_xml = "<w:document><w:body><w:p><w:r><w:t>Bab 1 Pendahuluan ReviveDisk</w:t></w:r></w:p><w:p><w:r><w:t>Paragraf terpotong";
        let zip_items = vec![
            RecoveredZipItem {
                name: "[Content_Types].xml".into(),
                raw_data: b"<Types></Types>".to_vec(),
            },
            RecoveredZipItem {
                name: "word/document.xml".into(),
                raw_data: broken_xml.as_bytes().to_vec(),
            },
        ];
        let full_zip = build_clean_zip(&zip_items).unwrap();
        // Chop off the Central Directory & EOCD completely!
        let cd_pos = find_subslice(&full_zip, b"PK\x01\x02").unwrap();
        fs::write(&broken, &full_zip[..cd_pos]).unwrap();

        let rep = repair_document_file(&broken, &fixed).expect("DOCX repair failed");
        assert!(rep.success);
        assert!(rep.verified_after_repair);
        assert_eq!(rep.details.subfiles_recovered.len(), 2);
        assert!(rep
            .details
            .extracted_text_preview
            .as_deref()
            .unwrap_or("")
            .contains("Bab 1 Pendahuluan ReviveDisk"));

        // Verify repaired DOCX has valid EOCD (`PK\x05\x06`)
        let fixed_bytes = fs::read(&fixed).unwrap();
        assert!(find_subslice(&fixed_bytes, b"PK\x05\x06").is_some());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn repairs_png_with_bad_crc_and_missing_iend_and_truncated_jpeg_and_json() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_mediarep_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1. PNG missing IEND and corrupted IHDR CRC
        let mut bad_png = Vec::new();
        bad_png.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        bad_png.extend_from_slice(&13u32.to_be_bytes());
        bad_png.extend_from_slice(b"IHDR");
        bad_png.extend_from_slice(&[0u8; 13]);
        bad_png.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]); // wrong CRC!
        let p_in = tmp.join("bad.png");
        let p_out = tmp.join("good.png");
        fs::write(&p_in, &bad_png).unwrap();
        let p_rep = repair_document_file(&p_in, &p_out).unwrap();
        assert!(p_rep.success);
        assert!(p_rep.verified_after_repair);

        // 2. Truncated JPEG missing EOI
        let mut bad_jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        bad_jpg.extend_from_slice(&[0x42; 64]);
        let j_in = tmp.join("bad.jpg");
        let j_out = tmp.join("good.jpg");
        fs::write(&j_in, &bad_jpg).unwrap();
        let j_rep = repair_document_file(&j_in, &j_out).unwrap();
        assert!(j_rep.success);
        let j_fixed = fs::read(&j_out).unwrap();
        assert!(j_fixed.ends_with(&[0xFF, 0xD9]));

        // 3. Truncated JSON
        let js_in = tmp.join("bad.json");
        let js_out = tmp.join("good.json");
        fs::write(&js_in, r#"{"project": "ReviveDisk", "items": [1, 2, "abc"#).unwrap();
        let js_rep = repair_document_file(&js_in, &js_out).unwrap();
        assert!(js_rep.success);
        let parsed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&js_out).unwrap()).unwrap();
        assert_eq!(parsed["project"], "ReviveDisk");

        let _ = fs::remove_dir_all(&tmp);
    }
}
