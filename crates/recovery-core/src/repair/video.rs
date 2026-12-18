use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::camera::patch_moov_chunk_offsets;
use crate::error::{RecoveryError, Result};
use crate::repair::{RepairDetails, RepairReport};
use crate::types::IntegrityStatus;
use crate::validator::{is_all_zero, verify_entry_integrity};

/// Audio track parameters (`mp4a` / `esds`) extracted from a healthy reference MP4/MOV file.
#[derive(Debug, Clone)]
struct ReferenceAudioTemplate {
    media_timescale: u32,
    sample_delta: u32,
    stsd_box: Vec<u8>,
    channels: u16,
    min_sample_size: usize,
    max_sample_size: usize,
}

/// Codec & track parameters extracted from a healthy reference MP4/MOV file.
#[derive(Debug, Clone)]
struct ReferenceVideoTemplate {
    ftyp_box: Vec<u8>,
    movie_timescale: u32,
    media_timescale: u32,
    frame_delta: u32,
    width_fixed: u32,
    height_fixed: u32,
    stsd_box: Vec<u8>,
    codec: VideoCodec,
    nal_length_size: usize,
    audio: Option<ReferenceAudioTemplate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VideoCodec {
    H264,
    H265,
}

impl VideoCodec {
    fn label(&self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264 / AVC",
            VideoCodec::H265 => "H.265 / HEVC",
        }
    }
}

#[derive(Debug, Clone)]
struct RecoveredFrame {
    data: Vec<u8>,
    is_keyframe: bool,
}

/// Repairs a corrupted MP4, MOV, M4V, 3GP, or AVI video file non-destructively (writes to `output_path`).
///
/// Capabilities:
/// 1. **MP4/MOV with surviving `moov`:** Strips leading/trailing garbage, repairs `mdat` box length,
///    and re-anchors `stco`/`co64` chunk offsets when shifted.
/// 2. **MP4/MOV missing `moov` + healthy reference video:** Extracts codec configuration (`stsd`/`avcC`/`hvcC`),
///    timescales & dimensions from `reference_path`, scans raw H.264/H.265 frames inside `mdat`, and
///    rebuilds a complete ISO/IEC 14496-12 compliant `moov` atom (`mvhd`/`tkhd`/`mdhd`/`stsd`/`stts`/`stss`/`stsc`/`stsz`/`stco|co64`).
/// 3. **MP4/MOV missing `moov` without reference (Annex-B / inline SPS+PPS):** Extracts SPS & PPS directly
///    from the bitstream, synthesizes `avcC`, and builds a complete playable MP4 container.
/// 4. **AVI (`RIFF....AVI `):** Repairs RIFF/movi lengths and rebuilds a complete `idx1` seek index.
pub fn repair_video_file(
    input_path: &Path,
    reference_path: Option<&Path>,
    output_path: &Path,
) -> Result<RepairReport> {
    if !input_path.exists() {
        return Err(RecoveryError::InvalidStructure(format!(
            "File video rusak tidak ditemukan: {}",
            input_path.display()
        )));
    }
    if input_path == output_path {
        return Err(RecoveryError::InvalidStructure(
            "File hasil perbaikan tidak boleh menimpa file sumber asli. Pilih lokasi/nama file output yang berbeda.".into(),
        ));
    }

    let raw = fs::read(input_path)?;
    let input_bytes = raw.len() as u64;
    if raw.len() < 32 {
        return Err(RecoveryError::InvalidStructure(
            "File terlalu kecil (< 32 byte) untuk diperbaiki sebagai video.".into(),
        ));
    }
    if is_all_zero(&raw[..raw.len().min(65536)]) && is_all_zero(&raw[raw.len() / 2..(raw.len() / 2 + 4096).min(raw.len())]) {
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
            summary: "File video sepenuhnya berisi byte nol (0x00 — kemungkinan sudah terhapus SSD TRIM), sehingga tidak ada data frame video yang bisa diperbaiki.".into(),
            actions_taken: vec![],
            warnings: vec!["Data frame video sudah kosong nol permanen di disk.".into()],
            details: RepairDetails::default(),
        });
    }

    let ext_lower = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4")
        .to_ascii_lowercase();

    // Dispatch AVI container repair
    if ext_lower == "avi" || find_subslice(&raw[..raw.len().min(4096)], b"RIFF").is_some()
        && find_subslice(&raw[..raw.len().min(4096)], b"AVI ").is_some()
    {
        return repair_avi_bytes(input_path, output_path, &raw);
    }

    // ISO BMFF (MP4 / MOV / M4V / 3GP) repair pipeline
    repair_mp4_bytes(input_path, reference_path, output_path, &ext_lower, &raw)
}

