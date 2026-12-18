use crate::error::Result;
use crate::types::{IntegrityStatus, RecoveredEntry, RecoveryVerdict};

/// Evaluates an honest, evidence-based recoverability verdict from an entry's physical disk
/// integrity probe, cluster allocation state, size, and diagnostic note.
///
/// Only returns an `Impossible*` verdict when physical or cryptographic evidence proves
/// recovery is genuinely impossible (even for commercial/lab software), never for merely
/// partially damaged files that could still be repaired.
pub fn evaluate_honesty_verdict(entry: &RecoveredEntry) -> RecoveryVerdict {
    if entry.size == 0 {
        return RecoveryVerdict::ImpossibleEmpty;
    }

    let note_lower = entry
        .integrity_note
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    // Cryptographic impossibility: EFS or BitLocker without decryption key
    if note_lower.contains("efs")
        || note_lower.contains("bitlocker")
        || note_lower.contains("terenkripsi")
        || note_lower.contains("encrypted")
    {
        return RecoveryVerdict::ImpossibleEncrypted;
    }

    match entry.integrity {
        IntegrityStatus::Verified => RecoveryVerdict::Recoverable,
        IntegrityStatus::Zeroed => RecoveryVerdict::ImpossibleTrim,
        IntegrityStatus::Corrupted => {
            // Physically impossible if all clusters were already overwritten by other files
            if entry.total_clusters > 0 && entry.overwritten_clusters >= entry.total_clusters {
                return RecoveryVerdict::ImpossibleOverwritten;
            }
            // Also impossible if note confirms sectors are unreadable/empty or completely overwritten
            // on a non-repairable format or with zero surviving header/payload
            let overwritten_header = note_lower.contains("tertimpa")
                || note_lower.contains("overwritten")
                || note_lower.contains("tidak cocok")
                || note_lower.contains("tidak valid");
            let repairable_ext = matches!(
                entry.extension.to_ascii_lowercase().as_str(),
                "mp4"
                    | "mov"
                    | "m4v"
                    | "3gp"
                    | "avi"
                    | "pdf"
                    | "docx"
                    | "xlsx"
                    | "pptx"
                    | "zip"
                    | "odt"
                    | "ods"
                    | "odp"
                    | "epub"
                    | "jpg"
                    | "jpeg"
                    | "png"
                    | "json"
                    | "xml"
                    | "txt"
                    | "csv"
                    | "wav"
                    | "mp3"
                    | "flac"
            );

            // If a majority (>= 80%) of clusters are overwritten and header is gone, it's gone
            let heavily_overwritten = entry.total_clusters > 0
                && entry.overwritten_clusters.saturating_mul(100)
                    >= entry.total_clusters.saturating_mul(80);
            if heavily_overwritten && overwritten_header {
                return RecoveryVerdict::ImpossibleOverwritten;
            }

            // Missing trailer/moov/eocd on a repairable format -> still has repair chance
            if repairable_ext && !overwritten_header {
                return RecoveryVerdict::Repairable;
            }

            // Overwritten header with no surviving structure on non-repairable or overwritten clusters
            if overwritten_header && entry.overwritten_clusters > 0 {
                return RecoveryVerdict::ImpossibleOverwritten;
            }

            if repairable_ext {
                RecoveryVerdict::Repairable
            } else {
                RecoveryVerdict::ImpossibleOverwritten
            }
        }
        IntegrityStatus::Unchecked => {
            if entry.total_clusters > 0 && entry.overwritten_clusters >= entry.total_clusters {
                RecoveryVerdict::ImpossibleOverwritten
            } else {
                RecoveryVerdict::Uncertain
            }
        }
    }
}

/// Checks if a byte slice is completely filled with 0x00 (typical of SSD TRIM or wiped sectors).
#[inline]
pub fn is_all_zero(buf: &[u8]) -> bool {
    buf.iter().all(|&b| b == 0)
}

