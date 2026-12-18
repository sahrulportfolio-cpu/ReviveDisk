//! Extended validated file-carving signatures (Design, CAD, 3D, Pro Audio/Video,
//! Databases, Forensics, Fonts, E-Books, and Archives).
//!
//! Together with the core signatures in `carver::mod`, ReviveDisk Deep Scan
//! supports **85+ structurally validated file formats**.

use crate::io::RawReader;

use super::{find_footer_pattern, CarveHit};

/// Total number of distinct validated extensions supported by Deep Carving.
pub const SUPPORTED_CARVE_FORMAT_COUNT: usize = 86;

/// Fast lock-free prefilter for extended signatures (runs on every 512-byte sector in parallel).
#[inline]
pub fn is_extended_candidate_magic(hdr: &[u8]) -> bool {
    if hdr.len() < 16 {
        return false;
    }
    match hdr[0] {
        // Design / 3D / CAD
        b'g' => hdr.starts_with(b"glTF") || hdr.starts_with(b"gimp xcf "),
        b'B' => hdr.starts_with(b"BLENDER") || hdr.starts_with(b"BZh"),
        b'K' => hdr.starts_with(b"Kaydara FBX Binary") || hdr.starts_with(b"KDMV"),
        b'A' => {
            (hdr.starts_with(b"AC10") && hdr[4].is_ascii_digit() && hdr[5].is_ascii_digit())
                || hdr.starts_with(b"AT&TFORM")
                || hdr.starts_with(b"ARROW1")
        }
        b'<' => hdr.starts_with(b"<svg") || hdr.starts_with(b"<?xml"),
        b'%' => hdr.starts_with(b"%!PS-Adobe-"),
        b'q' => hdr.starts_with(b"qoif"),
        0x76 => hdr.starts_with(&[0x76, 0x2F, 0x31, 0x01]), // OpenEXR
        0x06 => {
            hdr.starts_with(&[
                0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7,
            ]) // Adobe InDesign (.indd)
                || hdr.starts_with(&[0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01]) // MXF
        }
        b'F' => {
            hdr.starts_with(b"FLV\x01")
                || hdr.starts_with(b"FORM")
                || hdr.starts_with(b"FLhd")
                || hdr.starts_with(b"FUJIFILMCCD-RAW")
                || hdr.starts_with(b"FOVb")
                || hdr.starts_with(b"From: ")
        }
        b'I' => {
            hdr.starts_with(b"IIRO") // Olympus ORF
                || hdr.starts_with(b"IIU\x00") // Panasonic RW2
                || hdr.starts_with(b"ITSF") // CHM
        }
        // Pro Audio / Video
        0x30 => hdr.starts_with(&[
            0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA,
        ]), // ASF / WMV / WMA
        b'M' => {
            hdr.starts_with(b"MThd") // MIDI
                || hdr.starts_with(b"MAC ") // Monkey's Audio APE
                || hdr.starts_with(b"MSCF\0\0\0\0") // CAB
                || hdr.starts_with(b"MZ") // PE EXE/DLL
        }
        b'c' => hdr.starts_with(b"caff\x00\x01") || hdr.starts_with(b"conectix"), // CAF / VHD
        b'w' => {
            hdr.starts_with(b"wvpk") // WavPack
                || hdr.starts_with(b"wOFF") // WOFF
                || hdr.starts_with(b"wOF2") // WOFF2
        }
        b'.' => hdr.starts_with(b".snd") || hdr.starts_with(b".RMF"), // AU / RealMedia
        b'R' => hdr.starts_with(b"RIFX") || hdr.starts_with(b"Return-Path: "), // After Effects / EML
        0x47 => hdr.len() >= 16 && hdr[0] == 0x47, // MPEG-TS (checked strictly in probe)
        // Databases & Forensics
        b'P' => hdr.starts_with(b"PAR1"), // Apache Parquet
        b'!' => hdr.starts_with(b"!BDN"), // Outlook PST/OST
        b'E' => hdr.starts_with(b"ElfFile\0"), // Windows EVTX
        b'r' => hdr.starts_with(b"regf"), // Windows Registry Hive
        0x4C => hdr.starts_with(&[0x4C, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00]), // LNK
        b'd' => hdr.starts_with(b"dex\n03") || hdr.starts_with(b"dex\n04"), // Android DEX
        0xCA => hdr.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]), // Java Class
        0x7F => hdr.starts_with(&[0x7F, b'E', b'L', b'F']), // Linux ELF
        0xD4 => hdr.starts_with(&[0xD4, 0xC3, 0xB2, 0xA1]), // PCAP LE
        0xA1 => hdr.starts_with(&[0xA1, 0xB2, 0xC3, 0xD4]), // PCAP BE
        0x0A => hdr.starts_with(&[0x0A, 0x0D, 0x0D, 0x0A]), // PCAPNG
        // Fonts, Archives, VM Disks
        b'O' => hdr.starts_with(b"OTTO"), // OpenType Font
        0x1F => hdr[1] == 0x8B && hdr[2] == 0x08, // GZIP
        0xFD => hdr.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]), // XZ
        0x28 => hdr.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]), // Zstandard
        0x04 => hdr.starts_with(&[0x04, 0x22, 0x4D, 0x18]), // LZ4 Frame
        b'Q' => hdr.starts_with(&[b'Q', b'F', b'I', 0xFB]), // QCOW2
        0x00 => {
            hdr.starts_with(&[0x00, 0x00, 0x01, 0x00]) // ICO
                || hdr.starts_with(&[0x00, 0x00, 0x02, 0x00]) // CUR
                || hdr.starts_with(&[0x00, 0x00, 0x00, 0x0C, 0x6A, 0x50, 0x20, 0x20]) // JP2
                || hdr.starts_with(&[0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20]) // JXL
                || hdr.starts_with(&[0x00, 0x00, 0x01, 0xBA]) // MPEG-PS
                || hdr.starts_with(&[0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00]) // WASM
                || hdr.starts_with(&[0x00, 0x01, 0x00, 0x00]) // TTF / Access MDB/ACCDB
        }
        0x03 => hdr.len() >= 12 && hdr[4] != 0, // dBASE DBF (strictly verified in probe)
        _ => false,
    }
}

