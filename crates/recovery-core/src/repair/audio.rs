use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::{RecoveryError, Result};
use crate::repair::{RepairDetails, RepairReport};
use crate::types::IntegrityStatus;
use crate::validator::{is_all_zero, verify_entry_integrity};

/// Non-destructively repairs corrupted audio files (WAV, MP3, FLAC) and writes the
/// repaired audio to `output_path` with SHA-256 verification.
///
/// Capabilities:
/// 1. **WAV (`RIFF....WAVE`):** Strips leading garbage, locates & validates `fmt ` chunk,
///    aligns PCM `data` chunk length to `block_align`, and rebuilds exact `RIFF` & `data` sizes.
/// 2. **MP3 (`.mp3`):** Preserves valid ID3v2 / ID3v1 tags, scans and validates every MPEG-1/2/2.5
///    Layer III frame (`0xFFE` sync + bitrate/sample-rate frame-length validation), strips
///    corrupted gaps/garbage between frames, and writes a clean playable MP3 stream.
/// 3. **FLAC (`.flac`):** Locates `fLaC` marker, validates `STREAMINFO` & metadata block chain,
///    fixes `last-metadata-block` flag, aligns to first valid FLAC audio frame (`0xFFF8`/`0xFFF9`),
///    and trims leading/trailing corruption.
pub fn repair_audio_file(input_path: &Path, output_path: &Path) -> Result<RepairReport> {
    if !input_path.exists() {
        return Err(RecoveryError::InvalidStructure(format!(
            "File audio rusak tidak ditemukan: {}",
            input_path.display()
        )));
    }
    if input_path == output_path {
        return Err(RecoveryError::InvalidStructure(
            "File hasil perbaikan tidak boleh menimpa file sumber asli. Pilih nama/lokasi file output berbeda.".into(),
        ));
    }

    let raw = fs::read(input_path)?;
    let input_bytes = raw.len() as u64;
    if raw.len() < 16 {
        return Err(RecoveryError::InvalidStructure(
            "File terlalu kecil (< 16 byte) untuk diperbaiki sebagai audio.".into(),
        ));
    }
    if is_all_zero(&raw[..raw.len().min(65536)])
        && is_all_zero(&raw[raw.len() / 2..(raw.len() / 2 + 4096).min(raw.len())])
    {
        return Ok(RepairReport {
            input_path: input_path.display().to_string(),
            output_path: output_path.display().to_string(),
            format: detect_ext_upper(input_path),
            success: false,
            verified_after_repair: false,
            integrity_status: IntegrityStatus::Zeroed,
            input_bytes,
            output_bytes: 0,
            output_sha256: String::new(),
            summary: "File audio sepenuhnya berisi byte nol (0x00 — kemungkinan sudah terhapus SSD TRIM), sehingga tidak ada sampel audio yang bisa diperbaiki.".into(),
            actions_taken: vec![],
            warnings: vec!["Data audio sudah kosong nol permanen di disk.".into()],
            details: RepairDetails::default(),
        });
    }

    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let head = &raw[..raw.len().min(4096)];
    if ext == "wav"
        || (find_subslice(head, b"RIFF").is_some() && find_subslice(head, b"WAVE").is_some())
    {
        repair_wav_bytes(input_path, output_path, &raw)
    } else if ext == "flac" || find_subslice(head, b"fLaC").is_some() {
        repair_flac_bytes(input_path, output_path, &raw)
    } else if ext == "mp3" || head.starts_with(b"ID3") || find_first_mp3_frame(&raw).is_some() {
        repair_mp3_bytes(input_path, output_path, &raw)
    } else {
        Err(RecoveryError::InvalidStructure(format!(
            "Format audio '.{}' belum didukung oleh Audio Repair (didukung: WAV, MP3, FLAC).",
            ext
        )))
    }
}