fn repair_mp4_bytes(
    input_path: &Path,
    reference_path: Option<&Path>,
    output_path: &Path,
    ext_lower: &str,
    raw: &[u8],
) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();
    let format_label = if ext_lower == "mov" {
        "MOV"
    } else if ext_lower == "m4v" {
        "M4V"
    } else if ext_lower == "3gp" {
        "3GP"
    } else {
        "MP4"
    }
    .to_string();

    // 1. Locate `ftyp`, `mdat`, and any surviving `moov` inside `raw`
    let ftyp_pos = find_box_tag(raw, b"ftyp", 0, raw.len().min(1024 * 1024));
    let mdat_pos = find_box_tag(raw, b"mdat", 0, raw.len());
    let moov_pos = find_valid_moov_in_slice(raw);

    // Strategy A: Surviving `moov` exists! Perform structural cleanup, mdat size fix & stco/co64 re-anchoring!
    if let (Some((m_off, m_len)), Some(md_off)) = (moov_pos, mdat_pos) {
        if m_off + m_len <= raw.len() {
            let ftyp_bytes = if let Some(fp) = ftyp_pos {
                let sz = u32::from_be_bytes(raw[fp..fp + 4].try_into().unwrap()) as usize;
                if sz >= 16 && sz <= 256 && fp + sz <= raw.len() {
                    if fp > 0 {
                        actions.push(format!("Memangkas {fp} byte sampah di awal sebelum atom 'ftyp'."));
                    }
                    raw[fp..fp + sz].to_vec()
                } else {
                    actions.push("Membangun ulang atom 'ftyp' standar MP4.".into());
                    default_ftyp(ext_lower)
                }
            } else {
                actions.push("Atom 'ftyp' hilang — menyisipkan header 'ftyp' standar.".into());
                default_ftyp(ext_lower)
            };

            // Determine mdat payload range (everything between mdat header and either moov or end of file)
            let md_sz32 = u32::from_be_bytes(raw[md_off..md_off + 4].try_into().unwrap()) as u64;
            let md_hdr_len = if md_sz32 == 1 { 16usize } else { 8usize };
            let md_data_start = md_off + md_hdr_len;
            let md_data_end = if m_off > md_data_start {
                m_off
            } else if md_sz32 >= md_hdr_len as u64 && md_off + (md_sz32 as usize) <= raw.len() {
                md_off + (md_sz32 as usize)
            } else {
                raw.len()
            };

            if md_data_end > md_data_start {
                let mdat_payload = &raw[md_data_start..md_data_end];
                let new_mdat_box = make_mdat_box(mdat_payload);
                let new_mdat_hdr_len = if mdat_payload.len() + 8 > u32::MAX as usize { 16 } else { 8 };
                let new_mdat_data_off = (ftyp_bytes.len() + new_mdat_hdr_len) as i64;

                let mut moov_bytes = raw[m_off..m_off + m_len].to_vec();

                // Re-anchor stco/co64 chunk offsets if mdat data moved relative to original file!
                // Account for any leading garbage before `ftyp` that shifted `md_data_start` relative to original offsets.
                let leading_garbage = ftyp_pos.unwrap_or(0);
                let orig_mdat_data_start = md_data_start.saturating_sub(leading_garbage) as i64;
                let old_min_chunk = find_min_chunk_offset(&moov_bytes);
                let delta = if let Some(old_min) = old_min_chunk {
                    let old_min_i = old_min as i64;
                    if old_min_i >= orig_mdat_data_start
                        && old_min_i < orig_mdat_data_start + (mdat_payload.len() as i64)
                    {
                        new_mdat_data_off - orig_mdat_data_start
                    } else if old_min_i >= (md_data_start as i64)
                        && old_min_i < (md_data_start as i64) + (mdat_payload.len() as i64)
                    {
                        new_mdat_data_off - (md_data_start as i64)
                    } else {
                        new_mdat_data_off - old_min_i
                    }
                } else {
                    0
                };

                if delta != 0 {
                    patch_moov_chunk_offsets(&mut moov_bytes, delta);
                    actions.push(format!(
                        "Mengkalibrasi ulang seluruh offset chunk stco/co64 sebesar {delta:+} byte."
                    ));
                }

                let mut rebuilt = Vec::with_capacity(
                    ftyp_bytes.len() + new_mdat_box.len() + moov_bytes.len(),
                );
                rebuilt.extend_from_slice(&ftyp_bytes);
                rebuilt.extend_from_slice(&new_mdat_box);
                rebuilt.extend_from_slice(&moov_bytes);

                // Real bitstream validation: verify that H.264/H.265 samples pointed to by stco/stsz inside mdat
                // actually contain valid NAL units (prevents false-positive "OK" when mdat payload is overwritten!).
                let mdat_valid = validate_rebuilt_mp4_bitstream(&rebuilt, new_mdat_data_off as usize, mdat_payload);

                if mdat_valid {
                    actions.push(format!(
                        "Memperbaiki ukuran header 'mdat' ({} byte data) dan menyusun ulang kontainer ftyp + mdat + moov.",
                        mdat_payload.len()
                    ));
                    return write_and_verify_video(
                        input_path,
                        output_path,
                        &format_label,
                        ext_lower,
                        raw.len() as u64,
                        &rebuilt,
                        actions,
                        warnings,
                        RepairDetails {
                            used_reference_video: false,
                            ..Default::default()
                        },
                    );
                } else {
                    // `mdat` interior is corrupted/overwritten! Try salvaging intact frames using self `moov` as template.
                    warnings.push(
                        "Isi stream video di dalam 'mdat' terdeteksi rusak/tertimpa sebagian — mencoba menyelamatkan frame H.264/H.265 yang masih utuh.".into(),
                    );
                    if let Some(self_tpl) = parse_reference_video(&rebuilt) {
                        let (salvaged_frames, salvaged_audio) = extract_video_and_audio_frames(
                            mdat_payload,
                            self_tpl.codec,
                            self_tpl.nal_length_size,
                            self_tpl.audio.as_ref(),
                        );
                        if !salvaged_frames.is_empty() && salvaged_frames.iter().any(|f| f.is_keyframe) {
                            let kf = salvaged_frames.iter().filter(|f| f.is_keyframe).count();
                            let dur = (salvaged_frames.len() as f64 * self_tpl.frame_delta as f64)
                                / (self_tpl.media_timescale.max(1) as f64);
                            actions.push(format!(
                                "Menyelamatkan {} frame {} utuh ({} keyframe IDR, ~{:.1} detik) dari 'mdat' yang rusak sebagian dan membangun ulang indeks 'moov'.",
                                salvaged_frames.len(),
                                self_tpl.codec.label(),
                                kf,
                                dur
                            ));
                            let clean_rebuilt = build_repaired_mp4(&self_tpl, &salvaged_frames, &salvaged_audio);
                            return write_and_verify_video(
                                input_path,
                                output_path,
                                &format_label,
                                ext_lower,
                                raw.len() as u64,
                                &clean_rebuilt,
                                actions,
                                warnings,
                                RepairDetails {
                                    video_frames_recovered: Some(salvaged_frames.len()),
                                    audio_frames_recovered: if salvaged_audio.is_empty() { None } else { Some(salvaged_audio.len()) },
                                    keyframes_recovered: Some(kf),
                                    codec_detected: Some(self_tpl.codec.label().to_string()),
                                    estimated_duration_secs: Some((dur * 10.0).round() / 10.0),
                                    used_reference_video: false,
                                    ..Default::default()
                                },
                            );
                        }
                    }

                    return Ok(RepairReport {
                        input_path: input_path.display().to_string(),
                        output_path: output_path.display().to_string(),
                        format: format_label,
                        success: false,
                        verified_after_repair: false,
                        integrity_status: IntegrityStatus::Corrupted,
                        input_bytes: raw.len() as u64,
                        output_bytes: 0,
                        output_sha256: String::new(),
                        summary: "Header 'moov' masih ada, namun data frame video di dalam 'mdat' sudah rusak parah atau tertimpa data lain sehingga tidak ada keyframe valid yang dapat diputar.".into(),
                        actions_taken: actions,
                        warnings,
                        details: RepairDetails::default(),
                    });
                }
            }
        }
    }

    // Strategy B: Missing or destroyed `moov` atom!
    // Extract mdat payload (either after `mdat` box tag or full raw file if header was wiped)
    let mdat_slice: &[u8] = if let Some(md_off) = mdat_pos {
        let sz32 = u32::from_be_bytes(raw[md_off..md_off + 4].try_into().unwrap());
        let hlen = if sz32 == 1 { 16 } else { 8 };
        &raw[(md_off + hlen).min(raw.len())..]
    } else if let Some(fp) = ftyp_pos {
        let fsz = u32::from_be_bytes(raw[fp..fp + 4].try_into().unwrap()) as usize;
        &raw[(fp + fsz).min(raw.len())..]
    } else {
        raw
    };

    // Load template either from user's healthy reference video OR synthesize from inline H.264 SPS+PPS!
    let (template, used_ref) = if let Some(ref_path) = reference_path {
        let ref_bytes = fs::read(ref_path).map_err(|e| {
            RecoveryError::InvalidStructure(format!(
                "Gagal membaca file video referensi ({}): {e}",
                ref_path.display()
            ))
        })?;
        let tpl = parse_reference_video(&ref_bytes).ok_or_else(|| {
            RecoveryError::InvalidStructure(
                "Video referensi tidak memiliki struktur MP4/MOV sehat (atom moov/stsd/avcC atau hvcC tidak ditemukan).".into(),
            )
        })?;
        actions.push(format!(
            "Mengekstrak konfigurasi codec {} & parameter track dari video referensi sehat.",
            tpl.codec.label()
        ));
        (tpl, true)
    } else if let Some(tpl) = synthesize_h264_template_from_stream(mdat_slice, ext_lower) {
        actions.push(
            "Menemukan parameter SPS & PPS H.264 langsung di dalam bitstream — menyintesis konfigurasi 'avcC' tanpa file referensi.".into(),
        );
        (tpl, false)
    } else {
        return Ok(RepairReport {
            input_path: input_path.display().to_string(),
            output_path: output_path.display().to_string(),
            format: format_label,
            success: false,
            verified_after_repair: false,
            integrity_status: IntegrityStatus::Corrupted,
            input_bytes: raw.len() as u64,
            output_bytes: 0,
            output_sha256: String::new(),
            summary: format!(
                "Atom 'moov' hilang dan bitstream ({:.2} MB) tidak memuat SPS/PPS inline. Sertakan 1 file video referensi sehat yang direkam dari kamera/HP yang sama untuk membangun ulang indeks pemutaran.",
                mdat_slice.len() as f64 / (1024.0 * 1024.0)
            ),
            actions_taken: actions,
            warnings: vec![
                "Pilih 'Video Referensi Sehat' (MP4/MOV pendek dari kamera/HP yang sama) lalu klik Perbaiki Video lagi.".into(),
            ],
            details: RepairDetails::default(),
        });
    };

    // Scan mdat bitstream to recover all intact video frames, IDR keyframes & interleaved AAC audio packets
    let (frames, audio_frames) = extract_video_and_audio_frames(
        mdat_slice,
        template.codec,
        template.nal_length_size,
        template.audio.as_ref(),
    );
    if frames.is_empty() {
        return Ok(RepairReport {
            input_path: input_path.display().to_string(),
            output_path: output_path.display().to_string(),
            format: format_label,
            success: false,
            verified_after_repair: false,
            integrity_status: IntegrityStatus::Corrupted,
            input_bytes: raw.len() as u64,
            output_bytes: 0,
            output_sha256: String::new(),
            summary: "Tidak ditemukan frame video H.264/H.265 yang valid di dalam stream 'mdat'. Kemungkinan isi video sudah tertimpa data lain atau terenkripsi.".into(),
            actions_taken: actions,
            warnings: vec!["Pastikan video referensi berasal dari perangkat & codec yang sama dengan video rusak.".into()],
            details: RepairDetails {
                used_reference_video: used_ref,
                codec_detected: Some(template.codec.label().to_string()),
                ..Default::default()
            },
        });
    }

    let keyframe_count = frames.iter().filter(|f| f.is_keyframe).count();
    let duration_secs = (frames.len() as f64 * template.frame_delta as f64)
        / (template.media_timescale.max(1) as f64);

    actions.push(format!(
        "Memulihkan {} frame video {} ({} keyframe IDR, estimasi durasi {:.1} detik).",
        frames.len(),
        template.codec.label(),
        keyframe_count,
        duration_secs
    ));
    if !audio_frames.is_empty() {
        if let Some(ref atpl) = template.audio {
            actions.push(format!(
                "Memulihkan {} paket audio AAC ({} Hz, {} ch) bersama track video.",
                audio_frames.len(),
                atpl.media_timescale,
                atpl.channels
            ));
        }
    }
    actions.push(
        "Membangun ulang atom 'moov' lengkap (mvhd, tkhd, mdhd, stsd, stts, stss, stsc, stsz, stco/co64)."
            .into(),
    );

    if keyframe_count == 0 {
        warnings.push(
            "Tidak terdeteksi frame keyframe IDR murni — beberapa pemutar mungkin memerlukan beberapa frame untuk mulai menampilkan gambar.".into(),
        );
    }

    // Build canonical playable MP4: ftyp + clean mdat + rebuilt moov (video + optional AAC audio track)
    let rebuilt = build_repaired_mp4(&template, &frames, &audio_frames);

    write_and_verify_video(
        input_path,
        output_path,
        &format_label,
        ext_lower,
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            video_frames_recovered: Some(frames.len()),
            audio_frames_recovered: if audio_frames.is_empty() {
                None
            } else {
                Some(audio_frames.len())
            },
            keyframes_recovered: Some(keyframe_count),
            codec_detected: Some(if !audio_frames.is_empty() {
                format!("{} + AAC", template.codec.label())
            } else {
                template.codec.label().to_string()
            }),
            estimated_duration_secs: Some((duration_secs * 10.0).round() / 10.0),
            used_reference_video: used_ref,
            ..Default::default()
        },
    )
}