/// Structurally validates and measures extended formats at `offset`.
pub(super) fn probe_extended_signature(
    reader: &dyn RawReader,
    offset: u64,
    hdr: &[u8],
    max_avail: u64,
) -> Option<CarveHit> {
    if hdr.len() < 16 || max_avail < 16 {
        return None;
    }

    // ==================== DESIGN, 3D & CAD ====================

    // 1. glTF 2.0 Binary (.glb): "glTF" + version=2 + exact total length (u32 LE)
    if hdr.starts_with(b"glTF") {
        let version = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let total = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as u64;
        if version == 2 && total >= 28 && total <= max_avail && total <= 512 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "glb",
                size: total,
                integrity_note: "Struktur 3D glTF Binary (GLB) tervalidasi",
            });
        }
    }

    // 2. Blender 3D (.blend): "BLENDER" + ptr_size ('_'=32b, '-'=64b) + endian ('v'=LE, 'V'=BE) + walk to ENDB
    if hdr.starts_with(b"BLENDER")
        && matches!(hdr[7], b'_' | b'-')
        && matches!(hdr[8], b'v' | b'V')
        && hdr[9..12].iter().all(|b| b.is_ascii_digit())
    {
        if let Some(sz) = measure_blend(reader, offset, hdr[7] == b'-', hdr[8] == b'v', max_avail) {
            return Some(CarveHit {
                ext: "blend",
                size: sz,
                integrity_note: "Struktur proyek 3D Blender lengkap (DNA..ENDB)",
            });
        }
    }

    // 3. AutoCAD DWG: "AC1012".."AC1032"
    if hdr.starts_with(b"AC10")
        && hdr[4].is_ascii_digit()
        && hdr[5].is_ascii_digit()
        && hdr[6] == 0
    {
        if let Some(sz) = measure_dwg(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "dwg",
                size: sz,
                integrity_note: "Header CAD AutoCAD DWG tervalidasi",
            });
        }
    }

    // 4. Autodesk FBX Binary: "Kaydara FBX Binary  \0\x1A\0"
    if hdr.starts_with(b"Kaydara FBX Binary") && hdr.len() >= 27 && hdr[21] == 0x1A {
        if let Some(sz) = measure_fbx(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "fbx",
                size: sz,
                integrity_note: "Struktur 3D Autodesk FBX Binary tervalidasi",
            });
        }
    }

    // 5. PostScript / Adobe Illustrator EPS/AI: "%!PS-Adobe-" .. "%%EOF"
    if hdr.starts_with(b"%!PS-Adobe-") {
        if let Some(sz) = find_footer_pattern(
            reader,
            offset,
            max_avail.min(64 * 1024 * 1024),
            b"%%EOF",
            false,
        ) {
            if sz >= 64 {
                let ext = if hdr.windows(11).any(|w| w == b"EPSF-") {
                    "eps"
                } else {
                    "ai"
                };
                return Some(CarveHit {
                    ext,
                    size: sz,
                    integrity_note: "Struktur vektor PostScript/EPS/AI lengkap (%%EOF)",
                });
            }
        }
    }

    // 6. SVG Vector: "<svg" .. "</svg>"
    if hdr.starts_with(b"<svg")
        || (hdr.starts_with(b"<?xml") && hdr.windows(4).any(|w| w == b"<svg"))
    {
        if let Some(sz) = find_footer_pattern(
            reader,
            offset,
            max_avail.min(16 * 1024 * 1024),
            b"</svg>",
            false,
        ) {
            if sz >= 32 {
                return Some(CarveHit {
                    ext: "svg",
                    size: sz,
                    integrity_note: "Struktur vektor SVG lengkap (<svg..></svg>)",
                });
            }
        }
    }

    // 7. GIMP XCF: "gimp xcf "
    if hdr.starts_with(b"gimp xcf ") && hdr.len() >= 26 {
        let width = u32::from_be_bytes(hdr[14..18].try_into().unwrap());
        let height = u32::from_be_bytes(hdr[18..22].try_into().unwrap());
        let mode = u32::from_be_bytes(hdr[22..26].try_into().unwrap());
        if width > 0 && width <= 65536 && height > 0 && height <= 65536 && mode <= 2 {
            let sz = max_avail.min(32 * 1024 * 1024);
            if sz >= 64 {
                return Some(CarveHit {
                    ext: "xcf",
                    size: sz,
                    integrity_note: "Header desain GIMP XCF tervalidasi",
                });
            }
        }
    }

    // 8. QOI Image ("qoif" .. 8-byte end marker 00 00 00 00 00 00 00 01)
    if hdr.starts_with(b"qoif") {
        let w = u32::from_be_bytes(hdr[4..8].try_into().unwrap());
        let h = u32::from_be_bytes(hdr[8..12].try_into().unwrap());
        let ch = hdr[12];
        let cs = hdr[13];
        if w > 0 && w <= 32768 && h > 0 && h <= 32768 && (ch == 3 || ch == 4) && cs <= 1 {
            if let Some(sz) = find_footer_pattern(
                reader,
                offset,
                max_avail.min(64 * 1024 * 1024),
                &[0, 0, 0, 0, 0, 0, 0, 1],
                false,
            ) {
                if sz >= 22 {
                    return Some(CarveHit {
                        ext: "qoi",
                        size: sz,
                        integrity_note: "Struktur gambar QOI lengkap",
                    });
                }
            }
        }
    }

    // 9. Windows Icon / Cursor (.ico / .cur): exact max end offset from directory entries
    if (hdr.starts_with(&[0x00, 0x00, 0x01, 0x00]) || hdr.starts_with(&[0x00, 0x00, 0x02, 0x00]))
        && hdr.len() >= 22
    {
        if let Some((ext, sz)) = measure_ico_cur(reader, offset, hdr[2] == 2, max_avail) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur ikon/kursor Windows tervalidasi",
            });
        }
    }

    // 10. JPEG 2000 (.jp2) & JPEG XL container (.jxl)
    if hdr.starts_with(&[0x00, 0x00, 0x00, 0x0C, 0x6A, 0x50, 0x20, 0x20])
        || hdr.starts_with(&[0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20])
    {
        let ext = if hdr[4] == 0x6A { "jp2" } else { "jxl" };
        if let Some(sz) = measure_box_container(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur kontainer gambar JPEG2000/JXL tervalidasi",
            });
        }
    }

    // 11. OpenEXR HDR (.exr): 76 2F 31 01
    if hdr.starts_with(&[0x76, 0x2F, 0x31, 0x01]) && hdr[4] == 2 {
        if let Some(sz) = measure_bounded_nonzero(reader, offset, 64, max_avail.min(64 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext: "exr",
                size: sz,
                integrity_note: "Header HDR OpenEXR tervalidasi",
            });
        }
    }

    // 12. Adobe InDesign (.indd): 16-byte GUID magic
    if hdr.starts_with(&[
        0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7, 0xFE, 0x74, 0xB7,
        0x1D,
    ]) {
        if let Some(sz) = measure_indd(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "indd",
                size: sz,
                integrity_note: "Struktur dokumen Adobe InDesign tervalidasi",
            });
        }
    }

    // 13. Extra Camera RAW: Fujifilm RAF, Olympus ORF, Panasonic RW2, Sigma X3F
    if hdr.starts_with(b"FUJIFILMCCD-RAW") && hdr.len() >= 104 {
        let jpeg_off = u32::from_be_bytes(hdr[84..88].try_into().unwrap()) as u64;
        let jpeg_len = u32::from_be_bytes(hdr[88..92].try_into().unwrap()) as u64;
        let cfa_off = u32::from_be_bytes(hdr[100..104].try_into().unwrap()) as u64;
        let est = cfa_off
            .max(jpeg_off.saturating_add(jpeg_len))
            .saturating_add(4 * 1024 * 1024)
            .min(max_avail);
        if est >= 4096 {
            return Some(CarveHit {
                ext: "raf",
                size: est,
                integrity_note: "Header Fujifilm RAW (RAF) tervalidasi",
            });
        }
    }
    if hdr.starts_with(b"IIRO") || hdr.starts_with(b"IIU\x00") {
        let ext = if hdr[2] == b'R' { "orf" } else { "rw2" };
        if let Some(sz) = measure_bounded_nonzero(reader, offset, 4096, max_avail.min(64 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Header RAW kamera Olympus/Panasonic tervalidasi",
            });
        }
    }
    if hdr.starts_with(b"FOVb") && hdr[6] == 0 {
        if let Some(sz) = measure_bounded_nonzero(reader, offset, 4096, max_avail.min(64 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext: "x3f",
                size: sz,
                integrity_note: "Header Sigma RAW (X3F) tervalidasi",
            });
        }
    }

    // ==================== PRO AUDIO & VIDEO ====================

    // 14. Flash Video (.flv): "FLV\x01" + exact tag walker
    if hdr.starts_with(b"FLV\x01") && (hdr[4] & 0xFA) == 0 {
        if let Some(sz) = measure_flv(reader, offset, max_avail.min(512 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "flv",
                size: sz,
                integrity_note: "Struktur tag video FLV tervalidasi",
            });
        }
    }

    // 15. Windows Media ASF / WMV / WMA: exact file_size in File Properties Object!
    if hdr.starts_with(&[
        0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE,
        0x6C,
    ]) {
        if let Some((ext, sz)) = measure_asf(reader, offset, max_avail.min(1024 * 1024 * 1024)) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur ASF/WMV/WMA tervalidasi",
            });
        }
    }

    // 16. Apple AIFF / AIFC ("FORM" + exact BE length + "AIFF"/"AIFC")
    if hdr.starts_with(b"FORM") && matches!(&hdr[8..12], b"AIFF" | b"AIFC") {
        let form_len = u32::from_be_bytes(hdr[4..8].try_into().unwrap()) as u64;
        let total = form_len.saturating_add(8);
        if total >= 24 && total <= max_avail && total <= 512 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "aiff",
                size: total,
                integrity_note: "Struktur audio AIFF tervalidasi",
            });
        }
    }

    // 17. Standard MIDI (.mid): "MThd" + exact track chunk walk
    if hdr.starts_with(b"MThd") && hdr[4..8] == [0, 0, 0, 6] {
        if let Some(sz) = measure_midi(reader, offset, max_avail.min(32 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "mid",
                size: sz,
                integrity_note: "Struktur track MIDI lengkap (MThd + MTrk)",
            });
        }
    }

    // 18. FL Studio Project (.flp): "FLhd" (header) + "FLdt" (exact data length)
    if hdr.starts_with(b"FLhd") && hdr.len() >= 22 {
        let hd_len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
        if hd_len == 6 && &hdr[14..18] == b"FLdt" {
            let dt_len = u32::from_le_bytes(hdr[18..22].try_into().unwrap()) as u64;
            let total = 22u64.saturating_add(dt_len);
            if total >= 24 && total <= max_avail && total <= 256 * 1024 * 1024 {
                return Some(CarveHit {
                    ext: "flp",
                    size: total,
                    integrity_note: "Struktur proyek DAW FL Studio (.flp) tervalidasi",
                });
            }
        }
    }

    // 19. Adobe After Effects (.aep): "RIFX" + exact BE length + "Egg!"
    if hdr.starts_with(b"RIFX") && &hdr[8..12] == b"Egg!" {
        let len = u32::from_be_bytes(hdr[4..8].try_into().unwrap()) as u64;
        let total = len.saturating_add(8);
        if total >= 32 && total <= max_avail && total <= 512 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "aep",
                size: total,
                integrity_note: "Struktur proyek Adobe After Effects (.aep) tervalidasi",
            });
        }
    }

    // 20. WavPack (.wv): "wvpk" block walker
    if hdr.starts_with(b"wvpk") {
        if let Some(sz) = measure_wavpack(reader, offset, max_avail.min(512 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "wv",
                size: sz,
                integrity_note: "Struktur audio lossless WavPack tervalidasi",
            });
        }
    }

    // 21. Apple Core Audio Format (.caf): "caff\x00\x01" chunk walker
    if hdr.starts_with(b"caff\x00\x01\x00\x00") {
        if let Some(sz) = measure_caf(reader, offset, max_avail.min(512 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "caf",
                size: sz,
                integrity_note: "Struktur Core Audio (.caf) tervalidasi",
            });
        }
    }

    // 22. Sun/NeXT Audio (.au): ".snd" + data_offset + data_size
    if hdr.starts_with(b".snd") && hdr.len() >= 24 {
        let data_off = u32::from_be_bytes(hdr[4..8].try_into().unwrap()) as u64;
        let data_sz = u32::from_be_bytes(hdr[8..12].try_into().unwrap()) as u64;
        let enc = u32::from_be_bytes(hdr[12..16].try_into().unwrap());
        if data_off >= 24 && data_sz > 0 && data_sz != 0xFFFF_FFFF && (1..=27).contains(&enc) {
            let total = data_off.saturating_add(data_sz);
            if total <= max_avail && total <= 256 * 1024 * 1024 {
                return Some(CarveHit {
                    ext: "au",
                    size: total,
                    integrity_note: "Header audio AU tervalidasi",
                });
            }
        }
    }

    // 23. MPEG Program Stream (.mpg): 00 00 01 BA .. 00 00 01 B9
    if hdr.starts_with(&[0x00, 0x00, 0x01, 0xBA]) && (hdr[4] & 0xC0) == 0x40 {
        if let Some(sz) = find_footer_pattern(
            reader,
            offset,
            max_avail.min(512 * 1024 * 1024),
            &[0x00, 0x00, 0x01, 0xB9],
            false,
        ) {
            if sz >= 256 {
                return Some(CarveHit {
                    ext: "mpg",
                    size: sz,
                    integrity_note: "Struktur video MPEG-PS lengkap",
                });
            }
        }
    }

    // 24. MPEG Transport Stream (.ts): 0x47 sync byte repeated strictly every 188 bytes
    if hdr[0] == 0x47 {
        if let Some(sz) = measure_mpeg_ts(reader, offset, max_avail.min(512 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "ts",
                size: sz,
                integrity_note: "Sinkronisasi paket MPEG-TS (188B) tervalidasi",
            });
        }
    }

    // 25. Broadcast MXF (SMPTE KLV): 06 0E 2B 34 02 05 01 01
    if hdr.starts_with(&[0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01]) {
        if let Some(sz) = measure_bounded_nonzero(reader, offset, 512, max_avail.min(512 * 1024 * 1024))
        {
            return Some(CarveHit {
                ext: "mxf",
                size: sz,
                integrity_note: "Header video broadcast MXF (SMPTE KLV) tervalidasi",
            });
        }
    }

    // ==================== DATABASES, FORENSICS & DEV ====================

    // 26. Apache Parquet (.parquet): "PAR1" .. footer_len (4B LE) + "PAR1"
    if hdr.starts_with(b"PAR1") {
        if let Some(sz) = measure_parquet(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "parquet",
                size: sz,
                integrity_note: "Struktur database Apache Parquet lengkap (PAR1..PAR1)",
            });
        }
    }

    // 27. Microsoft Access (.mdb / .accdb): "\x00\x01\x00\x00Standard Jet DB" or "Standard ACE DB"
    if hdr.starts_with(&[0x00, 0x01, 0x00, 0x00]) && hdr.len() >= 20 {
        let is_jet = &hdr[4..19] == b"Standard Jet DB";
        let is_ace = &hdr[4..19] == b"Standard ACE DB";
        if is_jet || is_ace {
            if let Some(sz) =
                measure_bounded_nonzero(reader, offset, 4096, max_avail.min(256 * 1024 * 1024))
            {
                return Some(CarveHit {
                    ext: if is_ace { "accdb" } else { "mdb" },
                    size: sz,
                    integrity_note: "Header database Microsoft Access tervalidasi",
                });
            }
        }
    }

    // 28. dBASE / FoxPro Table (.dbf): exact header_len + num_records * record_len + 0x1A EOF!
    if hdr[0] == 0x03 && hdr.len() >= 32 {
        if let Some(sz) = measure_dbf(reader, offset, hdr, max_avail) {
            return Some(CarveHit {
                ext: "dbf",
                size: sz,
                integrity_note: "Struktur tabel database dBASE (.dbf) tervalidasi",
            });
        }
    }

    // 29. Microsoft Outlook PST / OST: "!BDN" + exact file size
    if hdr.starts_with(b"!BDN") {
        if let Some(sz) = measure_pst(reader, offset, max_avail) {
            return Some(CarveHit {
                ext: "pst",
                size: sz,
                integrity_note: "Struktur arsip email Outlook PST/OST tervalidasi",
            });
        }
    }

    // 30. Windows Event Log (.evtx): "ElfFile\0"
    if hdr.starts_with(b"ElfFile\0") && hdr.len() >= 44 {
        let num_chunks = u16::from_le_bytes([hdr[42], hdr[43]]) as u64;
        let total = 4096u64.saturating_add(num_chunks.saturating_mul(65536));
        if num_chunks > 0 && total <= max_avail && total <= 256 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "evtx",
                size: total,
                integrity_note: "Struktur Windows Event Log (.evtx) tervalidasi",
            });
        }
    }

    // 31. Windows Registry Hive (.regf): "regf" + hbin size at offset 40
    if hdr.starts_with(b"regf") && hdr.len() >= 48 {
        let bins_len = u32::from_le_bytes(hdr[40..44].try_into().unwrap()) as u64;
        let total = 4096u64.saturating_add(bins_len);
        if bins_len >= 4096 && bins_len % 4096 == 0 && total <= max_avail {
            return Some(CarveHit {
                ext: "regf",
                size: total,
                integrity_note: "Struktur Windows Registry Hive tervalidasi",
            });
        }
    }

    // 32. WebAssembly (.wasm): "\0asm\x01\x00\x00\x00" + exact section LEB128 walker!
    if hdr.starts_with(&[0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00]) {
        if let Some(sz) = measure_wasm(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "wasm",
                size: sz,
                integrity_note: "Struktur biner WebAssembly (.wasm) tervalidasi",
            });
        }
    }

    // 33. Android Dalvik Executable (.dex): "dex\n03x\0" + exact file_size at offset 32!
    if (hdr.starts_with(b"dex\n03") || hdr.starts_with(b"dex\n04")) && hdr.len() >= 40 && hdr[7] == 0
    {
        let file_size = u32::from_le_bytes(hdr[32..36].try_into().unwrap()) as u64;
        let hdr_size = u32::from_le_bytes(hdr[36..40].try_into().unwrap());
        if hdr_size == 0x70 && file_size >= 112 && file_size <= max_avail && file_size <= 128 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "dex",
                size: file_size,
                integrity_note: "Header Android DEX tervalidasi",
            });
        }
    }

    // 34. Windows PE Executable / DLL ("MZ" + valid PE\0\0 header + max section end)
    if hdr.starts_with(b"MZ") && hdr.len() >= 64 {
        if let Some((ext, sz)) = measure_pe(reader, offset, hdr, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur PE Executable/DLL Windows tervalidasi",
            });
        }
    }

    // 35. Wireshark PCAP / PCAPNG
    if hdr.starts_with(&[0xD4, 0xC3, 0xB2, 0xA1]) || hdr.starts_with(&[0xA1, 0xB2, 0xC3, 0xD4]) {
        let le = hdr[0] == 0xD4;
        if let Some(sz) = measure_pcap(reader, offset, le, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "pcap",
                size: sz,
                integrity_note: "Struktur tangkapan jaringan PCAP tervalidasi",
            });
        }
    }
    if hdr.starts_with(&[0x0A, 0x0D, 0x0D, 0x0A]) && &hdr[8..12] == &[0x4D, 0x3C, 0x2B, 0x1A] {
        if let Some(sz) = measure_pcapng(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "pcapng",
                size: sz,
                integrity_note: "Struktur tangkapan jaringan PCAPNG tervalidasi",
            });
        }
    }

    // ==================== DOCUMENTS, FONTS & ARCHIVES ====================

    // 36. DjVu Document ("AT&TFORM" + exact BE size)
    if hdr.starts_with(b"AT&TFORM") && hdr.len() >= 16 {
        let len = u32::from_be_bytes(hdr[8..12].try_into().unwrap()) as u64;
        let total = len.saturating_add(12);
        if total >= 24 && total <= max_avail && total <= 256 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "djvu",
                size: total,
                integrity_note: "Struktur dokumen DjVu tervalidasi",
            });
        }
    }

    // 37. Compiled HTML Help (.chm): "ITSF"
    if hdr.starts_with(b"ITSF") && hdr.len() >= 32 {
        let ver = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        if ver == 2 || ver == 3 {
            if let Some(sz) = measure_chm(reader, offset, max_avail.min(128 * 1024 * 1024)) {
                return Some(CarveHit {
                    ext: "chm",
                    size: sz,
                    integrity_note: "Struktur dokumen CHM tervalidasi",
                });
            }
        }
    }

    // 38. Web Fonts WOFF / WOFF2 ("wOFF" / "wOF2" + exact total length at offset 8!)
    if hdr.starts_with(b"wOFF") || hdr.starts_with(b"wOF2") {
        let total = u32::from_be_bytes(hdr[8..12].try_into().unwrap()) as u64;
        if total >= 44 && total <= max_avail && total <= 64 * 1024 * 1024 {
            return Some(CarveHit {
                ext: if hdr[3] == b'2' { "woff2" } else { "woff" },
                size: total,
                integrity_note: "Struktur Web Font WOFF/WOFF2 tervalidasi",
            });
        }
    }

    // 39. TrueType / OpenType Font (.ttf / .otf): exact table directory max end!
    if hdr.starts_with(b"OTTO") || hdr.starts_with(&[0x00, 0x01, 0x00, 0x00]) {
        if let Some((ext, sz)) = measure_sfnt_font(reader, offset, hdr, max_avail) {
            return Some(CarveHit {
                ext,
                size: sz,
                integrity_note: "Struktur font TrueType/OpenType tervalidasi",
            });
        }
    }

    // 40. Microsoft Cabinet Archive (.cab): "MSCF\0\0\0\0" + exact cbCabinet at offset 8!
    if hdr.starts_with(b"MSCF\0\0\0\0") && hdr.len() >= 36 {
        let cab_size = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as u64;
        if cab_size >= 44 && cab_size <= max_avail && cab_size <= 512 * 1024 * 1024 {
            return Some(CarveHit {
                ext: "cab",
                size: cab_size,
                integrity_note: "Struktur arsip Microsoft CAB tervalidasi",
            });
        }
    }

    // 41. Zstandard (.zst): 28 B5 2F FD frame walker
    if hdr.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        if let Some(sz) = measure_zstd(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "zst",
                size: sz,
                integrity_note: "Struktur arsip Zstandard (.zst) tervalidasi",
            });
        }
    }

    // 42. XZ Archive: FD 37 7A 58 5A 00 .. YZ footer
    if hdr.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]) {
        if let Some(sz) = measure_xz(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "xz",
                size: sz,
                integrity_note: "Struktur arsip XZ tervalidasi",
            });
        }
    }

    // 43. GZIP (.gz): 1F 8B 08
    if hdr[0] == 0x1F && hdr[1] == 0x8B && hdr[2] == 0x08 && (hdr[3] & 0xE0) == 0 {
        if let Some(sz) = measure_gzip(reader, offset, max_avail.min(128 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "gz",
                size: sz,
                integrity_note: "Struktur arsip GZIP tervalidasi (CRC32 + ISIZE)",
            });
        }
    }

    // 44. BZip2 (.bz2): "BZh[1-9]" + 0x314159265359 block magic .. 0x177245385090 EOS
    if hdr.starts_with(b"BZh")
        && (b'1'..=b'9').contains(&hdr[3])
        && &hdr[4..10] == &[0x31, 0x41, 0x59, 0x26, 0x53, 0x59]
    {
        if let Some(sz) = find_footer_pattern(
            reader,
            offset,
            max_avail.min(128 * 1024 * 1024),
            &[0x17, 0x72, 0x45, 0x38, 0x50, 0x90],
            false,
        ) {
            let total = sz.saturating_add(4).min(max_avail);
            return Some(CarveHit {
                ext: "bz2",
                size: total,
                integrity_note: "Struktur arsip BZip2 tervalidasi",
            });
        }
    }

    // 45. LZ4 Frame (.lz4): 04 22 4D 18 + exact block walker
    if hdr.starts_with(&[0x04, 0x22, 0x4D, 0x18]) {
        if let Some(sz) = measure_lz4(reader, offset, max_avail.min(256 * 1024 * 1024)) {
            return Some(CarveHit {
                ext: "lz4",
                size: sz,
                integrity_note: "Struktur frame LZ4 lengkap",
            });
        }
    }

    None
}