fn repair_wav_bytes(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();

    let riff_off = find_subslice(raw, b"RIFF");
    let base = if let Some(off) = riff_off {
        if off > 0 {
            actions.push(format!("Membuang {} byte sampah sebelum header 'RIFF'.", off));
        }
        &raw[off..]
    } else {
        raw
    };

    // Locate `fmt ` chunk
    let Some(fmt_pos) = find_subslice(&base[..base.len().min(65536)], b"fmt ") else {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "WAV",
            raw.len() as u64,
            "Chunk format 'fmt ' WAV tidak ditemukan — parameter sample rate & channel tidak diketahui.",
            actions,
            vec!["File mungkin bukan audio PCM WAV atau header awal sudah tertimpa total.".into()],
        ));
    };

    if fmt_pos + 24 > base.len() {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "WAV",
            raw.len() as u64,
            "Chunk 'fmt ' WAV terpotong dan tidak lengkap.",
            actions,
            warnings,
        ));
    }

    let fmt_size = u32::from_le_bytes(base[fmt_pos + 4..fmt_pos + 8].try_into().unwrap()) as usize;
    if fmt_size < 16 || fmt_size > 4096 || fmt_pos + 8 + fmt_size > base.len() {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "WAV",
            raw.len() as u64,
            "Ukuran chunk 'fmt ' WAV tidak valid.",
            actions,
            warnings,
        ));
    }

    let fmt_payload = &base[fmt_pos + 8..fmt_pos + 8 + fmt_size];
    let audio_format = u16::from_le_bytes(fmt_payload[0..2].try_into().unwrap());
    let channels = u16::from_le_bytes(fmt_payload[2..4].try_into().unwrap()).max(1);
    let sample_rate = u32::from_le_bytes(fmt_payload[4..8].try_into().unwrap()).max(1);
    let byte_rate = u32::from_le_bytes(fmt_payload[8..12].try_into().unwrap());
    let block_align = u16::from_le_bytes(fmt_payload[12..14].try_into().unwrap()).max(1);
    let bits_per_sample = u16::from_le_bytes(fmt_payload[14..16].try_into().unwrap());

    let after_fmt = fmt_pos + 8 + fmt_size + (fmt_size % 2);
    let search_region = &base[after_fmt.min(base.len())..];

    let pcm_payload: &[u8] = if let Some(data_rel) = find_subslice(search_region, b"data") {
        let data_start = after_fmt + data_rel + 8;
        if data_start >= base.len() {
            &[]
        } else {
            &base[data_start..]
        }
    } else {
        warnings.push("Tag chunk 'data' tidak ditemukan — memulihkan seluruh byte audio setelah chunk 'fmt '.".into());
        search_region
    };

    if pcm_payload.is_empty() {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "WAV",
            raw.len() as u64,
            "Tidak ada data sampel audio di dalam chunk 'data' WAV.",
            actions,
            warnings,
        ));
    }

    // Align PCM data size to block_align so players never choke on partial sample frames
    let aligned_data_len = (pcm_payload.len() / block_align as usize) * block_align as usize;
    let data_bytes = &pcm_payload[..aligned_data_len.min(u32::MAX as usize - 64)];
    if aligned_data_len < pcm_payload.len() {
        actions.push(format!(
            "Menyelaraskan ujung data audio ke kelipatan block_align ({} byte).",
            block_align
        ));
    }

    let fmt_padded_len = fmt_size + (fmt_size % 2);
    let riff_size = (4 + 8 + fmt_padded_len + 8 + data_bytes.len()) as u32;

    let mut rebuilt = Vec::with_capacity(8 + riff_size as usize);
    rebuilt.extend_from_slice(b"RIFF");
    rebuilt.extend_from_slice(&riff_size.to_le_bytes());
    rebuilt.extend_from_slice(b"WAVE");
    rebuilt.extend_from_slice(b"fmt ");
    rebuilt.extend_from_slice(&(fmt_size as u32).to_le_bytes());
    rebuilt.extend_from_slice(fmt_payload);
    if fmt_size % 2 == 1 {
        rebuilt.push(0);
    }
    rebuilt.extend_from_slice(b"data");
    rebuilt.extend_from_slice(&(data_bytes.len() as u32).to_le_bytes());
    rebuilt.extend_from_slice(data_bytes);

    let effective_byte_rate = if byte_rate > 0 {
        byte_rate as f64
    } else {
        (sample_rate as f64) * (block_align as f64)
    };
    let duration_secs = if effective_byte_rate > 0.0 {
        data_bytes.len() as f64 / effective_byte_rate
    } else {
        0.0
    };
    let sample_frames = data_bytes.len() / block_align as usize;
    let codec_label = match audio_format {
        1 => format!("PCM {bits_per_sample}-bit ({sample_rate} Hz, {channels} ch)"),
        3 => format!("IEEE Float {bits_per_sample}-bit ({sample_rate} Hz, {channels} ch)"),
        _ => format!("WAV Format 0x{audio_format:04X} ({sample_rate} Hz, {channels} ch)"),
    };

    actions.push(format!(
        "Membangun ulang header RIFF/WAVE & memperbaiki ukuran chunk 'data' menjadi {} byte ({:.1} detik).",
        data_bytes.len(),
        duration_secs
    ));

    write_and_verify_audio(
        input_path,
        output_path,
        "WAV",
        "wav",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            audio_frames_recovered: Some(sample_frames),
            codec_detected: Some(codec_label),
            estimated_duration_secs: Some((duration_secs * 10.0).round() / 10.0),
            ..Default::default()
        },
    )
}