fn write_and_verify_video(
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
            "Video {format_label} berhasil diperbaiki & lolos verifikasi struktur ({}).",
            note.unwrap_or_else(|| "siap diputar".into())
        )
    } else {
        format!(
            "File {format_label} ditulis ulang, namun verifikasi mencatat: {}",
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

/// Verifies that H.264/H.265 video chunk offsets inside `moov` actually point to valid
/// length-prefixed NAL units inside `mdat` (prevents false-positive "OK" when `mdat` is overwritten).
fn validate_rebuilt_mp4_bitstream(
    rebuilt: &[u8],
    mdat_data_start: usize,
    mdat_payload: &[u8],
) -> bool {
    let Some(tpl) = parse_reference_video(rebuilt) else {
        // Non-H.264/H.265 codec (e.g. MPEG4, ProRes) — cannot NAL-validate, keep structural check
        return true;
    };
    let len_sz = tpl.nal_length_size.clamp(1, 4);
    let mdat_end = mdat_data_start + mdat_payload.len();

    // Locate video track's `stco` / `co64` offsets inside `moov`
    let Some((moov_off, moov_len)) = find_valid_moov_in_slice(rebuilt) else {
        return false;
    };
    let moov_pay = &rebuilt[moov_off + 8..moov_off + moov_len];
    let mut video_offsets: Vec<usize> = Vec::new();

    fn collect_video_chunk_offsets(buf: &[u8], out: &mut Vec<usize>) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            let tag = &buf[pos + 4..pos + 8];
            if sz < 8 || pos + sz > buf.len() {
                break;
            }
            let pay = &buf[pos + 8..pos + sz];
            if tag == b"trak" {
                // Only inspect video track
                if find_subslice(pay, b"vide").is_some() {
                    collect_stco(pay, out);
                    if !out.is_empty() {
                        return;
                    }
                }
            }
            pos += sz;
        }
    }

    fn collect_stco(buf: &[u8], out: &mut Vec<usize>) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            let tag = &buf[pos + 4..pos + 8];
            if sz < 8 || pos + sz > buf.len() {
                break;
            }
            let pay = &buf[pos + 8..pos + sz];
            match tag {
                b"stco" if pay.len() >= 8 => {
                    let cnt = u32::from_be_bytes(pay[4..8].try_into().unwrap()) as usize;
                    let avail = ((pay.len() - 8) / 4).min(cnt);
                    for i in 0..avail {
                        let o = u32::from_be_bytes(pay[8 + i * 4..12 + i * 4].try_into().unwrap()) as usize;
                        out.push(o);
                    }
                }
                b"co64" if pay.len() >= 8 => {
                    let cnt = u32::from_be_bytes(pay[4..8].try_into().unwrap()) as usize;
                    let avail = ((pay.len() - 8) / 8).min(cnt);
                    for i in 0..avail {
                        let o = u64::from_be_bytes(pay[8 + i * 8..16 + i * 8].try_into().unwrap()) as usize;
                        out.push(o);
                    }
                }
                b"mdia" | b"minf" | b"stbl" => collect_stco(pay, out),
                _ => {}
            }
            pos += sz;
        }
    }

    collect_video_chunk_offsets(moov_pay, &mut video_offsets);
    if video_offsets.is_empty() {
        return false;
    }

    // Sample up to 24 evenly spaced chunks across the video; chunk #0 (initial keyframe) MUST be valid!
    let total = video_offsets.len();
    let sample_cnt = total.min(24);
    let mut valid_hits = 0usize;
    let mut first_valid = false;
    for i in 0..sample_cnt {
        let idx = (i * total) / sample_cnt;
        let off = video_offsets[idx];
        if off < mdat_data_start || off + len_sz + 2 > mdat_end {
            continue;
        }
        let nal_len = read_be_len(&rebuilt[off..off + len_sz]);
        if nal_len >= 2 && off + len_sz + nal_len <= mdat_end {
            let nal = &rebuilt[off + len_sz..off + len_sz + nal_len];
            if classify_nal(nal, tpl.codec).is_some() {
                valid_hits += 1;
                if i == 0 {
                    first_valid = true;
                }
            }
        }
    }

    first_valid && valid_hits * 10 >= sample_cnt * 9
}

/// Repairs a corrupted AVI (`RIFF....AVI `) by fixing RIFF/movi lengths and rebuilding `idx1`.
fn repair_avi_bytes(input_path: &Path, output_path: &Path, raw: &[u8]) -> Result<RepairReport> {
    let mut actions = Vec::new();
    let warnings = Vec::new();

    let Some(riff_pos) = find_subslice(raw, b"RIFF") else {
        return Err(RecoveryError::InvalidStructure(
            "Header 'RIFF' AVI tidak ditemukan.".into(),
        ));
    };
    if riff_pos + 12 > raw.len() || &raw[riff_pos + 8..riff_pos + 12] != b"AVI " {
        return Err(RecoveryError::InvalidStructure(
            "Signature 'AVI ' tidak valid.".into(),
        ));
    }
    if riff_pos > 0 {
        actions.push(format!("Memangkas {riff_pos} byte sampah sebelum header RIFF."));
    }
    let slice = &raw[riff_pos..];

    // Find `LIST....movi`
    let mut movi_pos = None;
    for i in 12..slice.len().saturating_sub(12) {
        if &slice[i..i + 4] == b"LIST" && &slice[i + 8..i + 12] == b"movi" {
            movi_pos = Some(i);
            break;
        }
    }
    let Some(mpos) = movi_pos else {
        return Err(RecoveryError::InvalidStructure(
            "Bagian data stream 'LIST movi' tidak ditemukan pada file AVI.".into(),
        ));
    };

    // Walk all valid chunks inside `movi` and collect entries for a fresh `idx1` index!
    let mut pos = mpos + 12;
    let mut idx1_entries: Vec<u8> = Vec::new();
    let mut video_frames = 0usize;
    let mut valid_movi_end = pos;

    while pos + 8 <= slice.len() {
        let tag = &slice[pos..pos + 4];
        let csz = u32::from_le_bytes(slice[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if tag == b"idx1" {
            break;
        }
        let is_stream_chunk = tag[0].is_ascii_digit()
            && tag[1].is_ascii_digit()
            && matches!(&tag[2..4], b"dc" | b"db" | b"wb" | b"tx");
        let is_rec = tag == b"LIST" || tag == b"JUNK";
        if !is_stream_chunk && !is_rec {
            break;
        }
        let padded = csz + (csz & 1);
        if pos + 8 + csz > slice.len() {
            break;
        }
        if is_stream_chunk {
            let rel_off = (pos - (mpos + 8)) as u32;
            let flags: u32 = if &tag[2..4] == b"dc" || &tag[2..4] == b"db" {
                video_frames += 1;
                0x0000_0010 // AVIIF_KEYFRAME
            } else {
                0x0000_0000
            };
            idx1_entries.extend_from_slice(tag);
            idx1_entries.extend_from_slice(&flags.to_le_bytes());
            idx1_entries.extend_from_slice(&rel_off.to_le_bytes());
            idx1_entries.extend_from_slice(&(csz as u32).to_le_bytes());
        }
        pos += 8 + padded;
        valid_movi_end = pos.min(slice.len());
    }

    let mut rebuilt = Vec::with_capacity(valid_movi_end + 8 + idx1_entries.len());
    rebuilt.extend_from_slice(&slice[..valid_movi_end]);
    if rebuilt.len() & 1 == 1 {
        rebuilt.push(0);
    }

    // Patch `LIST movi` length
    let movi_payload_len = (rebuilt.len() - (mpos + 8)) as u32;
    rebuilt[mpos + 4..mpos + 8].copy_from_slice(&movi_payload_len.to_le_bytes());

    // Append rebuilt `idx1`
    if !idx1_entries.is_empty() {
        rebuilt.extend_from_slice(b"idx1");
        rebuilt.extend_from_slice(&(idx1_entries.len() as u32).to_le_bytes());
        rebuilt.extend_from_slice(&idx1_entries);
        actions.push(format!(
            "Membangun ulang tabel indeks 'idx1' AVI dengan {} entri chunk ({video_frames} frame video).",
            idx1_entries.len() / 16
        ));
    }

    // Patch top-level `RIFF` size
    let riff_size = (rebuilt.len().saturating_sub(8)) as u32;
    rebuilt[4..8].copy_from_slice(&riff_size.to_le_bytes());
    actions.push("Memperbaiki ukuran header 'RIFF' dan 'LIST movi'.".into());

    write_and_verify_video(
        input_path,
        output_path,
        "AVI",
        "avi",
        raw.len() as u64,
        &rebuilt,
        actions,
        warnings,
        RepairDetails {
            video_frames_recovered: Some(video_frames),
            keyframes_recovered: Some(video_frames),
            codec_detected: Some("AVI RIFF Stream".into()),
            ..Default::default()
        },
    )
}

// ============================================================================
// ISO BMFF Reference Parser, Bitstream Frame Scanner & `moov` Builder
// ============================================================================

fn parse_reference_video(data: &[u8]) -> Option<ReferenceVideoTemplate> {
    let mut ftyp_box = None;
    let mut moov_payload = None;

    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let sz32 = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as u64;
        let tag = &data[pos + 4..pos + 8];
        let (bsz, hlen) = if sz32 == 1 && pos + 16 <= data.len() {
            (u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap()), 16usize)
        } else if sz32 == 0 {
            ((data.len() - pos) as u64, 8usize)
        } else {
            (sz32, 8usize)
        };
        if bsz < hlen as u64 || pos + (bsz as usize) > data.len() {
            break;
        }
        let bsz_u = bsz as usize;
        if tag == b"ftyp" {
            ftyp_box = Some(data[pos..pos + bsz_u].to_vec());
        } else if tag == b"moov" {
            moov_payload = Some(&data[pos + hlen..pos + bsz_u]);
        }
        pos += bsz_u;
    }

    let moov = moov_payload?;
    let mut movie_timescale = 1000u32;

    // Parse mvhd timescale + find video track AND optional AAC audio track
    let mut best_track: Option<ReferenceVideoTemplate> = None;
    let mut best_audio: Option<ReferenceAudioTemplate> = None;
    let mut cur = 0usize;
    while cur + 8 <= moov.len() {
        let sz = u32::from_be_bytes(moov[cur..cur + 4].try_into().unwrap()) as usize;
        let tag = &moov[cur + 4..cur + 8];
        if sz < 8 || cur + sz > moov.len() {
            break;
        }
        let pay = &moov[cur + 8..cur + sz];
        if tag == b"mvhd" && pay.len() >= 20 {
            let ver = pay[0];
            movie_timescale = if ver == 1 && pay.len() >= 24 {
                u32::from_be_bytes(pay[20..24].try_into().unwrap())
            } else {
                u32::from_be_bytes(pay[12..16].try_into().unwrap())
            }
            .max(1);
        } else if tag == b"trak" {
            if best_track.is_none() {
                if let Some(tpl) = extract_video_track_template(
                    pay,
                    ftyp_box.clone().unwrap_or_else(|| default_ftyp("mp4")),
                    movie_timescale,
                ) {
                    best_track = Some(tpl);
                    cur += sz;
                    continue;
                }
            }
            if best_audio.is_none() {
                if let Some(atpl) = extract_audio_track_template(pay) {
                    best_audio = Some(atpl);
                }
            }
        }
        cur += sz;
    }

    if let Some(mut tpl) = best_track {
        tpl.movie_timescale = movie_timescale;
        tpl.audio = best_audio;
        return Some(tpl);
    }
    None
}