// ==================== STRUCTURAL MEASURERS ====================

fn measure_blend(
    reader: &dyn RawReader,
    base: u64,
    is_64bit: bool,
    is_le: bool,
    max_len: u64,
) -> Option<u64> {
    let blk_hdr_sz: u64 = if is_64bit { 24 } else { 20 };
    let mut pos = 12u64;
    let mut b = [0u8; 24];
    for _ in 0..100_000 {
        if pos + blk_hdr_sz > max_len {
            return None;
        }
        if reader.read_at(base + pos, &mut b[..blk_hdr_sz as usize]).ok()? < blk_hdr_sz as usize {
            return None;
        }
        let code = &b[0..4];
        let size = if is_le {
            u32::from_le_bytes(b[4..8].try_into().unwrap()) as u64
        } else {
            u32::from_be_bytes(b[4..8].try_into().unwrap()) as u64
        };
        pos = pos.checked_add(blk_hdr_sz)?.checked_add(size)?;
        if pos > max_len {
            return None;
        }
        if code == b"ENDB" {
            return Some(pos);
        }
    }
    None
}

fn measure_dwg(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    // Validate DWG version string AC1012..AC1032
    let mut h = [0u8; 128];
    if reader.read_at(base, &mut h).ok()? < 64 {
        return None;
    }
    let ver: u32 = std::str::from_utf8(&h[2..6]).ok()?.parse().ok()?;
    if !(1012..=1035).contains(&ver) {
        return None;
    }
    // For R2004+ (AC1018+), header has section locator; otherwise bound by non-zero extent
    measure_bounded_nonzero(reader, base, 512, max_len)
}