#[derive(Debug, Clone, Copy)]
struct Mp3FrameHeader {
    frame_len: usize,
    sample_rate: u32,
    bitrate_kbps: u32,
    samples_per_frame: u32,
    channels: u16,
}

fn parse_mp3_frame_header(b: &[u8]) -> Option<Mp3FrameHeader> {
    if b.len() < 4 {
        return None;
    }
    // 11-bit frame sync: 11111111 111xxxxx
    if b[0] != 0xFF || (b[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_id = (b[1] >> 3) & 0x03; // 0=2.5, 1=reserved, 2=2, 3=1
    let layer = (b[1] >> 1) & 0x03; // 1=Layer III
    if version_id == 1 || layer != 1 {
        return None;
    }
    let bitrate_idx = ((b[2] >> 4) & 0x0F) as usize;
    let sr_idx = ((b[2] >> 2) & 0x03) as usize;
    let padding = ((b[2] >> 1) & 0x01) as usize;
    if bitrate_idx == 0 || bitrate_idx == 15 || sr_idx == 3 {
        return None;
    }

    const MPEG1_L3_BITRATES: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_L3_BITRATES: [u32; 15] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160,
    ];
    const MPEG1_SR: [u32; 3] = [44100, 48000, 32000];
    const MPEG2_SR: [u32; 3] = [22050, 24000, 16000];
    const MPEG25_SR: [u32; 3] = [11025, 12000, 8000];

    let (bitrate_kbps, sample_rate, coeff, samples_per_frame) = match version_id {
        3 => (MPEG1_L3_BITRATES[bitrate_idx], MPEG1_SR[sr_idx], 144usize, 1152u32),
        2 => (MPEG2_L3_BITRATES[bitrate_idx], MPEG2_SR[sr_idx], 72usize, 576u32),
        0 => (MPEG2_L3_BITRATES[bitrate_idx], MPEG25_SR[sr_idx], 72usize, 576u32),
        _ => return None,
    };

    let frame_len = (coeff * (bitrate_kbps as usize) * 1000) / (sample_rate as usize) + padding;
    if frame_len < 24 || frame_len > 2880 {
        return None;
    }
    let channel_mode = (b[3] >> 6) & 0x03;
    let channels = if channel_mode == 3 { 1 } else { 2 };

    Some(Mp3FrameHeader {
        frame_len,
        sample_rate,
        bitrate_kbps,
        samples_per_frame,
        channels,
    })
}

fn find_first_mp3_frame(data: &[u8]) -> Option<usize> {
    let limit = data.len().min(65536);
    for i in 0..limit.saturating_sub(4) {
        if let Some(hdr) = parse_mp3_frame_header(&data[i..]) {
            let next = i + hdr.frame_len;
            if next + 4 <= data.len() && parse_mp3_frame_header(&data[next..]).is_some() {
                return Some(i);
            }
        }
    }
    None
}

fn repair_mp3_bytes(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let warnings = Vec::new();
    let mut rebuilt = Vec::with_capacity(raw.len());

    // Preserve valid ID3v2 header if present at start
    let mut pos = 0usize;
    if raw.len() >= 10 && &raw[0..3] == b"ID3" && raw[3] <= 4 && raw[4] == 0 {
        let tag_size = (((raw[6] & 0x7F) as usize) << 21)
            | (((raw[7] & 0x7F) as usize) << 14)
            | (((raw[8] & 0x7F) as usize) << 7)
            | ((raw[9] & 0x7F) as usize);
        let total_id3 = 10 + tag_size;
        if total_id3 <= raw.len() {
            rebuilt.extend_from_slice(&raw[..total_id3]);
            pos = total_id3;
            actions.push(format!("Mempertahankan metadata ID3v2 ({} byte).", total_id3));
        }
    }

    // Check optional ID3v1 tag at end
    let mut scan_end = raw.len();
    let mut id3v1_tail: Option<&[u8]> = None;
    if raw.len() >= 128 && &raw[raw.len() - 128..raw.len() - 125] == b"TAG" {
        id3v1_tail = Some(&raw[raw.len() - 128..]);
        scan_end = raw.len() - 128;
    }

    // Scan & resync every valid MPEG Layer III frame
    let mut frames_recovered = 0usize;
    let mut skipped_garbage_bytes = 0usize;
    let mut total_duration_secs = 0.0f64;
    let mut last_sr = 44100u32;
    let mut last_br = 128u32;
    let mut last_ch = 2u16;

    while pos + 4 <= scan_end {
        if let Some(hdr) = parse_mp3_frame_header(&raw[pos..scan_end]) {
            if pos + hdr.frame_len <= scan_end {
                // Confirm chain sync (either next frame is also valid, we already locked into stream, or this is near EOF)
                let next_off = pos + hdr.frame_len;
                let chain_ok = frames_recovered > 0
                    || next_off + 4 > scan_end
                    || parse_mp3_frame_header(&raw[next_off..scan_end]).is_some();
                if chain_ok {
                    rebuilt.extend_from_slice(&raw[pos..next_off]);
                    frames_recovered += 1;
                    total_duration_secs += (hdr.samples_per_frame as f64) / (hdr.sample_rate as f64);
                    last_sr = hdr.sample_rate;
                    last_br = hdr.bitrate_kbps;
                    last_ch = hdr.channels;
                    pos = next_off;
                    continue;
                }
            }
        }
        skipped_garbage_bytes += 1;
        pos += 1;
    }

    if frames_recovered == 0 {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "MP3",
            raw.len() as u64,
            "Tidak ditemukan frame audio MPEG Layer III (MP3) yang valid di dalam file.",
            actions,
            vec!["File kemungkinan bukan MP3 atau seluruh sektor audio sudah tertimpa.".into()],
        ));
    }

    if let Some(tail) = id3v1_tail {
        rebuilt.extend_from_slice(tail);
        actions.push("Mempertahankan metadata ID3v1 di akhir file.".into());
    }

    if skipped_garbage_bytes > 0 {
        actions.push(format!(
            "Membuang {} byte sampah/korupsi dan menyinkronkan ulang {} frame MP3 utuh.",
            skipped_garbage_bytes, frames_recovered
        ));
    } else {
        actions.push(format!(
            "Memverifikasi & menulis ulang {} frame MP3 utuh secara bersih.",
            frames_recovered
        ));
    }

    write_and_verify_audio(
        input_path,
        output_path,
        "MP3",
        "mp3",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            audio_frames_recovered: Some(frames_recovered),
            codec_detected: Some(format!(
                "MPEG Layer III ({last_br} kbps, {last_sr} Hz, {last_ch} ch)"
            )),
            estimated_duration_secs: Some((total_duration_secs * 10.0).round() / 10.0),
            ..Default::default()
        },
    )
}