fn extract_audio_track_template(trak_payload: &[u8]) -> Option<ReferenceAudioTemplate> {
    let mut media_timescale = 48000u32;
    let mut sample_delta = 1024u32;
    let mut is_audio = false;
    let mut stsd_box: Option<Vec<u8>> = None;
    let mut min_sample_size = usize::MAX;
    let mut max_sample_size = 0usize;

    fn walk(
        buf: &[u8],
        media_timescale: &mut u32,
        sample_delta: &mut u32,
        is_audio: &mut bool,
        stsd_box: &mut Option<Vec<u8>>,
        min_sample_size: &mut usize,
        max_sample_size: &mut usize,
    ) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            let tag: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
            if sz < 8 || pos + sz > buf.len() {
                break;
            }
            let pay = &buf[pos + 8..pos + sz];
            match &tag {
                b"mdhd" => {
                    let ver = pay.first().copied().unwrap_or(0);
                    let ts_off = if ver == 1 { 20 } else { 12 };
                    if pay.len() >= ts_off + 4 {
                        *media_timescale =
                            u32::from_be_bytes(pay[ts_off..ts_off + 4].try_into().unwrap()).max(1);
                    }
                }
                b"hdlr" if pay.len() >= 12 => {
                    if &pay[8..12] == b"soun" {
                        *is_audio = true;
                    }
                }
                b"smhd" => *is_audio = true,
                b"stts" if pay.len() >= 16 => {
                    let delta = u32::from_be_bytes(pay[12..16].try_into().unwrap());
                    if delta > 0 {
                        *sample_delta = delta;
                    }
                }
                b"stsz" if pay.len() >= 12 => {
                    let uniform = u32::from_be_bytes(pay[4..8].try_into().unwrap()) as usize;
                    let count = u32::from_be_bytes(pay[8..12].try_into().unwrap()) as usize;
                    if uniform > 0 {
                        *min_sample_size = (*min_sample_size).min(uniform);
                        *max_sample_size = (*max_sample_size).max(uniform);
                    } else {
                        let n = count.min((pay.len() - 12) / 4).min(2048);
                        for i in 0..n {
                            let off = 12 + i * 4;
                            let s = u32::from_be_bytes(pay[off..off + 4].try_into().unwrap()) as usize;
                            if s > 0 {
                                *min_sample_size = (*min_sample_size).min(s);
                                *max_sample_size = (*max_sample_size).max(s);
                            }
                        }
                    }
                }
                b"stsd" => {
                    *stsd_box = Some(buf[pos..pos + sz].to_vec());
                }
                b"mdia" | b"minf" | b"stbl" => {
                    walk(
                        pay,
                        media_timescale,
                        sample_delta,
                        is_audio,
                        stsd_box,
                        min_sample_size,
                        max_sample_size,
                    );
                }
                _ => {}
            }
            pos += sz;
        }
    }

    walk(
        trak_payload,
        &mut media_timescale,
        &mut sample_delta,
        &mut is_audio,
        &mut stsd_box,
        &mut min_sample_size,
        &mut max_sample_size,
    );

    if !is_audio {
        return None;
    }
    let stsd = stsd_box?;
    // Only extract AAC (`mp4a`) audio tracks
    let mp4a_pos = find_subslice(&stsd, b"mp4a")?;
    let channels = if mp4a_pos + 22 <= stsd.len() {
        let ch = u16::from_be_bytes(stsd[mp4a_pos + 20..mp4a_pos + 22].try_into().unwrap());
        if (1..=8).contains(&ch) { ch } else { 2 }
    } else {
        2
    };

    if min_sample_size == usize::MAX || max_sample_size == 0 {
        min_sample_size = 16;
        max_sample_size = 1536;
    }

    Some(ReferenceAudioTemplate {
        media_timescale,
        sample_delta,
        stsd_box: stsd,
        channels,
        min_sample_size,
        max_sample_size,
    })
}

fn extract_video_track_template(
    trak_payload: &[u8],
    ftyp_box: Vec<u8>,
    movie_timescale: u32,
) -> Option<ReferenceVideoTemplate> {
    let mut width_fixed = 1920u32 << 16;
    let mut height_fixed = 1080u32 << 16;
    let mut media_timescale = 30000u32;
    let mut frame_delta = 1000u32;
    let mut is_video = false;
    let mut stsd_box: Option<Vec<u8>> = None;

    fn walk(
        buf: &[u8],
        width_fixed: &mut u32,
        height_fixed: &mut u32,
        media_timescale: &mut u32,
        frame_delta: &mut u32,
        is_video: &mut bool,
        stsd_box: &mut Option<Vec<u8>>,
    ) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            let tag: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
            if sz < 8 || pos + sz > buf.len() {
                break;
            }
            let pay = &buf[pos + 8..pos + sz];
            match &tag {
                b"tkhd" => {
                    let ver = pay.first().copied().unwrap_or(0);
                    let w_off = if ver == 1 { 88 } else { 76 };
                    if pay.len() >= w_off + 8 {
                        *width_fixed = u32::from_be_bytes(pay[w_off..w_off + 4].try_into().unwrap());
                        *height_fixed =
                            u32::from_be_bytes(pay[w_off + 4..w_off + 8].try_into().unwrap());
                    }
                }
                b"mdhd" => {
                    let ver = pay.first().copied().unwrap_or(0);
                    let ts_off = if ver == 1 { 20 } else { 12 };
                    if pay.len() >= ts_off + 4 {
                        *media_timescale =
                            u32::from_be_bytes(pay[ts_off..ts_off + 4].try_into().unwrap()).max(1);
                    }
                }
                b"hdlr" if pay.len() >= 12 => {
                    if &pay[8..12] == b"vide" {
                        *is_video = true;
                    }
                }
                b"vmhd" => *is_video = true,
                b"stts" if pay.len() >= 16 => {
                    let delta = u32::from_be_bytes(pay[12..16].try_into().unwrap());
                    if delta > 0 {
                        *frame_delta = delta;
                    }
                }
                b"stsd" => {
                    *stsd_box = Some(buf[pos..pos + sz].to_vec());
                }
                b"mdia" | b"minf" | b"stbl" => {
                    walk(
                        pay,
                        width_fixed,
                        height_fixed,
                        media_timescale,
                        frame_delta,
                        is_video,
                        stsd_box,
                    );
                }
                _ => {}
            }
            pos += sz;
        }
    }

    walk(
        trak_payload,
        &mut width_fixed,
        &mut height_fixed,
        &mut media_timescale,
        &mut frame_delta,
        &mut is_video,
        &mut stsd_box,
    );

    if !is_video {
        return None;
    }
    let stsd = stsd_box?;

    // Inspect codec & NAL length size inside stsd (`avcC` vs `hvcC`)
    let (codec, nal_len_sz) = if let Some(avcc_pos) = find_subslice(&stsd, b"avcC") {
        let len_sz = if avcc_pos + 9 < stsd.len() {
            ((stsd[avcc_pos + 8] & 0x03) as usize) + 1
        } else {
            4
        };
        (VideoCodec::H264, len_sz.clamp(1, 4))
    } else if let Some(hvcc_pos) = find_subslice(&stsd, b"hvcC") {
        let len_sz = if hvcc_pos + 26 < stsd.len() {
            ((stsd[hvcc_pos + 25] & 0x03) as usize) + 1
        } else {
            4
        };
        (VideoCodec::H265, len_sz.clamp(1, 4))
    } else {
        (VideoCodec::H264, 4)
    };

    Some(ReferenceVideoTemplate {
        ftyp_box,
        movie_timescale,
        media_timescale,
        frame_delta,
        width_fixed,
        height_fixed,
        stsd_box: stsd,
        codec,
        nal_length_size: nal_len_sz,
        audio: None,
    })
}