fn measure_fbx(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 27];
    if reader.read_at(base, &mut h).ok()? < 27 {
        return None;
    }
    let version = u32::from_le_bytes(h[23..27].try_into().unwrap());
    if !(5000..=10000).contains(&version) {
        return None;
    }
    let is_64 = version >= 7500;
    let rec_hdr = if is_64 { 25usize } else { 13usize };
    let mut pos = 27u64;
    let mut buf = [0u8; 25];
    for _ in 0..50_000 {
        if pos + rec_hdr as u64 > max_len {
            return None;
        }
        if reader.read_at(base + pos, &mut buf[..rec_hdr]).ok()? < rec_hdr {
            return None;
        }
        let end_off = if is_64 {
            u64::from_le_bytes(buf[0..8].try_into().unwrap())
        } else {
            u32::from_le_bytes(buf[0..4].try_into().unwrap()) as u64
        };
        if end_off == 0 {
            // Null record terminates top-level FBX node list; FBX footer follows (~160 bytes)
            let end_with_footer = (pos + rec_hdr as u64 + 160).min(max_len);
            return Some(end_with_footer);
        }
        if end_off <= pos || end_off > max_len {
            return None;
        }
        pos = end_off;
    }
    None
}

fn measure_ico_cur(
    reader: &dyn RawReader,
    base: u64,
    is_cur: bool,
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let mut hdr = [0u8; 6];
    if reader.read_at(base, &mut hdr).ok()? < 6 {
        return None;
    }
    let count = u16::from_le_bytes([hdr[4], hdr[5]]) as usize;
    if count == 0 || count > 64 {
        return None;
    }
    let dir_bytes = count * 16;
    if 6 + dir_bytes as u64 > max_len {
        return None;
    }
    let mut dir = vec![0u8; dir_bytes];
    if reader.read_at(base + 6, &mut dir).ok()? < dir_bytes {
        return None;
    }
    let min_off = (6 + dir_bytes) as u64;
    let mut max_end = min_off;
    for ent in dir.chunks_exact(16) {
        let bytes_in_res = u32::from_le_bytes(ent[8..12].try_into().unwrap()) as u64;
        let img_off = u32::from_le_bytes(ent[12..16].try_into().unwrap()) as u64;
        if bytes_in_res < 16 || img_off < min_off {
            return None;
        }
        let end = img_off.checked_add(bytes_in_res)?;
        if end > max_len || end > 16 * 1024 * 1024 {
            return None;
        }
        if end > max_end {
            max_end = end;
        }
    }
    // Verify first entry starts with PNG or DIB header
    let first_off = u32::from_le_bytes(dir[12..16].try_into().unwrap()) as u64;
    let mut probe = [0u8; 8];
    if reader.read_at(base + first_off, &mut probe).ok()? < 8 {
        return None;
    }
    let is_png = probe.starts_with(&[0x89, 0x50, 0x4E, 0x47]);
    let is_dib = u32::from_le_bytes(probe[0..4].try_into().unwrap()) == 40;
    if !is_png && !is_dib {
        return None;
    }
    Some((if is_cur { "cur" } else { "ico" }, max_end))
}