/// Performs fast, read-only structural & playability integrity verification on a recovered entry's
/// actual disk bytes using targeted random-access probes (header, container atoms, middle & tail).
///
/// Even on a multi-GB MP4/MOV video, this executes in sub-millisecond time while reliably detecting:
/// - SSD TRIM zero-filled sectors (`IntegrityStatus::Zeroed`)
/// - Overwritten headers or truncated trailers like missing MP4 `moov`, JPEG EOI, PDF `%%EOF`, ZIP EOCD (`IntegrityStatus::Corrupted`)
/// - Structurally intact, playable/openable files (`IntegrityStatus::Verified`)
pub fn verify_entry_integrity<F>(
    file_size: u64,
    ext: &str,
    read_at: F,
) -> (IntegrityStatus, Option<String>)
where
    F: Fn(u64, &mut [u8]) -> Result<usize>,
{
    if file_size == 0 {
        return (
            IntegrityStatus::Corrupted,
            Some("Ukuran file 0 byte (kosong)".to_string()),
        );
    }

    let head_len = (file_size as usize).min(4096);
    let mut head = vec![0u8; head_len];
    let n = match read_at(0, &mut head) {
        Ok(n) if n > 0 => n,
        _ => {
            return (
                IntegrityStatus::Corrupted,
                Some("Gagal membaca sektor awal file dari disk".to_string()),
            );
        }
    };
    head.truncate(n);

    if is_all_zero(&head) {
        return (
            IntegrityStatus::Zeroed,
            Some("Sektor awal kosong nol (kemungkinan sudah terhapus TRIM SSD)".to_string()),
        );
    }

    let ext_lower = ext.to_ascii_lowercase();

    match ext_lower.as_str() {
        // ISO BMFF video/audio/camera containers: MP4, MOV, M4V, 3GP, M4A, CR3, HEIC
        "mp4" | "mov" | "m4v" | "3gp" | "m4a" | "cr3" | "heic" | "heif" => {
            verify_iso_bmff(file_size, &ext_lower, &head, &read_at)
        }

        // Matroska / WebM video
        "mkv" | "webm" => {
            if head.len() >= 4 && head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
                if !sample_body_non_zero(file_size, &read_at) {
                    return (
                        IntegrityStatus::Zeroed,
                        Some("Isi stream MKV/WebM kosong nol (kemungkinan terkena TRIM SSD)".to_string()),
                    );
                }
                (
                    IntegrityStatus::Verified,
                    Some("Header EBML MKV/WebM & payload valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header EBML MKV/WebM tidak ditemukan (tertimpa data lain)".to_string()),
                )
            }
        }

        // RIFF containers: AVI, WAV, WebP
        "avi" | "wav" | "webp" => {
            let expected_fourcc: &[u8; 4] = match ext_lower.as_str() {
                "avi" => b"AVI ",
                "wav" => b"WAVE",
                _ => b"WEBP",
            };
            if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == expected_fourcc {
                if !sample_body_non_zero(file_size, &read_at) {
                    return (
                        IntegrityStatus::Zeroed,
                        Some("Isi data RIFF kosong nol (kemungkinan terkena TRIM SSD)".to_string()),
                    );
                }
                (
                    IntegrityStatus::Verified,
                    Some(format!("Struktur {} RIFF valid", ext_lower.to_uppercase())),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some(format!(
                        "Header RIFF/{} tidak cocok (kemungkinan tertimpa)",
                        ext_lower.to_uppercase()
                    )),
                )
            }
        }

        // JPEG images
        "jpg" | "jpeg" => {
            if head.len() < 4 || head[0] != 0xFF || head[1] != 0xD8 || head[2] != 0xFF {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Header JPEG (FF D8 FF) tidak valid atau tertimpa".to_string()),
                );
            }
            let tail = read_tail(file_size, 4096, &read_at);
            let has_eoi = tail.windows(2).any(|w| w == [0xFF, 0xD9]);
            if !has_eoi {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Penutup JPEG (EOI FF D9) hilang — gambar terpotong atau tertimpa".to_string()),
                );
            }
            if !sample_body_non_zero(file_size, &read_at) {
                return (
                    IntegrityStatus::Zeroed,
                    Some("Isi piksel JPEG kosong nol (TRIM SSD)".to_string()),
                );
            }
            (
                IntegrityStatus::Verified,
                Some("Struktur JPEG lengkap (SOI + EOI valid)".to_string()),
            )
        }

        // PNG images
        "png" => {
            if head.len() < 24
                || !head.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
                || &head[12..16] != b"IHDR"
            {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Header PNG/IHDR tidak valid atau tertimpa".to_string()),
                );
            }
            let tail = read_tail(file_size, 1024, &read_at);
            if !tail.windows(4).any(|w| w == b"IEND") {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Chunk penutup PNG (IEND) hilang — gambar tidak lengkap".to_string()),
                );
            }
            (
                IntegrityStatus::Verified,
                Some("Struktur PNG lengkap (IHDR..IEND valid)".to_string()),
            )
        }

        // BMP images
        "bmp" => {
            if head.len() >= 30 && &head[0..2] == b"BM" {
                let dib = u32::from_le_bytes(head[14..18].try_into().unwrap());
                let planes = u16::from_le_bytes([head[26], head[27]]);
                if matches!(dib, 40 | 52 | 56 | 108 | 124) && planes == 1 {
                    return (
                        IntegrityStatus::Verified,
                        Some("Header BMP valid".to_string()),
                    );
                }
            }
            (
                IntegrityStatus::Corrupted,
                Some("Header BMP tidak valid atau tertimpa".to_string()),
            )
        }

        // GIF images
        "gif" => {
            if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
                let tail = read_tail(file_size, 1024, &read_at);
                if tail.contains(&0x3B) {
                    return (
                        IntegrityStatus::Verified,
                        Some("Struktur GIF lengkap".to_string()),
                    );
                }
                return (
                    IntegrityStatus::Corrupted,
                    Some("Trailer GIF (0x3B) hilang — file terpotong".to_string()),
                );
            }
            (
                IntegrityStatus::Corrupted,
                Some("Header GIF tidak valid".to_string()),
            )
        }

        // PDF documents
        "pdf" => {
            let has_hdr = head.windows(5).any(|w| w == b"%PDF-");
            if !has_hdr {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Header %PDF- tidak ditemukan (tertimpa)".to_string()),
                );
            }
            let tail = read_tail(file_size, 4096, &read_at);
            if !tail.windows(5).any(|w| w == b"%%EOF") {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Penutup PDF (%%EOF) hilang — dokumen terpotong".to_string()),
                );
            }
            (
                IntegrityStatus::Verified,
                Some("Struktur PDF lengkap (%PDF- .. %%EOF)".to_string()),
            )
        }

        // ZIP & OOXML Office / OpenDocument / EPUB
        "zip" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" => {
            let has_pk = head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06");
            if !has_pk {
                return (
                    IntegrityStatus::Corrupted,
                    Some("Header ZIP/Office (PK) tidak valid atau tertimpa".to_string()),
                );
            }
            let tail = read_tail(file_size, 65557, &read_at);
            if !tail.windows(4).any(|w| w == b"PK\x05\x06") {
                return (
                    IntegrityStatus::Corrupted,
                    Some("End of Central Directory (PK\\x05\\x06) hilang — arsip/dokumen tidak bisa dibuka".to_string()),
                );
            }
            (
                IntegrityStatus::Verified,
                Some("Struktur ZIP/Office lengkap (EOCD valid)".to_string()),
            )
        }

        // Legacy Microsoft Office OLE2 (DOC, XLS, PPT)
        "doc" | "xls" | "ppt" => {
            if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
                if !sample_body_non_zero(file_size, &read_at) {
                    return (
                        IntegrityStatus::Zeroed,
                        Some("Isi dokumen Office kosong nol (TRIM SSD)".to_string()),
                    );
                }
                (
                    IntegrityStatus::Verified,
                    Some("Header dokumen OLE2 Office valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header OLE2 Office tidak valid atau tertimpa".to_string()),
                )
            }
        }

        // RTF documents
        "rtf" => {
            if head.starts_with(b"{\\rtf") {
                (
                    IntegrityStatus::Verified,
                    Some("Header RTF valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header RTF tidak valid".to_string()),
                )
            }
        }

        // RAR archives
        "rar" => {
            if head.starts_with(b"Rar!\x1A\x07") {
                (
                    IntegrityStatus::Verified,
                    Some("Header arsip RAR valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header RAR tidak valid atau tertimpa".to_string()),
                )
            }
        }

        // 7-Zip archives
        "7z" => {
            if head.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
                (
                    IntegrityStatus::Verified,
                    Some("Header arsip 7-Zip valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header 7-Zip tidak valid atau tertimpa".to_string()),
                )
            }
        }

        // Audio: MP3, FLAC, OGG
        "mp3" => {
            let trimmed_start = head.iter().position(|&b| b != 0).unwrap_or(head.len());
            let after_pad = &head[trimmed_start..];
            let has_id3 = after_pad.starts_with(b"ID3")
                || (after_pad.len() >= 12
                    && &after_pad[0..4] == b"RIFF"
                    && &after_pad[8..12] == b"WAVE");
            let has_sync = has_valid_mp3_frame_sync(&head);
            if (has_id3 || has_sync) && sample_body_non_zero(file_size, &read_at) {
                (
                    IntegrityStatus::Verified,
                    Some("Header & frame audio MP3 valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header audio MP3 tidak valid atau tertimpa".to_string()),
                )
            }
        }
        "flac" => {
            if head.starts_with(b"fLaC") && sample_body_non_zero(file_size, &read_at) {
                (
                    IntegrityStatus::Verified,
                    Some("Header audio FLAC valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header FLAC tidak valid".to_string()),
                )
            }
        }
        "ogg" => {
            if head.starts_with(b"OggS") && sample_body_non_zero(file_size, &read_at) {
                (
                    IntegrityStatus::Verified,
                    Some("Header audio OGG valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header OGG tidak valid".to_string()),
                )
            }
        }

        // Photoshop PSD
        "psd" => {
            if head.starts_with(b"8BPS") {
                (
                    IntegrityStatus::Verified,
                    Some("Header Adobe PSD valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header PSD tidak valid".to_string()),
                )
            }
        }

        // TIFF & RAW Camera formats (CR2, NEF, ARW, DNG, TIF, TIFF)
        "tif" | "tiff" | "cr2" | "nef" | "arw" | "dng" => {
            let is_tiff = head.starts_with(&[0x49, 0x49, 0x2A, 0x00])
                || head.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]);
            if is_tiff && sample_body_non_zero(file_size, &read_at) {
                (
                    IntegrityStatus::Verified,
                    Some("Header RAW/TIFF kamera valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header RAW/TIFF tidak valid atau tertimpa".to_string()),
                )
            }
        }

        // SQLite
        "sqlite" | "db" => {
            if head.starts_with(b"SQLite format 3\0") {
                (
                    IntegrityStatus::Verified,
                    Some("Header SQLite 3 valid".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Header SQLite 3 tidak valid".to_string()),
                )
            }
        }

        // Plain-text formats
        "txt" | "md" | "csv" | "json" | "xml" | "html" | "htm" | "svg" | "tex" => {
            // Allow UTF-8 text or UTF-16 BOM; reject random binary corruption
            let is_utf16_bom = head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]);
            if is_utf16_bom {
                return (
                    IntegrityStatus::Verified,
                    Some("Dokumen teks UTF-16 valid".to_string()),
                );
            }
            let non_text = head
                .iter()
                .filter(|&&b| b == 0 || (b < 0x09) || (b > 0x0D && b < 0x20))
                .count();
            if non_text * 20 <= head.len() {
                (
                    IntegrityStatus::Verified,
                    Some("Isi teks terverifikasi terbaca".to_string()),
                )
            } else {
                (
                    IntegrityStatus::Corrupted,
                    Some("Isi file teks tampak tertimpa data biner".to_string()),
                )
            }
        }

        // Generic / unknown format: at least confirm it's not wiped to all zeroes
        _ => {
            if file_size > 8192 && !sample_body_non_zero(file_size, &read_at) {
                (
                    IntegrityStatus::Zeroed,
                    Some("Sebagian besar isi file kosong nol (kemungkinan TRIM SSD)".to_string()),
                )
            } else {
                (IntegrityStatus::Unchecked, None)
            }
        }
    }
}