/// Attempts to extract inline H.264 SPS (NAL 7) + PPS (NAL 8) directly from raw bitstream
/// (supports both Annex-B `00 00 00 01` and 4-byte AVCC length-prefixed NALs) to build a
/// standalone `avcC`/`stsd` without requiring a separate reference video!
fn synthesize_h264_template_from_stream(
    data: &[u8],
    ext_lower: &str,
) -> Option<ReferenceVideoTemplate> {
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;

    // 1. Scan Annex-B start codes first (first 4 MiB)
    let probe_len = data.len().min(4 * 1024 * 1024);
    let annex_nals = split_annex_b_nals(&data[..probe_len]);
    for nal in &annex_nals {
        if nal.is_empty() || (nal[0] & 0x80) != 0 {
            continue;
        }
        let ntype = nal[0] & 0x1F;
        if ntype == 7 && nal.len() >= 4 && sps.is_none() {
            sps = Some(nal.clone());
        } else if ntype == 8 && nal.len() >= 2 && pps.is_none() {
            pps = Some(nal.clone());
        }
        if sps.is_some() && pps.is_some() {
            break;
        }
    }

    // 2. Fallback: scan 4-byte AVCC length-prefixed NAL units
    if sps.is_none() || pps.is_none() {
        let mut pos = 0usize;
        while pos + 5 <= probe_len {
            let nlen = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            if nlen >= 2 && nlen <= 512 && pos + 4 + nlen <= probe_len {
                let hdr = data[pos + 4];
                if (hdr & 0x80) == 0 {
                    let ntype = hdr & 0x1F;
                    if ntype == 7 && nlen >= 4 && sps.is_none() {
                        sps = Some(data[pos + 4..pos + 4 + nlen].to_vec());
                        pos += 4 + nlen;
                        continue;
                    } else if ntype == 8 && pps.is_none() {
                        pps = Some(data[pos + 4..pos + 4 + nlen].to_vec());
                        pos += 4 + nlen;
                        continue;
                    }
                }
            }
            pos += 1;
            if sps.is_some() && pps.is_some() {
                break;
            }
        }
    }

    let sps_bytes = sps?;
    let pps_bytes = pps?;

    // Build standard ISO 14496-15 `avcC` box
    let profile_idc = *sps_bytes.get(1).unwrap_or(&0x64);
    let profile_compat = *sps_bytes.get(2).unwrap_or(&0x00);
    let level_idc = *sps_bytes.get(3).unwrap_or(&0x28);

    let mut avcc_pay = Vec::new();
    avcc_pay.push(1); // configurationVersion
    avcc_pay.push(profile_idc);
    avcc_pay.push(profile_compat);
    avcc_pay.push(level_idc);
    avcc_pay.push(0xFF); // 6 reserved 1-bits + lengthSizeMinusOne=3 (4-byte NAL lengths)
    avcc_pay.push(0xE1); // 3 reserved 1-bits + numOfSPS=1
    avcc_pay.extend_from_slice(&(sps_bytes.len() as u16).to_be_bytes());
    avcc_pay.extend_from_slice(&sps_bytes);
    avcc_pay.push(1); // numOfPPS=1
    avcc_pay.extend_from_slice(&(pps_bytes.len() as u16).to_be_bytes());
    avcc_pay.extend_from_slice(&pps_bytes);
    let avcc_box = make_box(b"avcC", &avcc_pay);

    // Build `avc1` visual sample entry (78-byte fixed header + avcC)
    let width: u16 = 1920;
    let height: u16 = 1080;
    let mut avc1_pay = vec![0u8; 78];
    avc1_pay[6..8].copy_from_slice(&1u16.to_be_bytes()); // data_reference_index = 1
    avc1_pay[24..26].copy_from_slice(&width.to_be_bytes());
    avc1_pay[26..28].copy_from_slice(&height.to_be_bytes());
    avc1_pay[28..32].copy_from_slice(&0x0048_0000u32.to_be_bytes()); // 72 dpi
    avc1_pay[32..36].copy_from_slice(&0x0048_0000u32.to_be_bytes()); // 72 dpi
    avc1_pay[40..42].copy_from_slice(&1u16.to_be_bytes()); // frame_count = 1
    avc1_pay[74..76].copy_from_slice(&0x0018u16.to_be_bytes()); // depth = 24
    avc1_pay[76..78].copy_from_slice(&0xFFFFu16.to_be_bytes()); // pre_defined = -1
    avc1_pay.extend_from_slice(&avcc_box);
    let avc1_box = make_box(b"avc1", &avc1_pay);

    let mut stsd_pay = Vec::new();
    stsd_pay.extend_from_slice(&0u32.to_be_bytes()); // version + flags
    stsd_pay.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
    stsd_pay.extend_from_slice(&avc1_box);
    let stsd_box = make_box(b"stsd", &stsd_pay);

    Some(ReferenceVideoTemplate {
        ftyp_box: default_ftyp(ext_lower),
        movie_timescale: 1000,
        media_timescale: 30000,
        frame_delta: 1000,
        width_fixed: (width as u32) << 16,
        height_fixed: (height as u32) << 16,
        stsd_box,
        codec: VideoCodec::H264,
        nal_length_size: 4,
        audio: None,
    })
}

/// Extracts H.264/H.265 video access units AND interleaved AAC audio packets from raw `mdat` bytes.
fn extract_video_and_audio_frames(
    data: &[u8],
    codec: VideoCodec,
    nal_length_size: usize,
    audio_tpl: Option<&ReferenceAudioTemplate>,
) -> (Vec<RecoveredFrame>, Vec<Vec<u8>>) {
    // First try Annex-B if start codes appear near the start
    let annex_nals = split_annex_b_nals(data);
    if annex_nals.len() >= 2 {
        let frames = group_nals_into_frames(&annex_nals, codec, nal_length_size);
        if !frames.is_empty() {
            return (frames, Vec::new());
        }
    }

    // Standard MP4/MOV AVCC/HVCC length-prefixed NAL stream scan, tracking non-video gaps for interleaved AAC audio
    let mut frames: Vec<RecoveredFrame> = Vec::new();
    let mut non_video_gaps: Vec<(usize, usize)> = Vec::new();
    let mut cur_frame_buf: Vec<u8> = Vec::new();
    let mut cur_has_slice = false;
    let mut cur_is_keyframe = false;
    let mut gap_start: Option<usize> = None;

    let mut pos = 0usize;
    let len_sz = nal_length_size.clamp(1, 4);
    let max_nal_size = 8 * 1024 * 1024usize;

    while pos + len_sz + 2 <= data.len() {
        let nal_len = read_be_len(&data[pos..pos + len_sz]);
        if nal_len >= 2 && nal_len <= max_nal_size && pos + len_sz + nal_len <= data.len() {
            let nal = &data[pos + len_sz..pos + len_sz + nal_len];
            if let Some((is_vcl, is_idr, is_new_au)) = classify_nal(nal, codec) {
                if let Some(gs) = gap_start.take() {
                    if pos > gs {
                        non_video_gaps.push((gs, pos));
                    }
                }
                if is_new_au && cur_has_slice && !cur_frame_buf.is_empty() {
                    frames.push(RecoveredFrame {
                        data: std::mem::take(&mut cur_frame_buf),
                        is_keyframe: cur_is_keyframe,
                    });
                    cur_has_slice = false;
                    cur_is_keyframe = false;
                }

                cur_frame_buf.extend_from_slice(&data[pos..pos + len_sz + nal_len]);
                if is_vcl {
                    cur_has_slice = true;
                    if is_idr {
                        cur_is_keyframe = true;
                    }
                }
                pos += len_sz + nal_len;
                continue;
            }
        }

        // Non-video byte (e.g. interleaved audio packet or corruption)
        if gap_start.is_none() {
            gap_start = Some(pos);
        }
        if cur_has_slice && !cur_frame_buf.is_empty() {
            frames.push(RecoveredFrame {
                data: std::mem::take(&mut cur_frame_buf),
                is_keyframe: cur_is_keyframe,
            });
            cur_has_slice = false;
            cur_is_keyframe = false;
        }
        pos += 1;
    }

    if let Some(gs) = gap_start.take() {
        if data.len() > gs {
            non_video_gaps.push((gs, data.len()));
        }
    }
    if cur_has_slice && !cur_frame_buf.is_empty() {
        frames.push(RecoveredFrame {
            data: cur_frame_buf,
            is_keyframe: cur_is_keyframe,
        });
    }

    let audio_frames = if let Some(atpl) = audio_tpl {
        extract_aac_audio_from_gaps(data, &non_video_gaps, atpl)
    } else {
        Vec::new()
    };

    (frames, audio_frames)
}

/// Recovers AAC audio access units from non-video interleaved gaps inside `mdat`.
/// Supports both ADTS-framed AAC (`0xFFFx`) and raw AAC-LC CPE/SCE packets interleaved between video frames.
fn extract_aac_audio_from_gaps(
    data: &[u8],
    gaps: &[(usize, usize)],
    atpl: &ReferenceAudioTemplate,
) -> Vec<Vec<u8>> {
    let mut audio_packets = Vec::new();
    for &(start, end) in gaps {
        if end <= start || end - start < 8 {
            continue;
        }
        let slice = &data[start..end];
        if is_all_zero(slice) {
            continue;
        }

        // 1. Try ADTS framing inside the gap (0xFFFx syncword)
        let mut adts_found = false;
        let mut p = 0usize;
        while p + 7 <= slice.len() {
            if slice[p] == 0xFF && (slice[p + 1] & 0xF6) == 0xF0 {
                let protection_absent = (slice[p + 1] & 0x01) != 0;
                let hdr_len = if protection_absent { 7 } else { 9 };
                let frame_len = (((slice[p + 3] & 0x03) as usize) << 11)
                    | ((slice[p + 4] as usize) << 3)
                    | (((slice[p + 5] & 0xE0) as usize) >> 5);
                if frame_len > hdr_len && frame_len <= 4096 && p + frame_len <= slice.len() {
                    audio_packets.push(slice[p + hdr_len..p + frame_len].to_vec());
                    adts_found = true;
                    p += frame_len;
                    continue;
                }
            }
            p += 1;
        }
        if adts_found {
            continue;
        }

        // 2. Raw AAC-LC access unit interleaved between video frames:
        // Strictly match a single AAC frame size from the reference `stsz` so concatenated multi-frame
        // gaps are never emitted as one sample (which would produce non-monotonic DTS in decoders).
        let min_ok = (atpl.min_sample_size * 3 / 4).max(16);
        let max_ok = (atpl.max_sample_size + 16).min(1536);
        if (min_ok..=max_ok).contains(&slice.len()) {
            let syn_ele = (slice[0] >> 5) & 0x07;
            let plausible_syn = if atpl.channels >= 2 {
                matches!(syn_ele, 1 | 6) // CPE or FIL
            } else {
                matches!(syn_ele, 0 | 1 | 6) // SCE, CPE, or FIL
            };
            if plausible_syn && !slice.iter().all(|&b| b == 0 || b == 0xFF) {
                audio_packets.push(slice.to_vec());
            }
        }
    }
    audio_packets
}

fn read_be_len(bytes: &[u8]) -> usize {
    let mut val = 0usize;
    for &b in bytes {
        val = (val << 8) | (b as usize);
    }
    val
}

/// Returns `Some((is_vcl_slice, is_idr_keyframe, starts_new_access_unit))` if `nal` is a valid H.264/H.265 NAL unit.
fn classify_nal(nal: &[u8], codec: VideoCodec) -> Option<(bool, bool, bool)> {
    if nal.len() < 2 {
        return None;
    }
    match codec {
        VideoCodec::H264 => {
            let hdr = nal[0];
            if (hdr & 0x80) != 0 {
                return None; // forbidden_zero_bit MUST be 0
            }
            let ntype = hdr & 0x1F;
            match ntype {
                1 => {
                    // Non-IDR slice: first_mb_in_slice == 0 (MSB of nal[1] == 1 in Exp-Golomb) signals start of new picture!
                    let first_slice = (nal[1] & 0x80) != 0;
                    Some((true, false, first_slice))
                }
                5 => {
                    // IDR keyframe slice
                    let first_slice = (nal[1] & 0x80) != 0;
                    Some((true, true, first_slice))
                }
                6 | 7 | 8 | 9 => {
                    // SEI (6), SPS (7), PPS (8), AUD (9) — typically start of new access unit
                    Some((false, false, matches!(ntype, 7 | 9)))
                }
                _ => None,
            }
        }
        VideoCodec::H265 => {
            if (nal[0] & 0x80) != 0 {
                return None;
            }
            let ntype = (nal[0] >> 1) & 0x3F;
            let layer_id = ((nal[0] & 0x01) << 5) | ((nal[1] >> 3) & 0x1F);
            let tid = nal[1] & 0x07;
            if layer_id > 0 || tid == 0 {
                return None;
            }
            match ntype {
                0..=9 => {
                    // Trailing/TSA/STSA/RADL/RASL non-IDR slices
                    let first_slice = nal.len() >= 3 && (nal[2] & 0x80) != 0;
                    Some((true, false, first_slice))
                }
                16..=21 => {
                    // BLA / IDR / CRA keyframes
                    let first_slice = nal.len() >= 3 && (nal[2] & 0x80) != 0;
                    Some((true, true, first_slice))
                }
                32 | 33 | 34 | 35 | 39 => {
                    // VPS, SPS, PPS, AUD, Prefix SEI
                    Some((false, false, matches!(ntype, 32 | 35)))
                }
                _ => None,
            }
        }
    }
}