fn measure_box_container(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 0u64;
    let mut b = [0u8; 16];
    for _ in 0..1024 {
        if pos + 8 > max_len {
            break;
        }
        if reader.read_at(base + pos, &mut b[..8]).ok()? < 8 {
            break;
        }
        let sz32 = u32::from_be_bytes(b[0..4].try_into().unwrap()) as u64;
        if !b[4..8].iter().all(|&c| (0x20..=0x7E).contains(&c)) {
            break;
        }
        let sz = if sz32 == 1 {
            if pos + 16 > max_len || reader.read_at(base + pos, &mut b).ok()? < 16 {
                break;
            }
            u64::from_be_bytes(b[8..16].try_into().unwrap())
        } else if sz32 == 0 {
            // Extends to end of file
            return measure_bounded_nonzero(reader, base, pos.max(64), max_len);
        } else {
            sz32
        };
        if sz < 8 || pos.saturating_add(sz) > max_len {
            break;
        }
        pos += sz;
    }
    if pos >= 32 {
        Some(pos)
    } else {
        None
    }
}

fn measure_indd(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 64];
    if reader.read_at(base, &mut h).ok()? < 64 {
        return None;
    }
    if &h[16..24] != b"DOCUMENT" {
        return None;
    }
    let page_size = u32::from_le_bytes(h[44..48].try_into().unwrap()) as u64;
    let total_pages = u32::from_le_bytes(h[48..52].try_into().unwrap()) as u64;
    if (page_size == 4096 || page_size == 8192) && total_pages > 0 {
        let total = page_size.saturating_mul(total_pages);
        if total <= max_len {
            return Some(total);
        }
    }
    None
}