fn repair_flac_bytes(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();

    let Some(flac_off) = find_subslice(raw, b"fLaC") else {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "FLAC",
            raw.len() as u64,
            "Marker 'fLaC' tidak ditemukan di dalam file.",
            actions,
            vec!["Header FLAC sudah hilang atau file bukan FLAC.".into()],
        ));
    };

    if flac_off > 0 {
        actions.push(format!("Membuang {} byte sampah sebelum marker 'fLaC'.", flac_off));
    }
    let slice = &raw[flac_off..];
    if slice.len() < 42 {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "FLAC",
            raw.len() as u64,
            "Header STREAMINFO FLAC terpotong (< 42 byte).",
            actions,
            warnings,
        ));
    }

    // Parse metadata blocks starting at offset 4
    let mut pos = 4usize;
    let mut meta_blocks: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut sample_rate = 44100u32;
    let mut channels = 2u16;
    let mut bits_per_sample = 16u16;
    let mut total_samples = 0u64;

    while pos + 4 <= slice.len() {
        let header_byte = slice[pos];
        let is_last = (header_byte & 0x80) != 0;
        let block_type = header_byte & 0x7F;
        let len = ((slice[pos + 1] as usize) << 16)
            | ((slice[pos + 2] as usize) << 8)
            | (slice[pos + 3] as usize);
        if block_type == 127 || pos + 4 + len > slice.len() {
            warnings.push("Blok metadata FLAC di tengah korup/terpotong — menutup rantai metadata dengan aman.".into());
            break;
        }
        let body = &slice[pos + 4..pos + 4 + len];
        if block_type == 0 && body.len() >= 34 {
            // STREAMINFO
            sample_rate = (((body[10] as u32) << 12)
                | ((body[11] as u32) << 4)
                | ((body[12] as u32) >> 4))
                .max(1);
            channels = (((body[12] >> 1) & 0x07) as u16) + 1;
            bits_per_sample =
                ((((body[12] & 0x01) as u16) << 4) | (((body[13] >> 4) & 0x0F) as u16)) + 1;
            total_samples = (((body[13] & 0x0F) as u64) << 32)
                | ((body[14] as u64) << 24)
                | ((body[15] as u64) << 16)
                | ((body[16] as u64) << 8)
                | (body[17] as u64);
        }
        meta_blocks.push((block_type, body.to_vec()));
        pos += 4 + len;
        if is_last {
            break;
        }
    }

    if meta_blocks.is_empty() || meta_blocks[0].0 != 0 {
        return Ok(failed_audio_report(
            input_path,
            output_path,
            "FLAC",
            raw.len() as u64,
            "Blok STREAMINFO FLAC wajib tidak ditemukan.",
            actions,
            warnings,
        ));
    }

    // Locate first valid FLAC audio frame sync (0xFFF8 or 0xFFF9)
    let mut audio_start = pos;
    let mut found_frame = false;
    let search_limit = (pos + 65536).min(slice.len());
    for i in pos..search_limit.saturating_sub(2) {
        if slice[i] == 0xFF && (slice[i + 1] == 0xF8 || slice[i + 1] == 0xF9) {
            audio_start = i;
            found_frame = true;
            break;
        }
    }
    if found_frame && audio_start > pos {
        actions.push(format!(
            "Menyelaraskan stream ke frame audio FLAC valid (membuang {} byte rusak di antara metadata & audio).",
            audio_start - pos
        ));
    }

    // Validate the final FLAC frame via RFC 9639 CRC-16 (poly 0x8005) and trim truncated tail frame if needed
    let mut audio_bytes = &slice[audio_start..];
    let mut trimmed_tail = false;
    let sync_positions: Vec<usize> = audio_bytes
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| {
            if w[0] == 0xFF && (w[1] == 0xF8 || w[1] == 0xF9) {
                Some(i)
            } else {
                None
            }
        })
        .collect();

    if sync_positions.len() >= 2 {
        // Walk backwards from the last sync marker until we find a frame whose CRC-16 matches
        let mut valid_end = audio_bytes.len();
        for idx in (0..sync_positions.len()).rev() {
            let fstart = sync_positions[idx];
            if valid_end > fstart + 6 {
                let stored_crc =
                    u16::from_be_bytes([audio_bytes[valid_end - 2], audio_bytes[valid_end - 1]]);
                let calc_crc = flac_crc16(&audio_bytes[fstart..valid_end - 2]);
                if stored_crc == calc_crc {
                    break;
                }
            }
            // Frame from fstart..valid_end is truncated/corrupted -> trim at fstart
            if idx > 0 {
                valid_end = fstart;
                trimmed_tail = true;
            }
        }
        if trimmed_tail && valid_end > 0 {
            let removed = audio_bytes.len() - valid_end;
            audio_bytes = &audio_bytes[..valid_end];
            actions.push(format!(
                "Memangkas {} byte frame akhir FLAC yang terpotong (CRC-16 tidak cocok) agar lolos pemutaran bersih.",
                removed
            ));
            // Clear STREAMINFO total_samples & MD5 signature when stream length changed
            if let Some((0, ref mut si)) = meta_blocks.first_mut() {
                if si.len() >= 34 {
                    si[13] &= 0xF0;
                    si[14..18].fill(0);
                    si[18..34].fill(0);
                }
            }
        }
    }

    let frame_syncs = audio_bytes
        .windows(2)
        .filter(|w| w[0] == 0xFF && (w[1] == 0xF8 || w[1] == 0xF9))
        .count();

    // Rebuild clean FLAC: `fLaC` + validated metadata blocks with proper `is_last` bit + audio frames
    let mut rebuilt = Vec::with_capacity(slice.len());
    rebuilt.extend_from_slice(b"fLaC");
    let block_count = meta_blocks.len();
    for (idx, (btype, body)) in meta_blocks.into_iter().enumerate() {
        let flag = if idx + 1 == block_count { 0x80 } else { 0x00 };
        rebuilt.push(flag | (btype & 0x7F));
        let blen = body.len();
        rebuilt.push(((blen >> 16) & 0xFF) as u8);
        rebuilt.push(((blen >> 8) & 0xFF) as u8);
        rebuilt.push((blen & 0xFF) as u8);
        rebuilt.extend_from_slice(&body);
    }
    rebuilt.extend_from_slice(audio_bytes);

    let duration_secs = if total_samples > 0 && sample_rate > 0 {
        total_samples as f64 / sample_rate as f64
    } else {
        0.0
    };
    actions.push(format!(
        "Memvalidasi {} blok metadata FLAC (STREAMINFO {} Hz, {}-bit, {} ch) & {} frame audio.",
        block_count, sample_rate, bits_per_sample, channels, frame_syncs
    ));

    write_and_verify_audio(
        input_path,
        output_path,
        "FLAC",
        "flac",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            audio_frames_recovered: Some(frame_syncs.max(1)),
            codec_detected: Some(format!(
                "FLAC Lossless ({bits_per_sample}-bit, {sample_rate} Hz, {channels} ch)"
            )),
            estimated_duration_secs: if duration_secs > 0.0 {
                Some((duration_secs * 10.0).round() / 10.0)
            } else {
                None
            },
            ..Default::default()
        },
    )
}

