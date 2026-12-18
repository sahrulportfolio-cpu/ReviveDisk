use std::fs::File;
use std::io::Write;
use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::Result;

#[derive(Debug, Serialize)]
pub struct SampleFileManifest {
    pub name: String,
    pub original_path: String,
    pub size: usize,
    pub expected_chance: String,
    pub sha256: String,
}

fn build_mft_record(record_num: u32, flags: u16, attrs: &[Vec<u8>], usn: u16) -> [u8; 1024] {
    let mut rec = [0u8; 1024];
    rec[0..4].copy_from_slice(b"FILE");
    let usa_off: u16 = 48;
    let usa_count: u16 = 3;
    rec[4..6].copy_from_slice(&usa_off.to_le_bytes());
    rec[6..8].copy_from_slice(&usa_count.to_le_bytes());
    let first_attr: u16 = 56;
    rec[0x14..0x16].copy_from_slice(&first_attr.to_le_bytes());
    rec[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
    rec[0x1C..0x20].copy_from_slice(&1024u32.to_le_bytes());
    rec[0x2C..0x30].copy_from_slice(&record_num.to_le_bytes());

    let mut pos = first_attr as usize;
    for a in attrs {
        rec[pos..pos + a.len()].copy_from_slice(a);
        pos += a.len();
    }
    rec[pos..pos + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    pos += 8;
    rec[0x18..0x1C].copy_from_slice(&(pos as u32).to_le_bytes());

    // Stamp USA fixup array
    rec[48..50].copy_from_slice(&usn.to_le_bytes());
    let s1 = [rec[510], rec[511]];
    let s2 = [rec[1022], rec[1023]];
    rec[50..52].copy_from_slice(&s1);
    rec[52..54].copy_from_slice(&s2);
    rec[510..512].copy_from_slice(&usn.to_le_bytes());
    rec[1022..1024].copy_from_slice(&usn.to_le_bytes());
    rec
}

fn make_resident_attr(attr_type: u32, payload: &[u8]) -> Vec<u8> {
    let total = ((24 + payload.len() + 7) / 8) * 8;
    let mut a = vec![0u8; total];
    a[0..4].copy_from_slice(&attr_type.to_le_bytes());
    a[4..8].copy_from_slice(&(total as u32).to_le_bytes());
    a[8] = 0;
    a[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    a[20..22].copy_from_slice(&24u16.to_le_bytes());
    a[24..24 + payload.len()].copy_from_slice(payload);
    a
}

fn make_non_resident_data_attr(runs: &[u8], real_size: u64, alloc_size: u64) -> Vec<u8> {
    let total = ((64 + runs.len() + 7) / 8) * 8;
    let mut a = vec![0u8; total];
    a[0..4].copy_from_slice(&0x80u32.to_le_bytes());
    a[4..8].copy_from_slice(&(total as u32).to_le_bytes());
    a[8] = 1;
    a[32..34].copy_from_slice(&64u16.to_le_bytes());
    a[40..48].copy_from_slice(&alloc_size.to_le_bytes());
    a[48..56].copy_from_slice(&real_size.to_le_bytes());
    a[56..64].copy_from_slice(&real_size.to_le_bytes());
    a[64..64 + runs.len()].copy_from_slice(runs);
    a
}

fn make_std_info(unix_secs: u64) -> Vec<u8> {
    let ft = (unix_secs + 11_644_473_600) * 10_000_000;
    let mut p = vec![0u8; 48];
    p[0..8].copy_from_slice(&ft.to_le_bytes());
    p[8..16].copy_from_slice(&ft.to_le_bytes());
    p[16..24].copy_from_slice(&ft.to_le_bytes());
    p[24..32].copy_from_slice(&ft.to_le_bytes());
    make_resident_attr(0x10, &p)
}

fn make_file_name_payload(parent: u64, name: &str, real_size: u64) -> Vec<u8> {
    let utf16: Vec<u16> = name.encode_utf16().collect();
    let mut p = vec![0u8; 66 + utf16.len() * 2];
    p[0..8].copy_from_slice(&parent.to_le_bytes());
    p[48..56].copy_from_slice(&real_size.to_le_bytes());
    p[64] = utf16.len() as u8;
    p[65] = 1;
    for (i, ch) in utf16.iter().enumerate() {
        p[66 + i * 2..68 + i * 2].copy_from_slice(&ch.to_le_bytes());
    }
    p
}

/// Generates a valid 96x96 24-bit BMP image showing a clean geometric recovery emblem.
fn make_sample_bmp() -> Vec<u8> {
    let w = 96u32;
    let h = 96u32;
    let row_bytes = (w * 3) as usize; // 288 (already multiple of 4)
    let pixel_size = row_bytes * (h as usize);
    let file_size = 54 + pixel_size;
    let mut bmp = vec![0u8; file_size];

    // BITMAPFILEHEADER
    bmp[0..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    bmp[22..26].copy_from_slice(&(h as i32).to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[34..38].copy_from_slice(&(pixel_size as u32).to_le_bytes());

    let c = 48.0f32;
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let (r, g, b) = if dist < 12.0 {
                (20u8, 125u8, 85u8)
            } else if dist > 20.0 && dist < 34.0 {
                (245u8, 248u8, 252u8)
            } else {
                (15u8, 92u8, 192u8)
            };
            let idx = 54 + (y as usize) * row_bytes + (x as usize) * 3;
            bmp[idx] = b;
            bmp[idx + 1] = g;
            bmp[idx + 2] = r;
        }
    }
    bmp
}

/// Writes a valid 1 MiB binary NTFS disk image containing real deleted files (resident,
/// multi-fragment non-resident, BMP image, JSON document, and partially overwritten file)
/// and returns their true SHA-256 hashes for end-to-end verification.
pub fn write_sample_ntfs_image(path: &Path) -> Result<Vec<SampleFileManifest>> {
    let cluster_size = 4096usize;
    let total_clusters = 256usize; // 1 MiB
    let mut img = vec![0u8; cluster_size * total_clusters];

    // Boot sector
    img[3..11].copy_from_slice(b"NTFS    ");
    img[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
    img[0x0D] = 8;
    img[0x28..0x30].copy_from_slice(&((total_clusters * 8 - 1) as u64).to_le_bytes());
    img[0x30..0x38].copy_from_slice(&4u64.to_le_bytes()); // $MFT at LCN 4
    img[0x40] = (-10i8) as u8; // 1024B MFT records
    img[0x1FE] = 0x55;
    img[0x1FF] = 0xAA;
    // Write authentic NTFS Backup Boot Sector in the last sector of the volume
    let boot_copy = img[0..512].to_vec();
    let last_sec = img.len() - 512;
    img[last_sec..].copy_from_slice(&boot_copy);

    let mft_base = 4 * cluster_size;
    // $MFT uses 16 clusters (64 records)
    let mft0 = build_mft_record(
        0,
        0x0001,
        &[
            make_resident_attr(0x30, &make_file_name_payload(5, "$MFT", 64 * 1024)),
            make_non_resident_data_attr(&[0x11, 16, 4, 0x00], 64 * 1024, 64 * 1024),
        ],
        1,
    );
    img[mft_base..mft_base + 1024].copy_from_slice(&mft0);

    let mft5 = build_mft_record(
        5,
        0x0003,
        &[make_resident_attr(0x30, &make_file_name_payload(5, ".", 0))],
        2,
    );
    img[mft_base + 5 * 1024..mft_base + 6 * 1024].copy_from_slice(&mft5);

    // $Bitmap: clusters 0..24 allocated, cluster 121 allocated (to simulate partial overwrite)
    let mut bm = vec![0u8; 32];
    bm[0] = 0xFF;
    bm[1] = 0xFF;
    bm[2] = 0xFF;
    bm[121 / 8] |= 1 << (121 % 8);
    let mft6 = build_mft_record(
        6,
        0x0001,
        &[
            make_resident_attr(0x30, &make_file_name_payload(5, "$Bitmap", 32)),
            make_resident_attr(0x80, &bm),
        ],
        3,
    );
    img[mft_base + 6 * 1024..mft_base + 7 * 1024].copy_from_slice(&mft6);

    // Deleted directory: \Proyek\Dokumen (#24 -> #25)
    let mft24 = build_mft_record(
        24,
        0x0002,
        &[make_resident_attr(0x30, &make_file_name_payload(5, "Proyek", 0))],
        4,
    );
    img[mft_base + 24 * 1024..mft_base + 25 * 1024].copy_from_slice(&mft24);

    let mft25 = build_mft_record(
        25,
        0x0002,
        &[make_resident_attr(0x30, &make_file_name_payload(24, "Dokumen", 0))],
        5,
    );
    img[mft_base + 25 * 1024..mft_base + 26 * 1024].copy_from_slice(&mft25);

    let mut manifests = Vec::new();
    let now_ts = 1_765_900_000u64;

    // 1. Deleted resident text note (#26)
    let note_data = b"Laporan Keuangan Q4\n-------------------\nFile ini sengaja dihapus untuk pengujian ReviveDisk.\nJika teks ini terbaca utuh, parsing NTFS MFT Resident berjalan 100% benar!\n";
    let mft26 = build_mft_record(
        26,
        0x0000,
        &[
            make_std_info(now_ts),
            make_resident_attr(
                0x30,
                &make_file_name_payload(25, "laporan_q4.txt", note_data.len() as u64),
            ),
            make_resident_attr(0x80, note_data),
        ],
        6,
    );
    img[mft_base + 26 * 1024..mft_base + 27 * 1024].copy_from_slice(&mft26);
    manifests.push(SampleFileManifest {
        name: "laporan_q4.txt".into(),
        original_path: r"\Proyek\Dokumen\laporan_q4.txt".into(),
        size: note_data.len(),
        expected_chance: "high".into(),
        sha256: hex::encode(Sha256::digest(note_data)),
    });

    // 2. Deleted non-resident FRAGMENTED BMP image (#27): 4 clusters at LCN 40 + 3 clusters at LCN 60
    let bmp = make_sample_bmp(); // 27,702 bytes = 7 clusters (28,672 allocated)
    let part1 = 4 * cluster_size; // 16,384
    img[40 * cluster_size..40 * cluster_size + part1].copy_from_slice(&bmp[..part1]);
    img[60 * cluster_size..60 * cluster_size + (bmp.len() - part1)].copy_from_slice(&bmp[part1..]);

    // Data runs: (len=4, off=+40) + (len=3, off=+20 -> LCN 60)
    let mft27 = build_mft_record(
        27,
        0x0000,
        &[
            make_std_info(now_ts - 3600),
            make_resident_attr(
                0x30,
                &make_file_name_payload(24, "desain_logo.bmp", bmp.len() as u64),
            ),
            make_non_resident_data_attr(
                &[0x11, 4, 40, 0x11, 3, 20, 0x00],
                bmp.len() as u64,
                7 * cluster_size as u64,
            ),
        ],
        7,
    );
    img[mft_base + 27 * 1024..mft_base + 28 * 1024].copy_from_slice(&mft27);
    manifests.push(SampleFileManifest {
        name: "desain_logo.bmp".into(),
        original_path: r"\Proyek\desain_logo.bmp".into(),
        size: bmp.len(),
        expected_chance: "high".into(),
        sha256: hex::encode(Sha256::digest(&bmp)),
    });

    // 3. Deleted non-resident JSON config (#28) at LCN 90 (2 clusters)
    let mut json_str = String::from("{\n  \"aplikasi\": \"ReviveDisk\",\n  \"items\": [\n");
    for i in 0..180 {
        json_str.push_str(&format!(
            "    {{\"id\": {i}, \"kode\": \"INV-2026-{i:04}\", \"status\": \"terhapus\"}} {}\n",
            if i < 179 { "," } else { "" }
        ));
    }
    json_str.push_str("  ]\n}\n");
    let json_bytes = json_str.as_bytes();
    let json_clusters = ((json_bytes.len() + cluster_size - 1) / cluster_size) as u8;
    img[90 * cluster_size..90 * cluster_size + json_bytes.len()].copy_from_slice(json_bytes);
    let mft28 = build_mft_record(
        28,
        0x0000,
        &[
            make_std_info(now_ts - 7200),
            make_resident_attr(
                0x30,
                &make_file_name_payload(25, "arsip_invoice.json", json_bytes.len() as u64),
            ),
            make_non_resident_data_attr(
                &[0x11, json_clusters, 90, 0x00],
                json_bytes.len() as u64,
                (json_clusters as u64) * (cluster_size as u64),
            ),
        ],
        8,
    );
    img[mft_base + 28 * 1024..mft_base + 29 * 1024].copy_from_slice(&mft28);
    manifests.push(SampleFileManifest {
        name: "arsip_invoice.json".into(),
        original_path: r"\Proyek\Dokumen\arsip_invoice.json".into(),
        size: json_bytes.len(),
        expected_chance: "high".into(),
        sha256: hex::encode(Sha256::digest(json_bytes)),
    });

    // 4. Deleted partially overwritten file (#29) at LCN 120..122 (LCN 121 marked allocated in $Bitmap)
    let partial_data = vec![0x42u8; 6500];
    img[120 * cluster_size..120 * cluster_size + partial_data.len()].copy_from_slice(&partial_data);
    let mft29 = build_mft_record(
        29,
        0x0000,
        &[
            make_std_info(now_ts - 14400),
            make_resident_attr(
                0x30,
                &make_file_name_payload(5, "draft_lama.bin", partial_data.len() as u64),
            ),
            make_non_resident_data_attr(
                &[0x11, 2, 120, 0x00],
                partial_data.len() as u64,
                2 * cluster_size as u64,
            ),
        ],
        9,
    );
    img[mft_base + 29 * 1024..mft_base + 30 * 1024].copy_from_slice(&mft29);
    manifests.push(SampleFileManifest {
        name: "draft_lama.bin".into(),
        original_path: r"\draft_lama.bin".into(),
        size: partial_data.len(),
        expected_chance: "medium".into(),
        sha256: hex::encode(Sha256::digest(&partial_data)),
    });

    // 5. One ACTIVE (non-deleted) file (#30) to verify Deleted vs Active filter
    let active_txt = b"Ini adalah file aktif yang tidak dihapus.";
    let mft30 = build_mft_record(
        30,
        0x0001, // IN_USE!
        &[
            make_std_info(now_ts),
            make_resident_attr(
                0x30,
                &make_file_name_payload(5, "readme_aktif.txt", active_txt.len() as u64),
            ),
            make_resident_attr(0x80, active_txt),
        ],
        10,
    );
    img[mft_base + 30 * 1024..mft_base + 31 * 1024].copy_from_slice(&mft30);

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = File::create(path)?;
    f.write_all(&img)?;
    f.flush()?;

    Ok(manifests)
}