fn measure_flv(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 9];
    if reader.read_at(base, &mut h).ok()? < 9 {
        return None;
    }
    let data_off = u32::from_be_bytes(h[5..9].try_into().unwrap()) as u64;
    if data_off < 9 || data_off + 4 > max_len {
        return None;
    }
    let mut pos = data_off + 4; // skip PreviousTagSize0 (4 bytes)
    let mut tag = [0u8; 11];
    let mut tags = 0usize;
    while pos + 15 <= max_len && tags < 200_000 {
        if reader.read_at(base + pos, &mut tag).ok()? < 11 {
            break;
        }
        let tag_type = tag[0] & 0x1F;
        if !matches!(tag_type, 8 | 9 | 18) {
            break;
        }
        let data_sz = ((tag[1] as u64) << 16) | ((tag[2] as u64) << 8) | (tag[3] as u64);
        let next = pos.checked_add(11)?.checked_add(data_sz)?.checked_add(4)?;
        if next > max_len {
            break;
        }
        pos = next;
        tags += 1;
    }
    if tags >= 2 {
        Some(pos)
    } else {
        None
    }
}

fn measure_asf(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<(&'static str, u64)> {
    let mut hdr = [0u8; 8192];
    let n = reader.read_at(base, &mut hdr).ok()?;
    if n < 64 {
        return None;
    }
    // File Properties Object GUID: A1 DC AB 8C 47 A9 CF 11 8E E4 00 C0 0C 20 53 65
    const FILE_PROPS_GUID: [u8; 16] = [
        0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53,
        0x65,
    ];
    // Video Media GUID: C0 EF 19 BC 4D 5B CF 11 A8 FD 00 80 5F 5C 44 2B
    const VIDEO_GUID: [u8; 16] = [
        0xC0, 0xEF, 0x19, 0xBC, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44,
        0x2B,
    ];

    let fp_pos = hdr[..n].windows(16).position(|w| w == FILE_PROPS_GUID)?;
    if fp_pos + 48 > n {
        return None;
    }
    let file_size = u64::from_le_bytes(hdr[fp_pos + 40..fp_pos + 48].try_into().unwrap());
    if file_size < 128 || file_size > max_len {
        return None;
    }
    let has_video = hdr[..n].windows(16).any(|w| w == VIDEO_GUID);
    Some((if has_video { "wmv" } else { "wma" }, file_size))
}

fn measure_midi(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 14];
    if reader.read_at(base, &mut h).ok()? < 14 {
        return None;
    }
    let ntrks = u16::from_be_bytes([h[10], h[11]]) as usize;
    if ntrks == 0 || ntrks > 256 {
        return None;
    }
    let mut pos = 14u64;
    let mut th = [0u8; 8];
    for _ in 0..ntrks {
        if pos + 8 > max_len || reader.read_at(base + pos, &mut th).ok()? < 8 {
            return None;
        }
        if &th[0..4] != b"MTrk" {
            return None;
        }
        let len = u32::from_be_bytes(th[4..8].try_into().unwrap()) as u64;
        pos = pos.checked_add(8)?.checked_add(len)?;
        if pos > max_len {
            return None;
        }
    }
    Some(pos)
}

fn measure_wavpack(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 0u64;
    let mut bh = [0u8; 32];
    let mut blocks = 0usize;
    while pos + 32 <= max_len && blocks < 100_000 {
        if reader.read_at(base + pos, &mut bh).ok()? < 32 {
            break;
        }
        if &bh[0..4] != b"wvpk" {
            break;
        }
        let ck_size = u32::from_le_bytes(bh[4..8].try_into().unwrap()) as u64;
        let next = pos.checked_add(8)?.checked_add(ck_size)?;
        if ck_size < 24 || next > max_len {
            break;
        }
        pos = next;
        blocks += 1;
    }
    if blocks >= 1 {
        Some(pos)
    } else {
        None
    }
}

fn measure_caf(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 8u64;
    let mut ch = [0u8; 12];
    let mut saw_desc = false;
    let mut saw_data = false;
    for _ in 0..256 {
        if pos + 12 > max_len || reader.read_at(base + pos, &mut ch).ok()? < 12 {
            break;
        }
        if !ch[0..4].iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            break;
        }
        let sz = i64::from_be_bytes(ch[4..12].try_into().unwrap());
        if sz < 0 {
            break;
        }
        if &ch[0..4] == b"desc" {
            saw_desc = true;
        } else if &ch[0..4] == b"data" {
            saw_data = true;
        }
        let next = pos.checked_add(12)?.checked_add(sz as u64)?;
        if next > max_len {
            break;
        }
        pos = next;
    }
    if saw_desc && saw_data {
        Some(pos)
    } else {
        None
    }
}

fn measure_mpeg_ts(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    // Require at least 8 consecutive 188-byte packets starting with 0x47
    let probe_len = (188 * 16).min(max_len as usize);
    if probe_len < 188 * 8 {
        return None;
    }
    let mut probe = vec![0u8; probe_len];
    let n = reader.read_at(base, &mut probe).ok()?;
    let packets = n / 188;
    if packets < 8 {
        return None;
    }
    for i in 0..8 {
        if probe[i * 188] != 0x47 {
            return None;
        }
    }
    // Walk until sync breaks
    let mut pos = 0u64;
    let mut buf = vec![0u8; 188 * 256];
    while pos < max_len {
        let step = ((max_len - pos) as usize).min(buf.len());
        let rn = reader.read_at(base + pos, &mut buf[..step]).ok()?;
        let pkts = rn / 188;
        if pkts == 0 {
            break;
        }
        let mut valid_here = 0usize;
        for i in 0..pkts {
            if buf[i * 188] == 0x47 {
                valid_here += 1;
            } else {
                return Some(pos + (valid_here * 188) as u64);
            }
        }
        pos += (valid_here * 188) as u64;
    }
    if pos >= 188 * 8 {
        Some(pos)
    } else {
        None
    }
}

fn measure_parquet(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    // Parquet files start with "PAR1" and end with <4-byte LE footer_len> + "PAR1"
    let limit = max_len.min(64 * 1024 * 1024);
    let mut pos = 4u64;
    let mut buf = vec![0u8; 64 * 1024];
    while pos < limit {
        let step = ((limit - pos) as usize).min(buf.len());
        let n = reader.read_at(base + pos, &mut buf[..step]).ok()?;
        if n < 8 {
            break;
        }
        for i in 4..=n.saturating_sub(4) {
            if &buf[i..i + 4] == b"PAR1" {
                let end = pos + i as u64 + 4;
                let footer_len = u32::from_le_bytes(buf[i - 4..i].try_into().unwrap()) as u64;
                if footer_len >= 4 && footer_len + 12 <= end {
                    return Some(end);
                }
            }
        }
        if n < buf.len() {
            break;
        }
        pos += (n - 8) as u64;
    }
    None
}