/// Computes FLAC frame footer CRC-16 (CRC-16-BUYPASS / polynomial 0x8005, init 0x0000).
fn flac_crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x8005;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn write_and_verify_audio(
    input_path: &Path,
    output_path: &Path,
    format_label: &str,
    ext_lower: &str,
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
    let (integrity, note) = verify_entry_integrity(rebuilt.len() as u64, ext_lower, |off, buf| {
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
            "Audio {format_label} berhasil diperbaiki & lolos verifikasi struktur ({}).",
            note.unwrap_or_else(|| "siap diputar".into())
        )
    } else {
        format!(
            "File audio {format_label} ditulis ulang, namun verifikasi mencatat: {}",
            note.unwrap_or_else(|| "struktur parsial".into())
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

fn failed_audio_report(
    input_path: &Path,
    output_path: &Path,
    format: &str,
    input_bytes: u64,
    summary: &str,
    actions: Vec<String>,
    warnings: Vec<String>,
) -> RepairReport {
    RepairReport {
        input_path: input_path.display().to_string(),
        output_path: output_path.display().to_string(),
        format: format.to_string(),
        success: false,
        verified_after_repair: false,
        integrity_status: IntegrityStatus::Corrupted,
        input_bytes,
        output_bytes: 0,
        output_sha256: String::new(),
        summary: summary.to_string(),
        actions_taken: actions,
        warnings,
        details: RepairDetails::default(),
    }
}

fn detect_ext_upper(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("AUDIO")
        .to_ascii_uppercase()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_wav_with_corrupt_riff_size_and_leading_garbage() {
        let dir = std::env::temp_dir().join("revivedisk_test_audio_wav");
        let _ = fs::create_dir_all(&dir);
        let broken_path = dir.join("broken.wav");
        let fixed_path = dir.join("fixed.wav");

        // Build broken WAV: 12 bytes garbage + RIFF with wrong size (0) + WAVE + fmt + data with wrong size (0) + 4096 bytes PCM
        let mut raw = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        raw.extend_from_slice(b"RIFF");
        raw.extend_from_slice(&0u32.to_le_bytes()); // corrupted size!
        raw.extend_from_slice(b"WAVE");
        raw.extend_from_slice(b"fmt ");
        raw.extend_from_slice(&16u32.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes()); // PCM
        raw.extend_from_slice(&2u16.to_le_bytes()); // stereo
        raw.extend_from_slice(&44100u32.to_le_bytes()); // 44.1 kHz
        raw.extend_from_slice(&(44100u32 * 4).to_le_bytes()); // byte_rate
        raw.extend_from_slice(&4u16.to_le_bytes()); // block_align
        raw.extend_from_slice(&16u16.to_le_bytes()); // 16-bit
        raw.extend_from_slice(b"data");
        raw.extend_from_slice(&0u32.to_le_bytes()); // corrupted data size!
        // 4096 bytes of non-zero audio + 1 stray trailing byte
        for i in 0..4097usize {
            raw.push(((i * 31) % 251 + 1) as u8);
        }
        fs::write(&broken_path, &raw).unwrap();

        let report = repair_audio_file(&broken_path, &fixed_path).unwrap();
        assert!(report.success, "WAV repair should succeed: {}", report.summary);
        assert!(report.verified_after_repair);
        let out = fs::read(&fixed_path).unwrap();
        assert_eq!(&out[0..4], b"RIFF");
        assert_eq!(&out[8..12], b"WAVE");
        let fixed_riff = u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize;
        assert_eq!(fixed_riff + 8, out.len());
        let fixed_data = u32::from_le_bytes(out[40..44].try_into().unwrap()) as usize;
        assert_eq!(fixed_data, 4096); // aligned to 4 bytes

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repairs_mp3_by_stripping_corrupt_gaps_and_resyncing_frames() {
        let dir = std::env::temp_dir().join("revivedisk_test_audio_mp3");
        let _ = fs::create_dir_all(&dir);
        let broken_path = dir.join("broken.mp3");
        let fixed_path = dir.join("fixed.mp3");

        // MPEG-1 Layer III, 128 kbps, 44100 Hz, no padding -> frame_len = 417 bytes
        let mut frame = vec![0x55u8; 417];
        frame[0] = 0xFF;
        frame[1] = 0xFB; // MPEG1 Layer III, no CRC
        frame[2] = 0x90; // 128 kbps, 44100 Hz, padding=0
        frame[3] = 0x00; // Stereo

        let mut broken = Vec::new();
        broken.extend_from_slice(b"GARBAGE_HEADER_123456");
        broken.extend_from_slice(&frame);
        broken.extend_from_slice(&frame);
        broken.extend_from_slice(b"CORRUPT_MIDDLE_SECTOR_XYZ");
        broken.extend_from_slice(&frame);
        broken.extend_from_slice(&frame);
        fs::write(&broken_path, &broken).unwrap();

        let report = repair_audio_file(&broken_path, &fixed_path).unwrap();
        assert!(report.success, "MP3 repair should succeed: {}", report.summary);
        assert_eq!(report.details.audio_frames_recovered, Some(4));
        let out = fs::read(&fixed_path).unwrap();
        assert_eq!(out.len(), 4 * 417);
        assert_eq!(&out[0..2], &[0xFF, 0xFB]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repairs_flac_with_leading_garbage() {
        let dir = std::env::temp_dir().join("revivedisk_test_audio_flac");
        let _ = fs::create_dir_all(&dir);
        let broken_path = dir.join("broken.flac");
        let fixed_path = dir.join("fixed.flac");

        let mut broken = vec![0xAA; 20]; // leading garbage
        broken.extend_from_slice(b"fLaC");
        // STREAMINFO block (type 0, last=1 -> 0x80, len=34)
        broken.extend_from_slice(&[0x80, 0x00, 0x00, 34]);
        let mut si = [0u8; 34];
        // 44100 Hz (0x0AC44), 2 ch (1), 16-bit (15), 44100 samples
        si[10] = 0x0A;
        si[11] = 0xC4;
        si[12] = 0x42; // 44100 lower nibble 4 + ch(1)<<1=2 + bps top bit 0
        si[13] = 0xF0; // bps low 4 bits = 15 (16-bit)
        si[16] = 0xAC;
        si[17] = 0x44;
        broken.extend_from_slice(&si);
        // Synthetic FLAC audio frames
        broken.extend_from_slice(&[0xFF, 0xF8, 0x69, 0x18, 0x01, 0x02, 0x03, 0x04]);
        broken.extend_from_slice(&[0xFF, 0xF8, 0x69, 0x18, 0x05, 0x06, 0x07, 0x08]);
        fs::write(&broken_path, &broken).unwrap();

        let report = repair_audio_file(&broken_path, &fixed_path).unwrap();
        assert!(report.success, "FLAC repair should succeed: {}", report.summary);
        let out = fs::read(&fixed_path).unwrap();
        assert_eq!(&out[0..4], b"fLaC");
        assert_eq!(out[4], 0x80);

        let _ = fs::remove_dir_all(&dir);
    }
}