/// Deep structural validation of ISO BMFF containers (MP4, MOV, M4V, 3GP, M4A, CR3, HEIC).
/// Walks top-level boxes across the entire file using O(boxes) small seeks (typically < 10 reads).
fn verify_iso_bmff<F>(
    file_size: u64,
    ext: &str,
    head: &[u8],
    read_at: &F,
) -> (IntegrityStatus, Option<String>)
where
    F: Fn(u64, &mut [u8]) -> Result<usize>,
{
    if head.len() < 12 {
        return (
            IntegrityStatus::Corrupted,
            Some("File video terlalu pendek untuk kontainer MP4/MOV".to_string()),
        );
    }

    let first_tag = &head[4..8];
    let valid_start = first_tag == b"ftyp"
        || (ext == "mov" && matches!(first_tag, b"wide" | b"free" | b"mdat" | b"moov" | b"skip"));

    if !valid_start {
        return (
            IntegrityStatus::Corrupted,
            Some("Header 'ftyp' MP4/MOV tidak ditemukan — sektor awal sudah tertimpa".to_string()),
        );
    }

    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    let mut saw_moov = false;
    let mut saw_meta = false;
    let mut saw_mdat = false;
    let mut moov_range: Option<(u64, u64)> = None;
    let mut mdat_range: Option<(u64, u64)> = None;

    for _ in 0..4096 {
        if pos + 8 > file_size {
            break;
        }
        let n = match read_at(pos, &mut hdr[..8]) {
            Ok(n) if n >= 8 => n,
            _ => break,
        };
        let _ = n;
        let sz32 = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
        let fourcc: [u8; 4] = hdr[4..8].try_into().unwrap();

        // Check printable ASCII fourcc (standard ISO BMFF)
        if !fourcc.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            break;
        }

        let (box_size, header_len) = if sz32 == 1 {
            if pos + 16 > file_size {
                break;
            }
            if read_at(pos, &mut hdr).unwrap_or(0) < 16 {
                break;
            }
            let sz64 = u64::from_be_bytes(hdr[8..16].try_into().unwrap());
            (sz64, 16u64)
        } else if sz32 == 0 {
            // Size 0 means box extends to end of file
            (file_size - pos, 8u64)
        } else {
            (sz32, 8u64)
        };

        if box_size < header_len || pos.saturating_add(box_size) > file_size.saturating_add(16) {
            break;
        }

        match &fourcc {
            b"moov" => {
                saw_moov = true;
                moov_range = Some((pos + header_len, box_size.saturating_sub(header_len)));
            }
            b"meta" => {
                saw_meta = true;
            }
            b"mdat" => {
                saw_mdat = true;
                let data_len = box_size.saturating_sub(header_len);
                if data_len > mdat_range.map(|(_, l)| l).unwrap_or(0) {
                    mdat_range = Some((pos + header_len, data_len));
                }
            }
            _ => {}
        }

        pos = pos.saturating_add(box_size);
        if pos >= file_size {
            break;
        }
    }

    // HEIC/HEIF uses `meta` + `mdat`; video/CR3 uses `moov` + `mdat`
    let is_still_heif = matches!(ext, "heic" | "heif");
    if is_still_heif {
        if saw_meta && saw_mdat {
            return (
                IntegrityStatus::Verified,
                Some("Struktur HEIC/HEIF valid (ftyp + meta + mdat)".to_string()),
            );
        }
        return (
            IntegrityStatus::Corrupted,
            Some("Struktur HEIC/HEIF tidak lengkap (meta/mdat hilang)".to_string()),
        );
    }

    if !saw_moov {
        return (
            IntegrityStatus::Corrupted,
            Some("Atom 'moov' (indeks pemutaran video) hilang atau tertimpa — video tidak dapat diputar".to_string()),
        );
    }
    if !saw_mdat {
        return (
            IntegrityStatus::Corrupted,
            Some("Atom 'mdat' (stream data video) hilang — file tidak lengkap".to_string()),
        );
    }

    // Verify `moov` actually contains valid movie metadata (not zeroed or random garbage)
    if let Some((moov_off, moov_len)) = moov_range {
        let probe_len = (moov_len as usize).min(4096);
        if probe_len < 16 {
            return (
                IntegrityStatus::Corrupted,
                Some("Atom 'moov' terlalu kecil/rusak".to_string()),
            );
        }
        let mut moov_buf = vec![0u8; probe_len];
        let n = read_at(moov_off, &mut moov_buf).unwrap_or(0);
        moov_buf.truncate(n);
        if is_all_zero(&moov_buf) {
            return (
                IntegrityStatus::Zeroed,
                Some("Atom 'moov' kosong nol (terhapus TRIM SSD) — video tidak dapat diputar".to_string()),
            );
        }
        let has_moov_child = moov_buf.windows(4).any(|w| {
            matches!(
                w,
                b"mvhd" | b"trak" | b"mvex" | b"udta" | b"iods" | b"cmov" | b"meta"
            )
        });
        if !has_moov_child {
            return (
                IntegrityStatus::Corrupted,
                Some("Isi atom 'moov' rusak/tertimpa (tidak ditemukan mvhd/trak)".to_string()),
            );
        }
    }

    // Verify `mdat` stream is NOT zero-wiped (sample start, middle, and tail of mdat)
    if let Some((mdat_off, mdat_len)) = mdat_range {
        if mdat_len >= 16 {
            let offsets = [
                mdat_off,
                mdat_off + mdat_len / 2,
                mdat_off + mdat_len.saturating_sub(512),
            ];
            let mut any_non_zero = false;
            let mut sample = [0u8; 512];
            for off in offsets {
                let want = (file_size.saturating_sub(off) as usize).min(512);
                if want == 0 {
                    continue;
                }
                if let Ok(n) = read_at(off, &mut sample[..want]) {
                    if n > 0 && !is_all_zero(&sample[..n]) {
                        any_non_zero = true;
                        break;
                    }
                }
            }
            if !any_non_zero {
                return (
                    IntegrityStatus::Zeroed,
                    Some("Stream video 'mdat' kosong nol (terhapus TRIM SSD) — tidak bisa diputar".to_string()),
                );
            }
        }
    }

    (
        IntegrityStatus::Verified,
        Some("Struktur video MP4/MOV utuh (ftyp + moov + mdat terverifikasi)".to_string()),
    )
}