fn split_annex_b_nals(data: &[u8]) -> Vec<Vec<u8>> {
    let mut positions: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i + 4 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 0 && data[i + 3] == 1 {
                positions.push((i, 4));
                i += 4;
                continue;
            } else if data[i + 2] == 1 {
                positions.push((i, 3));
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    let mut out = Vec::new();
    for idx in 0..positions.len() {
        let start = positions[idx].0 + positions[idx].1;
        let end = if idx + 1 < positions.len() {
            positions[idx + 1].0
        } else {
            data.len()
        };
        if end > start {
            out.push(data[start..end].to_vec());
        }
    }
    out
}

fn group_nals_into_frames(
    nals: &[Vec<u8>],
    codec: VideoCodec,
    nal_length_size: usize,
) -> Vec<RecoveredFrame> {
    let mut frames = Vec::new();
    let mut cur_buf = Vec::new();
    let mut has_slice = false;
    let mut is_key = false;
    let len_sz = nal_length_size.clamp(1, 4);

    for nal in nals {
        let Some((is_vcl, is_idr, is_new_au)) = classify_nal(nal, codec) else {
            continue;
        };
        if is_new_au && has_slice && !cur_buf.is_empty() {
            frames.push(RecoveredFrame {
                data: std::mem::take(&mut cur_buf),
                is_keyframe: is_key,
            });
            has_slice = false;
            is_key = false;
        }
        // Convert Annex-B NAL to length-prefixed AVCC/HVCC format for MP4 `mdat`
        let nlen = nal.len() as u32;
        let be = nlen.to_be_bytes();
        cur_buf.extend_from_slice(&be[4 - len_sz..]);
        cur_buf.extend_from_slice(nal);
        if is_vcl {
            has_slice = true;
            if is_idr {
                is_key = true;
            }
        }
    }
    if has_slice && !cur_buf.is_empty() {
        frames.push(RecoveredFrame {
            data: cur_buf,
            is_keyframe: is_key,
        });
    }
    frames
}

/// Constructs a complete ISO/IEC 14496-12 MP4 file: `ftyp` + `mdat` + freshly indexed `moov`
/// (with video track and optional AAC audio track).
fn build_repaired_mp4(
    tpl: &ReferenceVideoTemplate,
    frames: &[RecoveredFrame],
    audio_frames: &[Vec<u8>],
) -> Vec<u8> {
    let has_audio = tpl.audio.is_some() && !audio_frames.is_empty();
    let video_payload_len: u64 = frames.iter().map(|f| f.data.len() as u64).sum();
    let audio_payload_len: u64 = if has_audio {
        audio_frames.iter().map(|a| a.len() as u64).sum()
    } else {
        0
    };
    let mdat_payload_len = video_payload_len + audio_payload_len;
    let mdat_hdr_len: u64 = if mdat_payload_len + 8 > u32::MAX as u64 {
        16
    } else {
        8
    };
    let mdat_data_start: u64 = (tpl.ftyp_box.len() as u64) + mdat_hdr_len;

    // Track exact offset & size of every recovered video frame inside `mdat`
    let mut sample_offsets: Vec<u64> = Vec::with_capacity(frames.len());
    let mut sample_sizes: Vec<u32> = Vec::with_capacity(frames.len());
    let mut sync_samples: Vec<u32> = Vec::new();
    let mut cursor = mdat_data_start;
    for (idx, fr) in frames.iter().enumerate() {
        sample_offsets.push(cursor);
        sample_sizes.push(fr.data.len() as u32);
        if fr.is_keyframe {
            sync_samples.push((idx + 1) as u32);
        }
        cursor += fr.data.len() as u64;
    }

    let mut audio_offsets: Vec<u64> = Vec::new();
    let mut audio_sizes: Vec<u32> = Vec::new();
    if has_audio {
        audio_offsets.reserve(audio_frames.len());
        audio_sizes.reserve(audio_frames.len());
        for af in audio_frames {
            audio_offsets.push(cursor);
            audio_sizes.push(af.len() as u32);
            cursor += af.len() as u64;
        }
    }

    let media_duration = (frames.len() as u64).saturating_mul(tpl.frame_delta as u64);
    let movie_duration = ((media_duration as u128 * tpl.movie_timescale as u128)
        / tpl.media_timescale.max(1) as u128) as u64;

    // 1. mvhd (version 0)
    let mut mvhd = vec![0u8; 100];
    mvhd[12..16].copy_from_slice(&tpl.movie_timescale.to_be_bytes());
    mvhd[16..20].copy_from_slice(&(movie_duration.min(u32::MAX as u64) as u32).to_be_bytes());
    mvhd[20..24].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
    mvhd[24..26].copy_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    // Identity matrix (3x3)
    mvhd[36..40].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    mvhd[52..56].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    mvhd[68..72].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    let next_track_id: u32 = if has_audio { 3 } else { 2 };
    mvhd[96..100].copy_from_slice(&next_track_id.to_be_bytes());
    let mvhd_box = make_box(b"mvhd", &mvhd);

    // 2. tkhd (version 0, flags = 3: enabled + in_movie)
    let mut tkhd = vec![0u8; 84];
    tkhd[3] = 0x03;
    tkhd[12..16].copy_from_slice(&1u32.to_be_bytes()); // track_id = 1
    tkhd[20..24].copy_from_slice(&(movie_duration.min(u32::MAX as u64) as u32).to_be_bytes());
    tkhd[40..44].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd[56..60].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd[72..76].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    tkhd[76..80].copy_from_slice(&tpl.width_fixed.to_be_bytes());
    tkhd[80..84].copy_from_slice(&tpl.height_fixed.to_be_bytes());
    let tkhd_box = make_box(b"tkhd", &tkhd);

    // 3. mdhd
    let mut mdhd = vec![0u8; 24];
    mdhd[12..16].copy_from_slice(&tpl.media_timescale.to_be_bytes());
    mdhd[16..20].copy_from_slice(&(media_duration.min(u32::MAX as u64) as u32).to_be_bytes());
    mdhd[20..22].copy_from_slice(&0x55C4u16.to_be_bytes()); // language 'und'
    let mdhd_box = make_box(b"mdhd", &mdhd);

    // 4. hdlr (vide)
    let mut hdlr = vec![0u8; 33];
    hdlr[8..12].copy_from_slice(b"vide");
    hdlr[24..33].copy_from_slice(b"VideoHan\0");
    let hdlr_box = make_box(b"hdlr", &hdlr);

    // 5. vmhd + dinf/dref
    let mut vmhd = vec![0u8; 12];
    vmhd[3] = 1;
    let vmhd_box = make_box(b"vmhd", &vmhd);
    let url_box = make_box(b"url ", &[0, 0, 0, 1]);
    let mut dref_pay = vec![0u8; 8];
    dref_pay[4..8].copy_from_slice(&1u32.to_be_bytes());
    dref_pay.extend_from_slice(&url_box);
    let dinf_box = make_box(b"dinf", &make_box(b"dref", &dref_pay));

    // 6. stts (time-to-sample)
    let mut stts = Vec::with_capacity(16);
    stts.extend_from_slice(&0u32.to_be_bytes());
    stts.extend_from_slice(&1u32.to_be_bytes());
    stts.extend_from_slice(&(frames.len() as u32).to_be_bytes());
    stts.extend_from_slice(&tpl.frame_delta.to_be_bytes());
    let stts_box = make_box(b"stts", &stts);

    // 7. stss (sync/keyframe table)
    let stss_box = if !sync_samples.is_empty() {
        let mut stss = Vec::with_capacity(8 + sync_samples.len() * 4);
        stss.extend_from_slice(&0u32.to_be_bytes());
        stss.extend_from_slice(&(sync_samples.len() as u32).to_be_bytes());
        for s in &sync_samples {
            stss.extend_from_slice(&s.to_be_bytes());
        }
        Some(make_box(b"stss", &stss))
    } else {
        None
    };

    // 8. stsc (1 sample per chunk -> maps 1:1 with stco/co64)
    let mut stsc = Vec::with_capacity(20);
    stsc.extend_from_slice(&0u32.to_be_bytes());
    stsc.extend_from_slice(&1u32.to_be_bytes());
    stsc.extend_from_slice(&1u32.to_be_bytes()); // first_chunk = 1
    stsc.extend_from_slice(&1u32.to_be_bytes()); // samples_per_chunk = 1
    stsc.extend_from_slice(&1u32.to_be_bytes()); // sample_description_index = 1
    let stsc_box = make_box(b"stsc", &stsc);

    // 9. stsz (exact byte size per frame)
    let mut stsz = Vec::with_capacity(12 + sample_sizes.len() * 4);
    stsz.extend_from_slice(&0u32.to_be_bytes());
    stsz.extend_from_slice(&0u32.to_be_bytes()); // variable sizes
    stsz.extend_from_slice(&(sample_sizes.len() as u32).to_be_bytes());
    for sz in &sample_sizes {
        stsz.extend_from_slice(&sz.to_be_bytes());
    }
    let stsz_box = make_box(b"stsz", &stsz);

    // 10. stco or co64 (exact byte offset of every frame inside mdat)
    let needs_64 = sample_offsets.last().copied().unwrap_or(0) > u32::MAX as u64;
    let chunk_off_box = if needs_64 {
        let mut co64 = Vec::with_capacity(8 + sample_offsets.len() * 8);
        co64.extend_from_slice(&0u32.to_be_bytes());
        co64.extend_from_slice(&(sample_offsets.len() as u32).to_be_bytes());
        for off in &sample_offsets {
            co64.extend_from_slice(&off.to_be_bytes());
        }
        make_box(b"co64", &co64)
    } else {
        let mut stco = Vec::with_capacity(8 + sample_offsets.len() * 4);
        stco.extend_from_slice(&0u32.to_be_bytes());
        stco.extend_from_slice(&(sample_offsets.len() as u32).to_be_bytes());
        for off in &sample_offsets {
            stco.extend_from_slice(&(*off as u32).to_be_bytes());
        }
        make_box(b"stco", &stco)
    };

    let mut stbl_children = Vec::new();
    stbl_children.extend_from_slice(&tpl.stsd_box);
    stbl_children.extend_from_slice(&stts_box);
    if let Some(s) = stss_box {
        stbl_children.extend_from_slice(&s);
    }
    stbl_children.extend_from_slice(&stsc_box);
    stbl_children.extend_from_slice(&stsz_box);
    stbl_children.extend_from_slice(&chunk_off_box);
    let stbl_box = make_box(b"stbl", &stbl_children);

    let minf_box = make_box(b"minf", &[vmhd_box, dinf_box, stbl_box].concat());
    let mdia_box = make_box(b"mdia", &[mdhd_box, hdlr_box, minf_box].concat());
    let trak_box = make_box(b"trak", &[tkhd_box, mdia_box].concat());
    let mut moov_children = Vec::new();
    moov_children.extend_from_slice(&mvhd_box);
    moov_children.extend_from_slice(&trak_box);

    // Optional Audio Track (track_id = 2, AAC `mp4a`)
    if let (Some(ref atpl), true) = (&tpl.audio, has_audio) {
        let audio_media_dur = (audio_frames.len() as u64).saturating_mul(atpl.sample_delta as u64);
        let audio_movie_dur = ((audio_media_dur as u128 * tpl.movie_timescale as u128)
            / atpl.media_timescale.max(1) as u128) as u64;

        let mut atkhd = vec![0u8; 84];
        atkhd[3] = 0x03;
        atkhd[12..16].copy_from_slice(&2u32.to_be_bytes()); // track_id = 2
        atkhd[20..24].copy_from_slice(&(audio_movie_dur.min(u32::MAX as u64) as u32).to_be_bytes());
        atkhd[36..38].copy_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
        atkhd[40..44].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        atkhd[56..60].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        atkhd[72..76].copy_from_slice(&0x4000_0000u32.to_be_bytes());
        let atkhd_box = make_box(b"tkhd", &atkhd);

        let mut amdhd = vec![0u8; 24];
        amdhd[12..16].copy_from_slice(&atpl.media_timescale.to_be_bytes());
        amdhd[16..20].copy_from_slice(&(audio_media_dur.min(u32::MAX as u64) as u32).to_be_bytes());
        amdhd[20..22].copy_from_slice(&0x55C4u16.to_be_bytes());
        let amdhd_box = make_box(b"mdhd", &amdhd);

        let mut ahdlr = vec![0u8; 33];
        ahdlr[8..12].copy_from_slice(b"soun");
        ahdlr[24..33].copy_from_slice(b"SoundHan\0");
        let ahdlr_box = make_box(b"hdlr", &ahdlr);

        let smhd_box = make_box(b"smhd", &[0u8; 8]);
        let aurl_box = make_box(b"url ", &[0, 0, 0, 1]);
        let mut adref_pay = vec![0u8; 8];
        adref_pay[4..8].copy_from_slice(&1u32.to_be_bytes());
        adref_pay.extend_from_slice(&aurl_box);
        let adinf_box = make_box(b"dinf", &make_box(b"dref", &adref_pay));

        let mut astts = Vec::with_capacity(16);
        astts.extend_from_slice(&0u32.to_be_bytes());
        astts.extend_from_slice(&1u32.to_be_bytes());
        astts.extend_from_slice(&(audio_frames.len() as u32).to_be_bytes());
        astts.extend_from_slice(&atpl.sample_delta.to_be_bytes());
        let astts_box = make_box(b"stts", &astts);

        let mut astsc = Vec::with_capacity(20);
        astsc.extend_from_slice(&0u32.to_be_bytes());
        astsc.extend_from_slice(&1u32.to_be_bytes());
        astsc.extend_from_slice(&1u32.to_be_bytes());
        astsc.extend_from_slice(&1u32.to_be_bytes());
        astsc.extend_from_slice(&1u32.to_be_bytes());
        let astsc_box = make_box(b"stsc", &astsc);

        let mut astsz = Vec::with_capacity(12 + audio_sizes.len() * 4);
        astsz.extend_from_slice(&0u32.to_be_bytes());
        astsz.extend_from_slice(&0u32.to_be_bytes());
        astsz.extend_from_slice(&(audio_sizes.len() as u32).to_be_bytes());
        for sz in &audio_sizes {
            astsz.extend_from_slice(&sz.to_be_bytes());
        }
        let astsz_box = make_box(b"stsz", &astsz);

        let a_needs_64 = audio_offsets.last().copied().unwrap_or(0) > u32::MAX as u64;
        let achunk_box = if a_needs_64 {
            let mut co64 = Vec::with_capacity(8 + audio_offsets.len() * 8);
            co64.extend_from_slice(&0u32.to_be_bytes());
            co64.extend_from_slice(&(audio_offsets.len() as u32).to_be_bytes());
            for off in &audio_offsets {
                co64.extend_from_slice(&off.to_be_bytes());
            }
            make_box(b"co64", &co64)
        } else {
            let mut stco = Vec::with_capacity(8 + audio_offsets.len() * 4);
            stco.extend_from_slice(&0u32.to_be_bytes());
            stco.extend_from_slice(&(audio_offsets.len() as u32).to_be_bytes());
            for off in &audio_offsets {
                stco.extend_from_slice(&(*off as u32).to_be_bytes());
            }
            make_box(b"stco", &stco)
        };

        let astbl_box = make_box(
            b"stbl",
            &[
                atpl.stsd_box.clone(),
                astts_box,
                astsc_box,
                astsz_box,
                achunk_box,
            ]
            .concat(),
        );
        let aminf_box = make_box(b"minf", &[smhd_box, adinf_box, astbl_box].concat());
        let amdia_box = make_box(b"mdia", &[amdhd_box, ahdlr_box, aminf_box].concat());
        let atrak_box = make_box(b"trak", &[atkhd_box, amdia_box].concat());
        moov_children.extend_from_slice(&atrak_box);
    }

    let moov_box = make_box(b"moov", &moov_children);

    // Final assembly: ftyp + mdat (video + optional audio) + moov
    let mut out = Vec::with_capacity(
        tpl.ftyp_box.len() + (mdat_hdr_len + mdat_payload_len) as usize + moov_box.len(),
    );
    out.extend_from_slice(&tpl.ftyp_box);
    if mdat_hdr_len == 16 {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(b"mdat");
        out.extend_from_slice(&(mdat_payload_len + 16).to_be_bytes());
    } else {
        out.extend_from_slice(&((mdat_payload_len + 8) as u32).to_be_bytes());
        out.extend_from_slice(b"mdat");
    }
    for fr in frames {
        out.extend_from_slice(&fr.data);
    }
    if has_audio {
        for af in audio_frames {
            out.extend_from_slice(af);
        }
    }
    out.extend_from_slice(&moov_box);
    out
}

fn make_box(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    out
}

fn make_mdat_box(payload: &[u8]) -> Vec<u8> {
    let total = 8u64 + payload.len() as u64;
    let mut out = Vec::with_capacity(payload.len() + 16);
    if total > u32::MAX as u64 {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(b"mdat");
        out.extend_from_slice(&(16u64 + payload.len() as u64).to_be_bytes());
    } else {
        out.extend_from_slice(&(total as u32).to_be_bytes());
        out.extend_from_slice(b"mdat");
    }
    out.extend_from_slice(payload);
    out
}

fn default_ftyp(ext_lower: &str) -> Vec<u8> {
    if ext_lower == "mov" {
        make_box(b"ftyp", b"qt  \x00\x00\x02\x00qt  ")
    } else {
        make_box(b"ftyp", b"isom\x00\x00\x02\x00isomiso2avc1mp41")
    }
}

fn find_box_tag(data: &[u8], tag: &[u8; 4], start: usize, end: usize) -> Option<usize> {
    let limit = end.min(data.len());
    if start + 8 > limit {
        return None;
    }
    for i in start..=limit - 8 {
        if &data[i + 4..i + 8] == tag {
            let sz = u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
            if tag == b"ftyp" && !(16..=256).contains(&sz) {
                continue;
            }
            if tag == b"mdat" && sz != 0 && sz != 1 && sz < 8 {
                continue;
            }
            return Some(i);
        }
    }
    None
}

fn find_valid_moov_in_slice(data: &[u8]) -> Option<(usize, usize)> {
    if data.len() < 32 {
        return None;
    }
    for i in 0..=data.len() - 16 {
        if &data[i + 4..i + 8] == b"moov" {
            let sz = u32::from_be_bytes(data[i..i + 4].try_into().unwrap()) as usize;
            if sz >= 32 && i + sz <= data.len() {
                let probe = &data[i + 8..(i + sz).min(i + 4096)];
                if probe.windows(4).any(|w| w == b"mvhd" || w == b"trak") {
                    return Some((i, sz));
                }
            }
        }
    }
    None
}

fn find_min_chunk_offset(moov_bytes: &[u8]) -> Option<u64> {
    fn walk(buf: &[u8], min_off: &mut Option<u64>) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            let tag = &buf[pos + 4..pos + 8];
            if sz < 8 || pos + sz > buf.len() {
                break;
            }
            let pay = &buf[pos + 8..pos + sz];
            if tag == b"stco" && pay.len() >= 12 {
                let first = u32::from_be_bytes(pay[8..12].try_into().unwrap()) as u64;
                *min_off = Some(min_off.map(|m| m.min(first)).unwrap_or(first));
            } else if tag == b"co64" && pay.len() >= 16 {
                let first = u64::from_be_bytes(pay[8..16].try_into().unwrap());
                *min_off = Some(min_off.map(|m| m.min(first)).unwrap_or(first));
            } else if matches!(tag, b"trak" | b"mdia" | b"minf" | b"stbl") {
                walk(pay, min_off);
            }
            pos += sz;
        }
    }
    let mut min_off = None;
    if moov_bytes.len() > 8 {
        walk(&moov_bytes[8..], &mut min_off);
    }
    min_off
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn detect_ext_upper(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("VIDEO")
        .to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_corrupted_mp4_missing_moov_using_reference_video() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_vrep_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let ref_path = tmp.join("healthy_ref.mp4");
        let broken_path = tmp.join("broken_no_moov.mp4");
        let fixed_path = tmp.join("repaired.mp4");

        // Build synthetic healthy reference MP4 with H.264 avcC and 2 frames
        let sps = vec![0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40];
        let pps = vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
        let mut annex_seed = Vec::new();
        annex_seed.extend_from_slice(&[0, 0, 0, 1]);
        annex_seed.extend_from_slice(&sps);
        annex_seed.extend_from_slice(&[0, 0, 0, 1]);
        annex_seed.extend_from_slice(&pps);
        let tpl = synthesize_h264_template_from_stream(&annex_seed, "mp4").unwrap();

        // Build 3 valid AVCC length-prefixed H.264 frames (1 IDR keyframe + 2 P-frames)
        let make_avcc_nal = |nal: &[u8]| -> Vec<u8> {
            let mut v = Vec::with_capacity(4 + nal.len());
            v.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            v.extend_from_slice(nal);
            v
        };
        let mut idr = vec![0x65, 0x88, 0x84, 0x21];
        idr.extend_from_slice(&[0xAA; 256]);
        let mut p1 = vec![0x41, 0x9A, 0x22, 0x11];
        p1.extend_from_slice(&[0xBB; 180]);
        let mut p2 = vec![0x41, 0x9A, 0x33, 0x22];
        p2.extend_from_slice(&[0xCC; 160]);

        let frames = vec![
            RecoveredFrame { data: make_avcc_nal(&idr), is_keyframe: true },
            RecoveredFrame { data: make_avcc_nal(&p1), is_keyframe: false },
            RecoveredFrame { data: make_avcc_nal(&p2), is_keyframe: false },
        ];
        let healthy_mp4 = build_repaired_mp4(&tpl, &frames, &[]);
        fs::write(&ref_path, &healthy_mp4).unwrap();

        // Create BROKEN MP4: ftyp + mdat ONLY (camera died before writing `moov`, AND mdat length = 0!)
        let mut broken = Vec::new();
        broken.extend_from_slice(&tpl.ftyp_box);
        broken.extend_from_slice(&0u32.to_be_bytes()); // broken size 0
        broken.extend_from_slice(b"mdat");
        for fr in &frames {
            broken.extend_from_slice(&fr.data);
        }
        fs::write(&broken_path, &broken).unwrap();

        // Repair using healthy reference video
        let report =
            repair_video_file(&broken_path, Some(&ref_path), &fixed_path).expect("Repair failed");
        assert!(report.success);
        assert!(report.verified_after_repair);
        assert_eq!(report.integrity_status, IntegrityStatus::Verified);
        assert_eq!(report.details.video_frames_recovered, Some(3));
        assert_eq!(report.details.keyframes_recovered, Some(1));
        assert!(report.details.used_reference_video);

        // Verify repaired file passes validator and contains rebuilt `moov` + `stss` + `stco`
        let fixed_bytes = fs::read(&fixed_path).unwrap();
        assert!(find_subslice(&fixed_bytes, b"moov").is_some());
        assert!(find_subslice(&fixed_bytes, b"stss").is_some());
        assert!(find_subslice(&fixed_bytes, b"avcC").is_some());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn repairs_avi_with_missing_idx1_and_corrupted_riff_header() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_avi_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let broken_path = tmp.join("broken.avi");
        let fixed_path = tmp.join("fixed.avi");

        let mut avi = Vec::new();
        avi.extend_from_slice(b"RIFF");
        avi.extend_from_slice(&0u32.to_le_bytes()); // corrupted size = 0!
        avi.extend_from_slice(b"AVI ");
        avi.extend_from_slice(b"LIST");
        avi.extend_from_slice(&0u32.to_le_bytes()); // corrupted movi size = 0!
        avi.extend_from_slice(b"movi");
        // Two video chunks (00dc) without idx1
        avi.extend_from_slice(b"00dc");
        avi.extend_from_slice(&128u32.to_le_bytes());
        avi.extend_from_slice(&[0x55; 128]);
        avi.extend_from_slice(b"00dc");
        avi.extend_from_slice(&64u32.to_le_bytes());
        avi.extend_from_slice(&[0x66; 64]);
        fs::write(&broken_path, &avi).unwrap();

        let report = repair_video_file(&broken_path, None, &fixed_path).expect("AVI repair failed");
        assert!(report.success);
        assert_eq!(report.details.video_frames_recovered, Some(2));
        let fixed = fs::read(&fixed_path).unwrap();
        assert!(find_subslice(&fixed, b"idx1").is_some());
        let fixed_riff_sz = u32::from_le_bytes(fixed[4..8].try_into().unwrap()) as usize;
        assert_eq!(fixed_riff_sz, fixed.len() - 8);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn repairs_corrupted_mp4_with_interleaved_aac_audio_using_reference() {
        let tmp = std::env::temp_dir().join(format!("revivedisk_vrep_aac_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let ref_path = tmp.join("healthy_av_ref.mp4");
        let broken_path = tmp.join("broken_av.mp4");
        let fixed_path = tmp.join("repaired_av.mp4");

        // Build synthetic reference MP4 with BOTH H.264 video track AND AAC (`mp4a`) audio track
        let sps = vec![0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40];
        let pps = vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
        let mut annex_seed = Vec::new();
        annex_seed.extend_from_slice(&[0, 0, 0, 1]);
        annex_seed.extend_from_slice(&sps);
        annex_seed.extend_from_slice(&[0, 0, 0, 1]);
        annex_seed.extend_from_slice(&pps);
        let mut tpl = synthesize_h264_template_from_stream(&annex_seed, "mp4").unwrap();

        // Build minimal valid `mp4a` audio stsd box
        let mut mp4a_pay = vec![0u8; 28];
        mp4a_pay[6..8].copy_from_slice(&1u16.to_be_bytes()); // data_ref_idx
        mp4a_pay[16..18].copy_from_slice(&2u16.to_be_bytes()); // 2 channels
        mp4a_pay[18..20].copy_from_slice(&16u16.to_be_bytes()); // 16-bit
        mp4a_pay[24..28].copy_from_slice(&(48000u32 << 16).to_be_bytes()); // 48 kHz
        let esds_box = make_box(b"esds", &[0, 0, 0, 0, 0x03, 0x19, 0, 0, 0]);
        mp4a_pay.extend_from_slice(&esds_box);
        let mp4a_box = make_box(b"mp4a", &mp4a_pay);
        let mut astsd_pay = Vec::new();
        astsd_pay.extend_from_slice(&0u32.to_be_bytes());
        astsd_pay.extend_from_slice(&1u32.to_be_bytes());
        astsd_pay.extend_from_slice(&mp4a_box);
        let astsd_box = make_box(b"stsd", &astsd_pay);

        tpl.audio = Some(ReferenceAudioTemplate {
            media_timescale: 48000,
            sample_delta: 1024,
            stsd_box: astsd_box,
            channels: 2,
            min_sample_size: 16,
            max_sample_size: 1536,
        });

        let make_avcc_nal = |nal: &[u8]| -> Vec<u8> {
            let mut v = Vec::with_capacity(4 + nal.len());
            v.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            v.extend_from_slice(nal);
            v
        };
        let mut idr = vec![0x65, 0x88, 0x84, 0x21];
        idr.extend_from_slice(&[0xAA; 160]);
        let mut p1 = vec![0x41, 0x9A, 0x22, 0x11];
        p1.extend_from_slice(&[0xBB; 120]);

        let frames = vec![
            RecoveredFrame { data: make_avcc_nal(&idr), is_keyframe: true },
            RecoveredFrame { data: make_avcc_nal(&p1), is_keyframe: false },
        ];
        // Synthetic raw AAC-LC stereo packets (start with CPE 0x21)
        let aac1 = vec![0x21u8; 64];
        let aac2 = vec![0x21u8; 72];
        let healthy_av = build_repaired_mp4(&tpl, &frames, &[aac1.clone(), aac2.clone()]);
        fs::write(&ref_path, &healthy_av).unwrap();

        // Broken MP4 with interleaved video & AAC packets inside mdat, no moov
        let mut broken = Vec::new();
        broken.extend_from_slice(&tpl.ftyp_box);
        broken.extend_from_slice(&0u32.to_be_bytes());
        broken.extend_from_slice(b"mdat");
        broken.extend_from_slice(&frames[0].data);
        broken.extend_from_slice(&aac1);
        broken.extend_from_slice(&frames[1].data);
        broken.extend_from_slice(&aac2);
        fs::write(&broken_path, &broken).unwrap();

        let report =
            repair_video_file(&broken_path, Some(&ref_path), &fixed_path).expect("AV repair failed");
        assert!(report.success, "AV repair failed: {}", report.summary);
        assert_eq!(report.details.video_frames_recovered, Some(2));
        assert_eq!(report.details.audio_frames_recovered, Some(2));
        let fixed_bytes = fs::read(&fixed_path).unwrap();
        assert!(find_subslice(&fixed_bytes, b"soun").is_some());
        assert!(find_subslice(&fixed_bytes, b"mp4a").is_some());

        let _ = fs::remove_dir_all(&tmp);
    }
}