fn measure_dbf(reader: &dyn RawReader, base: u64, hdr: &[u8], max_len: u64) -> Option<u64> {
    let month = hdr[2];
    let day = hdr[3];
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let num_records = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as u64;
    let header_len = u16::from_le_bytes([hdr[8], hdr[9]]) as u64;
    let record_len = u16::from_le_bytes([hdr[10], hdr[11]]) as u64;
    if header_len < 65 || (header_len - 1) % 32 != 0 || record_len == 0 || record_len > 4096 {
        return None;
    }
    let total_no_eof = header_len.checked_add(num_records.checked_mul(record_len)?)?;
    if total_no_eof + 1 > max_len || total_no_eof > 256 * 1024 * 1024 {
        return None;
    }
    // Check header terminator 0x0D at header_len - 1 and optional EOF 0x1A
    let mut term = [0u8; 1];
    if reader.read_at(base + header_len - 1, &mut term).ok()? < 1 || term[0] != 0x0D {
        return None;
    }
    let mut eof = [0u8; 1];
    if reader.read_at(base + total_no_eof, &mut eof).ok()? == 1 && eof[0] == 0x1A {
        Some(total_no_eof + 1)
    } else {
        Some(total_no_eof)
    }
}

fn measure_pst(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 256];
    if reader.read_at(base, &mut h).ok()? < 256 {
        return None;
    }
    if &h[8..10] != b"SM" {
        return None;
    }
    let ver = u16::from_le_bytes([h[10], h[11]]);
    let total = if ver == 14 || ver == 15 {
        // ANSI PST: total file size at offset 0xA8 (u32 LE)
        u32::from_le_bytes(h[0xA8..0xAC].try_into().unwrap()) as u64
    } else if ver >= 23 {
        // Unicode PST: total file size at offset 0xB8 (u64 LE)
        u64::from_le_bytes(h[0xB8..0xC0].try_into().unwrap())
    } else {
        return None;
    };
    if total >= 512 && total <= max_len && total <= 2 * 1024 * 1024 * 1024 {
        Some(total)
    } else {
        None
    }
}

fn read_uleb128(buf: &[u8]) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    for (i, &b) in buf.iter().take(10).enumerate() {
        result |= ((b & 0x7F) as u64).checked_shl(shift)?;
        if (b & 0x80) == 0 {
            return Some((result, i + 1));
        }
        shift += 7;
    }
    None
}

fn measure_wasm(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 8u64;
    let mut b = [0u8; 16];
    let mut sections = 0usize;
    while pos < max_len && sections < 2048 {
        let n = reader.read_at(base + pos, &mut b).ok()?;
        if n < 2 {
            break;
        }
        let sec_id = b[0];
        if sec_id > 12 {
            break;
        }
        let Some((sec_len, used)) = read_uleb128(&b[1..n]) else {
            break;
        };
        // Custom section (id=0) must have a non-empty name (len >= 2); stops on zero-padded slack!
        if sec_id == 0 && sec_len < 2 {
            break;
        }
        if sec_len == 0 {
            break;
        }
        let next = pos.checked_add(1)?.checked_add(used as u64)?.checked_add(sec_len)?;
        if next > max_len {
            break;
        }
        pos = next;
        sections += 1;
    }
    if sections >= 1 && pos > 8 {
        Some(pos)
    } else {
        None
    }
}

fn measure_pe(
    reader: &dyn RawReader,
    base: u64,
    hdr: &[u8],
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let pe_off = u32::from_le_bytes(hdr[60..64].try_into().unwrap()) as u64;
    if pe_off < 64 || pe_off > 4096 || pe_off + 256 > max_len {
        return None;
    }
    let mut pe = [0u8; 256];
    if reader.read_at(base + pe_off, &mut pe).ok()? < 24 {
        return None;
    }
    if &pe[0..4] != b"PE\0\0" {
        return None;
    }
    let num_sections = u16::from_le_bytes([pe[6], pe[7]]) as usize;
    let opt_hdr_size = u16::from_le_bytes([pe[20], pe[21]]) as u64;
    let characteristics = u16::from_le_bytes([pe[22], pe[23]]);
    if num_sections == 0 || num_sections > 96 || opt_hdr_size < 96 || opt_hdr_size > 2048 {
        return None;
    }
    let sec_table_off = pe_off + 24 + opt_hdr_size;
    let sec_bytes = num_sections * 40;
    if sec_table_off + sec_bytes as u64 > max_len {
        return None;
    }
    let mut sec = vec![0u8; sec_bytes];
    if reader.read_at(base + sec_table_off, &mut sec).ok()? < sec_bytes {
        return None;
    }
    let mut max_end = sec_table_off + sec_bytes as u64;
    for s in sec.chunks_exact(40) {
        let raw_sz = u32::from_le_bytes(s[16..20].try_into().unwrap()) as u64;
        let raw_ptr = u32::from_le_bytes(s[20..24].try_into().unwrap()) as u64;
        let end = raw_ptr.saturating_add(raw_sz);
        if end > max_end && end <= max_len {
            max_end = end;
        }
    }
    let is_dll = (characteristics & 0x2000) != 0;
    Some((if is_dll { "dll" } else { "exe" }, max_end))
}

fn measure_pcap(reader: &dyn RawReader, base: u64, le: bool, max_len: u64) -> Option<u64> {
    let mut gh = [0u8; 24];
    if reader.read_at(base, &mut gh).ok()? < 24 {
        return None;
    }
    let maj = if le {
        u16::from_le_bytes([gh[4], gh[5]])
    } else {
        u16::from_be_bytes([gh[4], gh[5]])
    };
    if maj != 2 {
        return None;
    }
    let mut pos = 24u64;
    let mut ph = [0u8; 16];
    let mut pkts = 0usize;
    while pos + 16 <= max_len && pkts < 200_000 {
        if reader.read_at(base + pos, &mut ph).ok()? < 16 {
            break;
        }
        let incl_len = if le {
            u32::from_le_bytes(ph[8..12].try_into().unwrap()) as u64
        } else {
            u32::from_be_bytes(ph[8..12].try_into().unwrap()) as u64
        };
        let orig_len = if le {
            u32::from_le_bytes(ph[12..16].try_into().unwrap()) as u64
        } else {
            u32::from_be_bytes(ph[12..16].try_into().unwrap()) as u64
        };
        if incl_len == 0 || incl_len > 262_144 || incl_len > orig_len {
            break;
        }
        let next = pos.checked_add(16)?.checked_add(incl_len)?;
        if next > max_len {
            break;
        }
        pos = next;
        pkts += 1;
    }
    if pkts >= 1 {
        Some(pos)
    } else {
        None
    }
}

fn measure_pcapng(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut pos = 0u64;
    let mut bh = [0u8; 8];
    let mut blocks = 0usize;
    while pos + 12 <= max_len && blocks < 200_000 {
        if reader.read_at(base + pos, &mut bh).ok()? < 8 {
            break;
        }
        let blk_len = u32::from_le_bytes(bh[4..8].try_into().unwrap()) as u64;
        if blk_len < 12 || blk_len % 4 != 0 || pos + blk_len > max_len {
            break;
        }
        let mut tail = [0u8; 4];
        if reader.read_at(base + pos + blk_len - 4, &mut tail).ok()? < 4 {
            break;
        }
        if u32::from_le_bytes(tail) as u64 != blk_len {
            break;
        }
        pos += blk_len;
        blocks += 1;
    }
    if blocks >= 1 {
        Some(pos)
    } else {
        None
    }
}