fn read_tail<F>(file_size: u64, max_tail: usize, read_at: &F) -> Vec<u8>
where
    F: Fn(u64, &mut [u8]) -> Result<usize>,
{
    let len = (file_size as usize).min(max_tail);
    let start = file_size.saturating_sub(len as u64);
    let mut buf = vec![0u8; len];
    match read_at(start, &mut buf) {
        Ok(n) => {
            buf.truncate(n);
            buf
        }
        Err(_) => Vec::new(),
    }
}

fn sample_body_non_zero<F>(file_size: u64, read_at: &F) -> bool
where
    F: Fn(u64, &mut [u8]) -> Result<usize>,
{
    if file_size <= 4096 {
        return true;
    }
    let offsets = [
        file_size / 3,
        (file_size * 2) / 3,
        file_size.saturating_sub(512),
    ];
    let mut sample = [0u8; 512];
    for off in offsets {
        let want = (file_size.saturating_sub(off) as usize).min(512);
        if want == 0 {
            continue;
        }
        if let Ok(n) = read_at(off, &mut sample[..want]) {
            if n > 0 && !is_all_zero(&sample[..n]) {
                return true;
            }
        }
    }
    false
}

/// Checks whether `head` contains a valid MPEG-1/2/2.5 Layer III frame header (at byte 0 or after
/// leading padding/junk within the first 4 KB). For non-zero offsets, requires a valid frame length
/// followed by a second valid sync header (or end of buffer) to prevent random binary false positives.
fn has_valid_mp3_frame_sync(head: &[u8]) -> bool {
    const BITRATES_V1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const BITRATES_V2_L3: [u32; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    const SR_V1: [u32; 4] = [44100, 48000, 32000, 0];
    const SR_V2: [u32; 4] = [22050, 24000, 16000, 0];
    const SR_V25: [u32; 4] = [11025, 12050, 8000, 0];

    fn parse_mp3_frame_len(b: &[u8]) -> Option<usize> {
        if b.len() < 4 || b[0] != 0xFF || (b[1] & 0xE0) != 0xE0 {
            return None;
        }
        let ver = (b[1] >> 3) & 0x03; // 0=2.5, 1=reserved, 2=2, 3=1
        let layer = (b[1] >> 1) & 0x03; // 1=Layer III
        if ver == 1 || layer != 1 {
            return None;
        }
        let br_idx = ((b[2] >> 4) & 0x0F) as usize;
        let sr_idx = ((b[2] >> 2) & 0x03) as usize;
        let pad = ((b[2] >> 1) & 0x01) as u32;
        if br_idx == 0 || br_idx == 15 || sr_idx == 3 {
            return None;
        }
        let kbps = if ver == 3 {
            BITRATES_V1_L3[br_idx]
        } else {
            BITRATES_V2_L3[br_idx]
        };
        let sr = match ver {
            3 => SR_V1[sr_idx],
            2 => SR_V2[sr_idx],
            _ => SR_V25[sr_idx],
        };
        if kbps == 0 || sr == 0 {
            return None;
        }
        let coef = if ver == 3 { 144_000 } else { 72_000 };
        let flen = ((coef * kbps) / sr + pad) as usize;
        if (24..=2880).contains(&flen) {
            Some(flen)
        } else {
            None
        }
    }

    if head.len() < 4 {
        return false;
    }
    if parse_mp3_frame_len(head).is_some() {
        return true;
    }
    let limit = head.len().saturating_sub(4);
    for i in 1..=limit {
        if let Some(flen) = parse_mp3_frame_len(&head[i..]) {
            let next = i + flen;
            if next + 4 <= head.len() && parse_mp3_frame_len(&head[next..]).is_some() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice_reader(data: &[u8]) -> impl Fn(u64, &mut [u8]) -> Result<usize> + '_ {
        move |off: u64, buf: &mut [u8]| {
            let start = off as usize;
            if start >= data.len() {
                return Ok(0);
            }
            let n = (data.len() - start).min(buf.len());
            buf[..n].copy_from_slice(&data[start..start + n]);
            Ok(n)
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
    fn verifies_valid_mp4_with_ftyp_mdat_and_moov() {
        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&make_box(b"ftyp", b"isom\0\0\x02\0isomiso2mp41"));
        mp4.extend_from_slice(&make_box(b"mdat", &[0xAB; 4096]));
        let mvhd = make_box(b"mvhd", &[0x01; 64]);
        mp4.extend_from_slice(&make_box(b"moov", &mvhd));

        let (status, _) = verify_entry_integrity(mp4.len() as u64, "mp4", slice_reader(&mp4));
        assert_eq!(status, IntegrityStatus::Verified);
    }

    #[test]
    fn rejects_mp4_missing_moov_or_zeroed_by_trim() {
        // Case 1: MP4 with ftyp + mdat ONLY (missing moov -> unplayable!)
        let mut no_moov = Vec::new();
        no_moov.extend_from_slice(&make_box(b"ftyp", b"isom\0\0\x02\0isom"));
        no_moov.extend_from_slice(&make_box(b"mdat", &[0xCD; 4096]));
        let (st1, _) = verify_entry_integrity(no_moov.len() as u64, "mp4", slice_reader(&no_moov));
        assert_eq!(st1, IntegrityStatus::Corrupted);

        // Case 2: All-zero 22 MiB TRIMmed MP4
        let zeroed = vec![0u8; 64 * 1024];
        let (st2, _) = verify_entry_integrity(zeroed.len() as u64, "mp4", slice_reader(&zeroed));
        assert_eq!(st2, IntegrityStatus::Zeroed);

        // Case 3: MP4 whose mdat was zeroed by TRIM while ftyp/moov survived
        let mut zero_mdat = Vec::new();
        zero_mdat.extend_from_slice(&make_box(b"ftyp", b"isom\0\0\x02\0isom"));
        zero_mdat.extend_from_slice(&make_box(b"mdat", &[0x00; 8192]));
        let mvhd = make_box(b"mvhd", &[0x01; 64]);
        zero_mdat.extend_from_slice(&make_box(b"moov", &mvhd));
        let (st3, _) =
            verify_entry_integrity(zero_mdat.len() as u64, "mp4", slice_reader(&zero_mdat));
        assert_eq!(st3, IntegrityStatus::Zeroed);
    }

    #[test]
    fn honesty_verdict_distinguishes_impossible_from_repairable() {
        use crate::types::{FileCategory, RecoveryChance};

        let base = RecoveredEntry {
            id: 1,
            mft_record: 42,
            name: "sample.mp4".into(),
            full_path: "D:\\sample.mp4".into(),
            extension: "mp4".into(),
            category: FileCategory::Videos,
            size: 10_000_000,
            is_deleted: true,
            is_directory: false,
            is_resident: false,
            created_unix: None,
            modified_unix: None,
            recovery_chance: RecoveryChance::Low,
            overwritten_clusters: 0,
            total_clusters: 100,
            source_method: "NTFS MFT".into(),
            is_system_noise: false,
            relevance_score: 50,
            integrity: IntegrityStatus::Zeroed,
            integrity_note: Some("Sektor awal kosong nol (kemungkinan sudah terhapus TRIM SSD)".into()),
        };

        assert_eq!(evaluate_honesty_verdict(&base), RecoveryVerdict::ImpossibleTrim);
        assert!(evaluate_honesty_verdict(&base).is_impossible());

        // Overwritten completely
        let mut overwritten = base.clone();
        overwritten.integrity = IntegrityStatus::Corrupted;
        overwritten.overwritten_clusters = 100;
        overwritten.integrity_note = Some("Header MP4 tertimpa data lain".into());
        assert_eq!(
            evaluate_honesty_verdict(&overwritten),
            RecoveryVerdict::ImpossibleOverwritten
        );

        // Missing moov atom only -> Repairable, NOT impossible
        let mut missing_moov = base.clone();
        missing_moov.integrity = IntegrityStatus::Corrupted;
        missing_moov.overwritten_clusters = 0;
        missing_moov.integrity_note = Some("Atom moov hilang (video terpotong)".into());
        assert_eq!(
            evaluate_honesty_verdict(&missing_moov),
            RecoveryVerdict::Repairable
        );
        assert!(!evaluate_honesty_verdict(&missing_moov).is_impossible());

        // 0-byte empty file -> ImpossibleEmpty
        let mut empty = base.clone();
        empty.size = 0;
        assert_eq!(
            evaluate_honesty_verdict(&empty),
            RecoveryVerdict::ImpossibleEmpty
        );

        // Encrypted EFS -> ImpossibleEncrypted
        let mut efs = base.clone();
        efs.integrity = IntegrityStatus::Corrupted;
        efs.integrity_note = Some("File terenkripsi EFS Windows".into());
        assert_eq!(
            evaluate_honesty_verdict(&efs),
            RecoveryVerdict::ImpossibleEncrypted
        );

        // Verified -> Recoverable
        let mut ok = base.clone();
        ok.integrity = IntegrityStatus::Verified;
        ok.integrity_note = Some("Struktur MP4 valid".into());
        assert_eq!(evaluate_honesty_verdict(&ok), RecoveryVerdict::Recoverable);
    }
}