fn measure_chm(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 96];
    if reader.read_at(base, &mut h).ok()? < 96 {
        return None;
    }
    let dir_off = u64::from_le_bytes(h[56..64].try_into().unwrap());
    let dir_len = u64::from_le_bytes(h[64..72].try_into().unwrap());
    let end = dir_off.checked_add(dir_len)?;
    if end >= 96 && end <= max_len {
        Some(end)
    } else {
        None
    }
}

fn measure_sfnt_font(
    reader: &dyn RawReader,
    base: u64,
    hdr: &[u8],
    max_len: u64,
) -> Option<(&'static str, u64)> {
    let num_tables = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
    if !(4..=64).contains(&num_tables) {
        return None;
    }
    let dir_bytes = num_tables * 16;
    if 12 + dir_bytes as u64 > max_len {
        return None;
    }
    let mut dir = vec![0u8; dir_bytes];
    if reader.read_at(base + 12, &mut dir).ok()? < dir_bytes {
        return None;
    }
    let mut max_end = (12 + dir_bytes) as u64;
    let mut saw_head = false;
    for rec in dir.chunks_exact(16) {
        if !rec[0..4].iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            return None;
        }
        if &rec[0..4] == b"head" {
            saw_head = true;
        }
        let off = u32::from_be_bytes(rec[8..12].try_into().unwrap()) as u64;
        let len = u32::from_be_bytes(rec[12..16].try_into().unwrap()) as u64;
        if off < 12 + dir_bytes as u64 {
            return None;
        }
        let padded = ((len + 3) / 4) * 4;
        let end = off.checked_add(padded)?;
        if end > max_len || end > 64 * 1024 * 1024 {
            return None;
        }
        if end > max_end {
            max_end = end;
        }
    }
    if !saw_head {
        return None;
    }
    Some((if hdr.starts_with(b"OTTO") { "otf" } else { "ttf" }, max_end))
}

fn measure_zstd(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 18];
    let n = reader.read_at(base, &mut h).ok()?;
    if n < 8 {
        return None;
    }
    let fhd = h[4];
    let single_seg = (fhd & 0x20) != 0;
    let has_checksum = (fhd & 0x04) != 0;
    let dict_flag = fhd & 0x03;
    let fcs_flag = fhd >> 6;

    let mut pos = 5u64;
    if !single_seg {
        pos += 1; // Window_Descriptor
    }
    pos += match dict_flag {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 4,
    };
    pos += match fcs_flag {
        0 => if single_seg { 1 } else { 0 },
        1 => 2,
        2 => 4,
        _ => 8,
    };

    let mut bh = [0u8; 3];
    for _ in 0..100_000 {
        if pos + 3 > max_len || reader.read_at(base + pos, &mut bh).ok()? < 3 {
            return None;
        }
        let raw = (bh[0] as u32) | ((bh[1] as u32) << 8) | ((bh[2] as u32) << 16);
        let last_block = (raw & 1) != 0;
        let blk_type = (raw >> 1) & 3;
        let blk_size = (raw >> 3) as u64;
        if blk_type == 3 {
            return None;
        }
        let payload = if blk_type == 1 { 1 } else { blk_size };
        pos = pos.checked_add(3)?.checked_add(payload)?;
        if pos > max_len {
            return None;
        }
        if last_block {
            if has_checksum {
                pos = pos.checked_add(4)?;
            }
            return if pos <= max_len { Some(pos) } else { None };
        }
    }
    None
}

fn measure_xz(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    // XZ stream ends with "YZ" footer preceded by 4-byte CRC32 + 4-byte backward_size + 2-byte flags
    if let Some(sz) = find_footer_pattern(reader, base, max_len, b"YZ", false) {
        if sz >= 32 {
            return Some(sz);
        }
    }
    None
}

fn measure_gzip(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    // Validate real gzip decompression stream using flate2 to determine exact byte length!
    let probe = max_len.min(16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; probe];
    let n = reader.read_at(base, &mut buf).ok()?;
    if n < 18 {
        return None;
    }
    let mut cursor = std::io::Cursor::new(&buf[..n]);
    let mut decoder = flate2::read::GzDecoder::new(&mut cursor);
    let mut sink = [0u8; 4096];
    let mut decoded = 0u64;
    loop {
        match std::io::Read::read(&mut decoder, &mut sink) {
            Ok(0) => break,
            Ok(k) => {
                decoded += k as u64;
                if decoded > 128 * 1024 * 1024 {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    let consumed = cursor.position();
    if consumed >= 18 && consumed <= n as u64 {
        Some(consumed)
    } else {
        None
    }
}

fn measure_lz4(reader: &dyn RawReader, base: u64, max_len: u64) -> Option<u64> {
    let mut h = [0u8; 15];
    if reader.read_at(base, &mut h).ok()? < 7 {
        return None;
    }
    let flg = h[4];
    if (flg >> 6) != 1 {
        return None;
    }
    let has_content_sz = (flg & 0x08) != 0;
    let has_content_cksum = (flg & 0x04) != 0;
    let has_block_cksum = (flg & 0x10) != 0;
    let has_dict_id = (flg & 0x01) != 0;

    let mut pos = 7u64;
    if has_content_sz {
        pos += 8;
    }
    if has_dict_id {
        pos += 4;
    }

    let mut bsz = [0u8; 4];
    for _ in 0..100_000 {
        if pos + 4 > max_len || reader.read_at(base + pos, &mut bsz).ok()? < 4 {
            return None;
        }
        let raw = u32::from_le_bytes(bsz);
        pos += 4;
        if raw == 0 {
            if has_content_cksum {
                pos += 4;
            }
            return if pos <= max_len { Some(pos) } else { None };
        }
        let data_len = (raw & 0x7FFF_FFFF) as u64;
        pos = pos.checked_add(data_len)?;
        if has_block_cksum {
            pos = pos.checked_add(4)?;
        }
        if pos > max_len {
            return None;
        }
    }
    None
}

/// Scans forward up to `max_len` stopping at a sustained 8 KiB all-zero gap.
fn measure_bounded_nonzero(
    reader: &dyn RawReader,
    base: u64,
    min_size: u64,
    max_len: u64,
) -> Option<u64> {
    let mut pos = 0u64;
    let mut buf = vec![0u8; 4096];
    let mut zero_run = 0usize;
    let mut last_nonzero = 0u64;

    while pos < max_len {
        let step = ((max_len - pos) as usize).min(buf.len());
        let n = reader.read_at(base + pos, &mut buf[..step]).ok()?;
        if n == 0 {
            break;
        }
        if buf[..n].iter().all(|&b| b == 0) {
            zero_run += n;
            if zero_run >= 8192 && last_nonzero >= min_size {
                return Some(last_nonzero);
            }
        } else {
            zero_run = 0;
            last_nonzero = pos + n as u64;
        }
        pos += n as u64;
    }
    if last_nonzero >= min_size {
        Some(last_nonzero)
    } else {
        None
    }
}
