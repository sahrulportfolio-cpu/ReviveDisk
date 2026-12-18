pub mod camera;
pub mod carver;
pub mod control;
pub mod error;
pub mod fs;
pub mod imager;
pub mod io;
pub mod preview;
pub mod raid;
pub mod recover;
pub mod relevance;
pub mod repair;
pub mod sample_ntfs;
pub mod types;
pub mod validator;
pub mod vault;
pub mod winpe;

pub use camera::{scan_camera_recovery, CameraScanSession};
pub use carver::SUPPORTED_CARVE_FORMAT_COUNT;
pub use control::ScanControl;
pub use error::{RecoveryError, Result};
pub use imager::{create_disk_image, ImageProgress, ImageReport};
pub use io::bitlocker::{
    detect_bitlocker_boot_sector, inspect_bitlocker_volume, unlock_bitlocker_volume,
    validate_bitlocker_recovery_key, BitLockerInfo, BitLockerUnlockResult,
};
pub use io::partition::{search_lost_partitions, LostPartition};
pub use io::smart::{list_disk_smart_reports, DiskHealthLevel, DiskSmartReport, SmartAttribute};
pub use io::{
    inspect_disk_image, is_running_as_admin, list_system_volumes, open_folder_in_explorer,
    open_source_reader, relaunch_as_admin,
};
pub use preview::{detect_preview_sidecars, PreviewSidecarStatus};
pub use raid::{
    probe_raid_array, Raid5ParityLayout, RaidConfig, RaidLevel, RaidMemberSpec, RaidProbeResult,
    RaidReader,
};
pub use recover::{ActiveScanSession, SavedScanSession};
pub use relevance::{apply_relevance_and_sort, classify_and_score_entry};
pub use repair::{
    repair_audio_file, repair_document_file, repair_video_file, RepairDetails, RepairReport,
};
pub use sample_ntfs::{write_sample_ntfs_image, SampleFileManifest};
pub use types::*;
pub use validator::verify_entry_integrity;
pub use vault::{
    default_vault_dir, VaultConfig, VaultEntry, VaultManager, VaultRestoreResult, VaultStatus,
};
pub use winpe::{
    build_winpe_bootable_media, inspect_winpe_environment, UsbDiskCandidate, WinPeBuildReport,
    WinPeEnvironment, WinPeProgress,
};

#[cfg(test)]
mod ntfs_integration_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    /// In-memory RawReader backed by a Vec<u8> for deterministic end-to-end NTFS recovery testing.
    struct MemReader(Vec<u8>);
    impl io::RawReader for MemReader {
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
            let off = offset as usize;
            if off >= self.0.len() {
                return Ok(0);
            }
            let n = (self.0.len() - off).min(buf.len());
            buf[..n].copy_from_slice(&self.0[off..off + n]);
            Ok(n)
        }
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn sector_size(&self) -> u32 {
            512
        }
    }

    fn build_mft_record(
        record_num: u32,
        flags: u16,
        attrs: &[Vec<u8>],
        usn: u16,
    ) -> [u8; 1024] {
        let mut rec = [0u8; 1024];
        rec[0..4].copy_from_slice(b"FILE");
        let usa_off: u16 = 48;
        let usa_count: u16 = 3; // USN + 2 sectors (512 * 2 = 1024)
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

        // Write USA fixup array (save real last 2 bytes of each 512B sector, stamp USN)
        rec[48..50].copy_from_slice(&usn.to_le_bytes());
        let s1_orig = [rec[510], rec[511]];
        let s2_orig = [rec[1022], rec[1023]];
        rec[50..52].copy_from_slice(&s1_orig);
        rec[52..54].copy_from_slice(&s2_orig);
        rec[510..512].copy_from_slice(&usn.to_le_bytes());
        rec[1022..1024].copy_from_slice(&usn.to_le_bytes());
        rec
    }

    fn make_resident_attr(attr_type: u32, payload: &[u8]) -> Vec<u8> {
        let total = ((24 + payload.len() + 7) / 8) * 8;
        let mut a = vec![0u8; total];
        a[0..4].copy_from_slice(&attr_type.to_le_bytes());
        a[4..8].copy_from_slice(&(total as u32).to_le_bytes());
        a[8] = 0; // resident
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
        a[8] = 1; // non-resident
        a[32..34].copy_from_slice(&64u16.to_le_bytes());
        a[40..48].copy_from_slice(&alloc_size.to_le_bytes());
        a[48..56].copy_from_slice(&real_size.to_le_bytes());
        a[56..64].copy_from_slice(&real_size.to_le_bytes());
        a[64..64 + runs.len()].copy_from_slice(runs);
        a
    }

    fn make_file_name_payload(parent: u64, name: &str, real_size: u64) -> Vec<u8> {
        let utf16: Vec<u16> = name.encode_utf16().collect();
        let mut p = vec![0u8; 66 + utf16.len() * 2];
        p[0..8].copy_from_slice(&parent.to_le_bytes());
        p[48..56].copy_from_slice(&real_size.to_le_bytes());
        p[64] = utf16.len() as u8;
        p[65] = 1; // Win32 namespace
        for (i, ch) in utf16.iter().enumerate() {
            p[66 + i * 2..68 + i * 2].copy_from_slice(&ch.to_le_bytes());
        }
        p
    }

    #[test]
    fn recovers_deleted_resident_and_fragmented_non_resident_files_bit_for_bit() {
        // Build a synthetic 256 KiB NTFS volume (64 clusters * 4096 bytes)
        let cluster_size = 4096usize;
        let total_clusters = 64usize;
        let mut img = vec![0u8; cluster_size * total_clusters];

        // Boot sector at offset 0
        img[3..11].copy_from_slice(b"NTFS    ");
        img[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
        img[0x0D] = 8; // 8 * 512 = 4096 bytes/cluster
        img[0x28..0x30].copy_from_slice(&((total_clusters * 8) as u64).to_le_bytes());
        img[0x30..0x38].copy_from_slice(&4u64.to_le_bytes()); // $MFT starts at LCN 4
        img[0x40] = (-10i8) as u8; // 1024-byte MFT records
        img[0x1FE] = 0x55;
        img[0x1FF] = 0xAA;

        // $MFT occupies 8 clusters starting at LCN 4 (32 MFT records)
        let mft_base = 4 * cluster_size;
        let mft0 = build_mft_record(
            0,
            0x0001,
            &[
                make_resident_attr(0x30, &make_file_name_payload(5, "$MFT", 32 * 1024)),
                // Run: len=8 clusters, offset=+4 LCN -> header 0x11, 0x08, 0x04, 0x00
                make_non_resident_data_attr(&[0x11, 0x08, 0x04, 0x00], 32 * 1024, 32 * 1024),
            ],
            0x0001,
        );
        img[mft_base..mft_base + 1024].copy_from_slice(&mft0);

        // Record #5: Root directory "."
        let mft5 = build_mft_record(
            5,
            0x0003,
            &[make_resident_attr(0x30, &make_file_name_payload(5, ".", 0))],
            0x0002,
        );
        img[mft_base + 5 * 1024..mft_base + 6 * 1024].copy_from_slice(&mft5);

        // Record #6: $Bitmap (mark clusters 0..12 allocated, clusters 20..40 FREE!)
        let mut bm = vec![0u8; 8];
        bm[0] = 0xFF; // clusters 0..7 allocated
        bm[1] = 0x0F; // clusters 8..11 allocated; 12..63 free
        // Mark cluster 35 allocated to test Medium recovery chance on a partially overwritten file
        bm[35 / 8] |= 1 << (35 % 8);
        let mft6 = build_mft_record(
            6,
            0x0001,
            &[
                make_resident_attr(0x30, &make_file_name_payload(5, "$Bitmap", 8)),
                make_resident_attr(0x80, &bm),
            ],
            0x0003,
        );
        img[mft_base + 6 * 1024..mft_base + 7 * 1024].copy_from_slice(&mft6);

        // Record #24: Deleted directory "DokumenPenting" (flags = 0x0002: directory, NOT in-use!)
        let mft24 = build_mft_record(
            24,
            0x0002,
            &[make_resident_attr(
                0x30,
                &make_file_name_payload(5, "DokumenPenting", 0),
            )],
            0x0004,
        );
        img[mft_base + 24 * 1024..mft_base + 25 * 1024].copy_from_slice(&mft24);

        // Record #25: Deleted RESIDENT small text file inside DokumenPenting
        let secret_note = b"Rahasia: Ini file kecil resident yang terhapus di NTFS!";
        let mft25 = build_mft_record(
            25,
            0x0000, // deleted file!
            &[
                make_resident_attr(
                    0x30,
                    &make_file_name_payload(24, "catatan.txt", secret_note.len() as u64),
                ),
                make_resident_attr(0x80, secret_note),
            ],
            0x0005,
        );
        img[mft_base + 25 * 1024..mft_base + 26 * 1024].copy_from_slice(&mft25);

        // Record #26: Deleted NON-RESIDENT fragmented file (2 clusters at LCN 20 + 1 cluster at LCN 25)
        let mut big_payload = vec![0u8; 9500];
        for (i, b) in big_payload.iter_mut().enumerate() {
            *b = ((i * 37 + 13) & 0xFF) as u8;
        }
        // Write first 8192 bytes to LCN 20..22, remaining 1308 bytes to LCN 25
        img[20 * cluster_size..20 * cluster_size + 8192].copy_from_slice(&big_payload[..8192]);
        img[25 * cluster_size..25 * cluster_size + (9500 - 8192)]
            .copy_from_slice(&big_payload[8192..]);

        // Runs: (len=2, lcn=+20) -> [0x11, 2, 20]; (len=1, delta=+5 -> lcn 25) -> [0x11, 1, 5]; end [0x00]
        let mft26 = build_mft_record(
            26,
            0x0000, // deleted!
            &[
                make_resident_attr(
                    0x30,
                    &make_file_name_payload(24, "foto_liburan.jpg", big_payload.len() as u64),
                ),
                make_non_resident_data_attr(
                    &[0x11, 2, 20, 0x11, 1, 5, 0x00],
                    big_payload.len() as u64,
                    3 * cluster_size as u64,
                ),
            ],
            0x0006,
        );
        img[mft_base + 26 * 1024..mft_base + 27 * 1024].copy_from_slice(&mft26);

        // Record #27: Deleted partially overwritten file (uses LCN 34 free + LCN 35 allocated)
        let mft27 = build_mft_record(
            27,
            0x0000,
            &[
                make_resident_attr(0x30, &make_file_name_payload(5, "sebagian.pdf", 6000)),
                make_non_resident_data_attr(&[0x11, 2, 34, 0x00], 6000, 8192),
            ],
            0x0007,
        );
        img[mft_base + 27 * 1024..mft_base + 28 * 1024].copy_from_slice(&mft27);

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(img));
        let control = ScanControl::new();
        let session = fs::ntfs::scan_ntfs(&reader, &control, |_| {}).expect("NTFS scan failed");

        assert_eq!(session.deleted_count, 3);

        // Verify resident deleted file
        let note_entry = session
            .entries
            .iter()
            .find(|e| e.public.name == "catatan.txt")
            .expect("catatan.txt not found");
        assert!(note_entry.public.is_deleted);
        assert_eq!(note_entry.public.full_path, r"\DokumenPenting\catatan.txt");
        assert_eq!(note_entry.public.recovery_chance, RecoveryChance::High);

        let mut recovered_note = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), note_entry.public.id, &mut recovered_note)
            .unwrap();
        assert_eq!(recovered_note, secret_note);

        // Verify fragmented non-resident deleted file SHA-256 bit-for-bit match!
        let jpg_entry = session
            .entries
            .iter()
            .find(|e| e.public.name == "foto_liburan.jpg")
            .expect("foto_liburan.jpg not found");
        assert!(jpg_entry.public.is_deleted);
        assert_eq!(jpg_entry.public.full_path, r"\DokumenPenting\foto_liburan.jpg");
        assert_eq!(jpg_entry.public.recovery_chance, RecoveryChance::High);
        assert_eq!(jpg_entry.public.overwritten_clusters, 0);
        assert_eq!(jpg_entry.public.total_clusters, 3);

        let mut recovered_big = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), jpg_entry.public.id, &mut recovered_big)
            .unwrap();
        let expected_hash = hex::encode(Sha256::digest(&big_payload));
        let actual_hash = hex::encode(Sha256::digest(&recovered_big));
        assert_eq!(actual_hash, expected_hash);

        // Verify partially overwritten file is accurately flagged as Medium chance
        let partial = session
            .entries
            .iter()
            .find(|e| e.public.name == "sebagian.pdf")
            .expect("sebagian.pdf not found");
        assert_eq!(partial.public.recovery_chance, RecoveryChance::Medium);
        assert_eq!(partial.public.overwritten_clusters, 1);
        assert_eq!(partial.public.total_clusters, 2);
    }

    #[test]
    fn deep_scan_carves_png_and_pdf_from_raw_wiped_disk_exact_sha256() {
        // Construct a raw disk with NO boot sector and NO filesystem (simulates Quick Format / RAW)
        let mut disk = vec![0x00u8; 256 * 1024];

        // 1. Minimal valid PNG at sector 10 (offset 5120)
        let mut png = Vec::new();
        png.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        // IHDR chunk (len=13)
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&[0u8; 13]);
        png.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        // IDAT chunk (len=24)
        png.extend_from_slice(&24u32.to_be_bytes());
        png.extend_from_slice(b"IDAT");
        png.extend_from_slice(&(0u8..24u8).collect::<Vec<_>>());
        png.extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        // IEND chunk (len=0)
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
        disk[5120..5120 + png.len()].copy_from_slice(&png);

        // 2. Minimal valid PDF at sector 40 (offset 20480)
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<<>>\n%%EOF\n";
        disk[20480..20480 + pdf.len()].copy_from_slice(pdf);

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(disk));
        let control = ScanControl::new();
        let carved = carver::scan_deep_carve(&reader, &control, |_| {}).expect("Deep scan failed");

        assert_eq!(carved.entries.len(), 2);

        let png_hit = carved
            .entries
            .iter()
            .find(|e| e.public.extension == "png")
            .expect("Carved PNG missing");
        let mut out_png = Vec::new();
        carved
            .stream_entry_to_writer(reader.as_ref(), png_hit.public.id, &mut out_png)
            .unwrap();
        assert_eq!(out_png, png);

        let pdf_hit = carved
            .entries
            .iter()
            .find(|e| e.public.extension == "pdf")
            .expect("Carved PDF missing");
        let mut out_pdf = Vec::new();
        carved
            .stream_entry_to_writer(reader.as_ref(), pdf_hit.public.id, &mut out_pdf)
            .unwrap();
        assert_eq!(out_pdf, pdf);
    }

    #[test]
    fn fat32_recovers_deleted_file_with_lfn_and_exact_sha256() {
        // Synthetic 512 KiB FAT32 volume: 512B sectors, 8 sectors/cluster (4096B clusters)
        let bps = 512usize;
        let spc = 8usize;
        let csize = bps * spc; // 4096
        let reserved = 32usize;
        let fat_sectors = 16usize;
        let num_fats = 2usize;
        let data_start = (reserved + num_fats * fat_sectors) * bps; // 64 * 512 = 32768
        let mut img = vec![0u8; 512 * 1024];

        // FAT32 BPB
        img[0x0B..0x0D].copy_from_slice(&(bps as u16).to_le_bytes());
        img[0x0D] = spc as u8;
        img[0x0E..0x10].copy_from_slice(&(reserved as u16).to_le_bytes());
        img[0x10] = num_fats as u8;
        let total_sectors = (img.len() / bps) as u32;
        img[0x20..0x24].copy_from_slice(&total_sectors.to_le_bytes());
        img[0x24..0x28].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
        img[0x2C..0x30].copy_from_slice(&2u32.to_le_bytes()); // root_cluster = 2
        img[0x52..0x5A].copy_from_slice(b"FAT32   ");
        img[510] = 0x55;
        img[511] = 0xAA;

        // FAT table at reserved * bps: mark cluster 2 (root) as EOC (0x0FFFFFFF); clusters 5..7 stay 0 (FREE!)
        let fat_off = reserved * bps;
        img[fat_off..fat_off + 4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
        img[fat_off + 4..fat_off + 8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        img[fat_off + 8..fat_off + 12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());

        // Write deleted file payload (6000 bytes = 2 clusters at cluster 5 & 6)
        let payload: Vec<u8> = (0..6000).map(|i| ((i * 29 + 7) & 0xFF) as u8).collect();
        let c5_off = data_start + (5 - 2) * csize;
        img[c5_off..c5_off + payload.len()].copy_from_slice(&payload);

        // Root directory at cluster 2 (data_start):
        // Short name (11 bytes): compute checksum BEFORE deletion (like real Windows!),
        // then overwrite byte 0 with 0xE5 to simulate real FAT32 deletion.
        let mut sfn = [b' '; 11];
        sfn.copy_from_slice(b"FOTO~1  JPG");
        let mut checksum = 0u8;
        for &b in &sfn {
            checksum = checksum.rotate_right(1).wrapping_add(b);
        }
        sfn[0] = 0xE5; // deleted!

        // LFN entry for "foto_usb.jpg" (12 chars, fits in 1 LFN entry, marked 0xE5 deleted!)
        let lfn_name: Vec<u16> = "foto_usb.jpg".encode_utf16().collect();
        let mut lfn = [0xFFu8; 32];
        lfn[0] = 0xE5; // deleted LFN marker
        lfn[11] = 0x0F; // LFN attribute
        lfn[12] = 0;
        lfn[13] = checksum;
        lfn[26] = 0;
        lfn[27] = 0;
        let char_offsets = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
        for (i, &pos) in char_offsets.iter().enumerate() {
            let val = if i < lfn_name.len() {
                lfn_name[i]
            } else if i == lfn_name.len() {
                0x0000
            } else {
                0xFFFF
            };
            lfn[pos..pos + 2].copy_from_slice(&val.to_le_bytes());
        }

        // 8.3 entry right after LFN
        let mut dir_entry = [0u8; 32];
        dir_entry[0..11].copy_from_slice(&sfn);
        dir_entry[11] = 0x20; // archive
        dir_entry[26..28].copy_from_slice(&5u16.to_le_bytes()); // first_cluster = 5
        dir_entry[28..32].copy_from_slice(&(payload.len() as u32).to_le_bytes());

        img[data_start..data_start + 32].copy_from_slice(&lfn);
        img[data_start + 32..data_start + 64].copy_from_slice(&dir_entry);

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(img));
        let control = ScanControl::new();
        let session = fs::fat32::scan_fat32(&reader, &control, |_| {}).expect("FAT32 scan failed");

        assert_eq!(session.deleted_count, 1);
        let hit = &session.entries[0];
        assert_eq!(hit.public.name, "foto_usb.jpg");
        assert_eq!(hit.public.full_path, r"\foto_usb.jpg");
        assert_eq!(hit.public.recovery_chance, RecoveryChance::High);

        let mut recovered = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), hit.public.id, &mut recovered)
            .unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&recovered)),
            hex::encode(Sha256::digest(&payload))
        );
    }

    #[test]
    fn exfat_recovers_deleted_entry_with_bitmap_health_and_exact_sha256() {
        // Synthetic 512 KiB exFAT volume: 512B sectors, 8 sectors/cluster (4096B clusters)
        let bps = 512usize;
        let csize = 4096usize;
        let fat_offset_sec = 24u32;
        let fat_len_sec = 16u32;
        let heap_offset_sec = 64u32; // byte 32768
        let cluster_count = 100u32;
        let mut img = vec![0u8; 512 * 1024];

        // exFAT boot sector
        img[3..11].copy_from_slice(b"EXFAT   ");
        img[0x50..0x54].copy_from_slice(&fat_offset_sec.to_le_bytes());
        img[0x54..0x58].copy_from_slice(&fat_len_sec.to_le_bytes());
        img[0x58..0x5C].copy_from_slice(&heap_offset_sec.to_le_bytes());
        img[0x5C..0x60].copy_from_slice(&cluster_count.to_le_bytes());
        img[0x60..0x64].copy_from_slice(&3u32.to_le_bytes()); // root dir at cluster 3
        img[0x6C] = 9; // 2^9 = 512 B/sector
        img[0x6D] = 3; // 2^3 = 8 sectors/cluster = 4096 B/cluster
        img[0x6E] = 1; // 1 FAT
        img[510] = 0x55;
        img[511] = 0xAA;

        // FAT: cluster 3 (root) = EOC
        let fat_off = (fat_offset_sec as usize) * bps;
        img[fat_off + 3 * 4..fat_off + 4 * 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());

        let heap_off = (heap_offset_sec as usize) * bps;
        // Cluster 2 = Allocation Bitmap: mark clusters 2 & 3 allocated (bits 0 & 1), clusters 10..12 FREE!
        img[heap_off] = 0b0000_0011;

        // Deleted file data (5000 bytes = 2 clusters at cluster 10 & 11)
        let payload = b"exFAT deleted document content verifying exact UTF-16 recovery!".repeat(80);
        let c10_off = heap_off + (10 - 2) * csize;
        img[c10_off..c10_off + payload.len()].copy_from_slice(&payload);

        // Root directory at cluster 3:
        let root_off = heap_off + (3 - 2) * csize;
        // Entry 0: Allocation Bitmap (0x81) at cluster 2, len 16 bytes
        img[root_off] = 0x81;
        img[root_off + 20..root_off + 24].copy_from_slice(&2u32.to_le_bytes());
        img[root_off + 24..root_off + 32].copy_from_slice(&16u64.to_le_bytes());

        // Entry 1: Deleted File Directory Entry (0x05), secondary_count = 2
        let e1 = root_off + 32;
        img[e1] = 0x05;
        img[e1 + 1] = 2;
        // Entry 2: Deleted Stream Extension (0x40), NoFatChain (0x02), name_len = 13, first_cluster = 10
        let fname = "video_cam.txt";
        let utf16: Vec<u16> = fname.encode_utf16().collect();
        let e2 = root_off + 64;
        img[e2] = 0x40;
        img[e2 + 1] = 0x03; // AllocationPossible | NoFatChain
        img[e2 + 3] = utf16.len() as u8;
        img[e2 + 8..e2 + 16].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        img[e2 + 20..e2 + 24].copy_from_slice(&10u32.to_le_bytes());
        img[e2 + 24..e2 + 32].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        // Entry 3: Deleted File Name Entry (0x41)
        let e3 = root_off + 96;
        img[e3] = 0x41;
        for (i, ch) in utf16.iter().enumerate() {
            img[e3 + 2 + i * 2..e3 + 4 + i * 2].copy_from_slice(&ch.to_le_bytes());
        }

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(img));
        let control = ScanControl::new();
        let session = fs::exfat::scan_exfat(&reader, &control, |_| {}).expect("exFAT scan failed");

        assert_eq!(session.deleted_count, 1);
        let hit = &session.entries[0];
        assert_eq!(hit.public.name, "video_cam.txt");
        assert_eq!(hit.public.recovery_chance, RecoveryChance::High);

        let mut recovered = Vec::new();
        session
            .stream_entry_to_writer(reader.as_ref(), hit.public.id, &mut recovered)
            .unwrap();
        assert_eq!(recovered, payload);
    }

    #[test]
    fn deep_scan_carves_valid_mp4_rtf_ogg_and_rejects_broken_mp4_without_moov() {
        let mut disk = vec![0x00u8; 512 * 1024];

        let make_box = |tag: &[u8; 4], payload: &[u8]| -> Vec<u8> {
            let len = (8 + payload.len()) as u32;
            let mut out = Vec::with_capacity(len as usize);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            out
        };

        // 1. Valid MP4 (ftyp + non-zero mdat + valid moov/mvhd) at offset 4096
        let mut good_mp4 = Vec::new();
        good_mp4.extend_from_slice(&make_box(b"ftyp", b"isom\0\0\x02\0isommp41"));
        good_mp4.extend_from_slice(&make_box(b"mdat", &[0x5A; 2048]));
        let mvhd = make_box(b"mvhd", &[0x11; 64]);
        good_mp4.extend_from_slice(&make_box(b"moov", &mvhd));
        disk[4096..4096 + good_mp4.len()].copy_from_slice(&good_mp4);

        // 2. Broken MP4 (ftyp + mdat ONLY, missing moov!) at offset 32768 -> MUST BE REJECTED!
        let mut bad_mp4 = Vec::new();
        bad_mp4.extend_from_slice(&make_box(b"ftyp", b"isom\0\0\x02\0isommp41"));
        bad_mp4.extend_from_slice(&make_box(b"mdat", &[0x77; 2048]));
        disk[32768..32768 + bad_mp4.len()].copy_from_slice(&bad_mp4);

        // 3. Valid RTF at offset 65536
        let rtf = b"{\\rtf1\\ansi\\deff0 {\\fonttbl {\\f0 Arial;}} Skripsi Bab 1 \\par}";
        disk[65536..65536 + rtf.len()].copy_from_slice(rtf);

        // 4. Valid 2-page OGG stream (BOS page + EOS page) at offset 98304
        let mut ogg = Vec::new();
        // Page 1 (BOS flag 0x02, 1 segment of 16 bytes)
        ogg.extend_from_slice(b"OggS");
        ogg.push(0); // version
        ogg.push(0x02); // BOS
        ogg.extend_from_slice(&[0u8; 20]);
        ogg.push(1); // 1 segment
        ogg.push(16); // segment len 16
        ogg.extend_from_slice(&[0x33; 16]);
        // Page 2 (EOS flag 0x04, 1 segment of 24 bytes)
        ogg.extend_from_slice(b"OggS");
        ogg.push(0);
        ogg.push(0x04); // EOS
        ogg.extend_from_slice(&[0u8; 20]);
        ogg.push(1);
        ogg.push(24);
        ogg.extend_from_slice(&[0x44; 24]);
        disk[98304..98304 + ogg.len()].copy_from_slice(&ogg);

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(disk));
        let control = ScanControl::new();
        let carved = carver::scan_deep_carve(&reader, &control, |_| {}).expect("Deep scan failed");

        // Exactly 3 valid files: good_mp4, rtf, ogg (broken MP4 MUST NOT appear!)
        assert_eq!(carved.entries.len(), 3);

        let mp4_hit = carved
            .entries
            .iter()
            .find(|e| e.public.extension == "mp4")
            .expect("Valid MP4 missing");
        let mut out_mp4 = Vec::new();
        carved
            .stream_entry_to_writer(reader.as_ref(), mp4_hit.public.id, &mut out_mp4)
            .unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&out_mp4)),
            hex::encode(Sha256::digest(&good_mp4))
        );

        let rtf_hit = carved
            .entries
            .iter()
            .find(|e| e.public.extension == "rtf")
            .expect("Valid RTF missing");
        let mut out_rtf = Vec::new();
        carved
            .stream_entry_to_writer(reader.as_ref(), rtf_hit.public.id, &mut out_rtf)
            .unwrap();
        assert_eq!(out_rtf, rtf);

        let ogg_hit = carved
            .entries
            .iter()
            .find(|e| e.public.extension == "ogg")
            .expect("Valid OGG missing");
        let mut out_ogg = Vec::new();
        carved
            .stream_entry_to_writer(reader.as_ref(), ogg_hit.public.id, &mut out_ogg)
            .unwrap();
        assert_eq!(out_ogg, ogg);
    }

    #[test]
    fn lost_partition_search_recovers_deleted_ntfs_via_backup_boot_sector() {
        // Disk image: 512 KiB. Wiped MBR (all zeros at offset 0).
        // Hidden NTFS partition starts at offset 65536 (128 sectors), length = 256 KiB (512 sectors).
        // Primary boot sector at 65536 is WIPED (zeros), ONLY the NTFS Backup Boot Sector at 65536 + 262144 survives!
        let part_start = 65536usize;
        let part_len = 256 * 1024usize;
        let mut disk = vec![0u8; part_start + part_len + 4096];

        // Construct valid NTFS boot sector bytes
        let mut bpb = [0u8; 512];
        bpb[3..11].copy_from_slice(b"NTFS    ");
        bpb[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
        bpb[0x0D] = 8; // 4096B clusters
        bpb[0x28..0x30].copy_from_slice(&((part_len / 512) as u64).to_le_bytes());
        bpb[0x30..0x38].copy_from_slice(&4u64.to_le_bytes()); // $MFT at LCN 4
        bpb[0x40] = (-10i8) as u8;
        bpb[510] = 0x55;
        bpb[511] = 0xAA;

        // Place ONLY the backup boot sector at end of partition (leave primary boot sector wiped!)
        disk[part_start + part_len..part_start + part_len + 512].copy_from_slice(&bpb);
        // Place valid "FILE" signature at $MFT start inside the lost partition
        disk[part_start + 4 * 4096..part_start + 4 * 4096 + 4].copy_from_slice(b"FILE");

        let reader = MemReader(disk);
        let control = ScanControl::new();
        let found = io::partition::search_lost_partitions(&reader, &control, |_| {})
            .expect("Lost partition search failed");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].fs_type, "NTFS");
        assert_eq!(found[0].offset_bytes, part_start as u64);
        assert!(found[0].via_backup_boot);
        assert!(!found[0].is_listed_in_table);
        assert!(found[0].mft_verified);
    }

    #[test]
    fn combined_scan_deduplicates_and_save_load_rdscan_preserves_exact_sha256() {
        let tmp_dir = std::env::temp_dir().join(format!("revivedisk_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let img_path = tmp_dir.join("sample.img");
        let rdscan_path = tmp_dir.join("session.rdscan");
        let out_dir = tmp_dir.join("recovered");

        let manifests = write_sample_ntfs_image(&img_path).unwrap();
        let vol = inspect_disk_image(&img_path).unwrap();
        let control = ScanControl::new();

        // 1. Run Combined Scan (Quick + Deep with deduplication)
        let (session, summary) = ActiveScanSession::scan_source(
            vol.id.clone(),
            vol.device_path.clone(),
            None,
            true,
            ScanMode::Combined,
            None,
            &control,
            |_| {},
        )
        .expect("Combined scan failed");

        // desain_logo.bmp is in Quick Scan -> Deep Scan MUST NOT duplicate it!
        let bmp_hits: Vec<_> = summary
            .entries
            .iter()
            .filter(|e| e.extension == "bmp" && e.is_deleted)
            .collect();
        assert_eq!(bmp_hits.len(), 1, "BMP should be deduplicated across Quick + Deep Scan");
        assert_eq!(bmp_hits[0].integrity, IntegrityStatus::Verified);

        // 2. Save session to `.rdscan` and reload it fresh!
        session
            .save_to_file(&summary, &vol, &rdscan_path)
            .expect("Save .rdscan failed");
        let (reloaded_session, reloaded_summary, reloaded_vol) =
            ActiveScanSession::load_from_file(&rdscan_path).expect("Load .rdscan failed");
        assert_eq!(reloaded_vol.id, vol.id);
        assert_eq!(reloaded_summary.entries.len(), summary.entries.len());

        // 3. Recover verified BMP from reloaded session & confirm exact SHA-256!
        let bmp_id = reloaded_summary
            .entries
            .iter()
            .find(|e| e.name == "desain_logo.bmp")
            .unwrap()
            .id;
        let report = reloaded_session
            .recover_entries(&[bmp_id], &out_dir, true, true)
            .expect("Recovery from reloaded .rdscan failed");
        assert_eq!(report.recovered_count, 1);
        assert_eq!(report.skipped_corrupt_count, 0);

        let expected_bmp_sha = manifests
            .iter()
            .find(|m| m.name == "desain_logo.bmp")
            .unwrap()
            .sha256
            .clone();
        assert_eq!(report.files[0].sha256, expected_bmp_sha);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn active_session_detects_bitlocker_and_lost_partition_finds_ext4_and_hfsplus() {
        let tmp_dir = std::env::temp_dir().join(format!("revivedisk_fs_ext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // 1. BitLocker encrypted disk image must be detected & safely explained on scan
        let bl_path = tmp_dir.join("bitlocker_locked.img");
        let mut bl_img = vec![0u8; 128 * 1024];
        bl_img[3..11].copy_from_slice(b"-FVE-FS-");
        bl_img[0xB0..0xB8].copy_from_slice(&0x10000u64.to_le_bytes());
        bl_img[0x10000..0x10008].copy_from_slice(b"-FVE-FS-");
        bl_img[0x1000A..0x1000C].copy_from_slice(&2u16.to_le_bytes());
        std::fs::write(&bl_path, &bl_img).unwrap();

        let vol = inspect_disk_image(&bl_path).unwrap();
        assert!(vol.is_bitlocker);
        assert_eq!(vol.file_system, "BitLocker");

        let control = ScanControl::new();
        let scan_err = ActiveScanSession::scan_source(
            vol.id.clone(),
            vol.device_path.clone(),
            None,
            true,
            ScanMode::Quick,
            None,
            &control,
            |_| {},
        );
        assert!(scan_err.is_err());

        // 2. Lost Partition Search detects unindexed ext4 AND HFS+ partitions on a wiped raw disk
        let mut raw_disk = vec![0u8; 512 * 1024];
        // Hidden ext4 partition at offset 65536 (superblock at +1024)
        let ext_sb = 65536 + 1024;
        raw_disk[ext_sb + 0x00..ext_sb + 0x04].copy_from_slice(&128u32.to_le_bytes());
        raw_disk[ext_sb + 0x04..ext_sb + 0x08].copy_from_slice(&32u32.to_le_bytes());
        raw_disk[ext_sb + 0x18..ext_sb + 0x1C].copy_from_slice(&2u32.to_le_bytes()); // 4096 B
        raw_disk[ext_sb + 0x20..ext_sb + 0x24].copy_from_slice(&32u32.to_le_bytes());
        raw_disk[ext_sb + 0x28..ext_sb + 0x2C].copy_from_slice(&128u32.to_le_bytes());
        raw_disk[ext_sb + 0x38..ext_sb + 0x3A].copy_from_slice(&0xEF53u16.to_le_bytes());

        // Hidden HFS+ partition at offset 262144 (volume header at +1024)
        let hfs_vh = 262144 + 1024;
        raw_disk[hfs_vh..hfs_vh + 2].copy_from_slice(b"H+");
        raw_disk[hfs_vh + 2..hfs_vh + 4].copy_from_slice(&4u16.to_be_bytes());
        raw_disk[hfs_vh + 40..hfs_vh + 44].copy_from_slice(&4096u32.to_be_bytes());
        raw_disk[hfs_vh + 44..hfs_vh + 48].copy_from_slice(&32u32.to_be_bytes());

        let found = io::partition::search_lost_partitions(&MemReader(raw_disk), &control, |_| {})
            .expect("Lost partition search failed");
        assert!(found.iter().any(|p| p.fs_type == "ext4" && p.offset_bytes == 65536));
        assert!(found.iter().any(|p| p.fs_type == "HFS+" && p.offset_bytes == 262144));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn extract_and_repair_entry_repairs_corrupted_pdf_from_active_scan_session() {
        let tmp_dir = std::env::temp_dir().join(format!("revivedisk_rep_sess_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // Build synthetic NTFS image containing a deleted TRUNCATED PDF (missing %%EOF & xref)
        let cluster_size = 4096usize;
        let mut img = vec![0u8; 64 * cluster_size];
        img[3..11].copy_from_slice(b"NTFS    ");
        img[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
        img[0x0D] = 8;
        img[0x28..0x30].copy_from_slice(&(64u64 * 8).to_le_bytes());
        img[0x30..0x38].copy_from_slice(&4u64.to_le_bytes());
        img[0x40] = (-10i8) as u8;
        img[0x1FE] = 0x55;
        img[0x1FF] = 0xAA;

        let mft_base = 4 * cluster_size;
        let mft0 = build_mft_record(
            0,
            0x0001,
            &[
                make_resident_attr(0x30, &make_file_name_payload(5, "$MFT", 32 * 1024)),
                make_non_resident_data_attr(&[0x11, 0x08, 0x04, 0x00], 32 * 1024, 32 * 1024),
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

        let broken_pdf = b"%PDF-1.6\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Count 0 /Kids [] >>\nendobj\n";
        let mft24 = build_mft_record(
            24,
            0x0000, // deleted
            &[
                make_resident_attr(
                    0x30,
                    &make_file_name_payload(5, "kontrak_rusak.pdf", broken_pdf.len() as u64),
                ),
                make_resident_attr(0x80, broken_pdf),
            ],
            3,
        );
        img[mft_base + 24 * 1024..mft_base + 25 * 1024].copy_from_slice(&mft24);

        let img_path = tmp_dir.join("ntfs_broken_pdf.img");
        std::fs::write(&img_path, &img).unwrap();

        let control = ScanControl::new();
        let (session, summary) = ActiveScanSession::scan_source(
            "img:test".into(),
            img_path.display().to_string(),
            None,
            true,
            ScanMode::Quick,
            None,
            &control,
            |_| {},
        )
        .expect("Scan failed");

        let pdf_entry = summary
            .entries
            .iter()
            .find(|e| e.name == "kontrak_rusak.pdf")
            .expect("Deleted PDF not found");
        // Initially flagged as Corrupted because %%EOF is missing!
        assert_eq!(pdf_entry.integrity, IntegrityStatus::Corrupted);

        // One-click extract & repair!
        let fixed_out = tmp_dir.join("kontrak_fixed.pdf");
        let rep = session
            .extract_and_repair_entry(pdf_entry.id, &fixed_out, None)
            .expect("Extract & repair failed");
        assert!(rep.success);
        assert!(rep.verified_after_repair);
        assert_eq!(rep.integrity_status, IntegrityStatus::Verified);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn deep_carving_recovers_extended_design_daw_db_and_wasm_formats_bit_for_bit() {
        let mut disk = vec![0u8; 64 * 1024];

        // 1. glTF 2.0 Binary (.glb) at sector 2 (offset 1024)
        let json_chunk = b"{\"asset\":{\"version\":\"2\"}}  "; // 28 bytes (4-byte aligned)
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes()); // version 2
        glb.extend_from_slice(&((12 + 8 + json_chunk.len()) as u32).to_le_bytes());
        glb.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(json_chunk);
        disk[1024..1024 + glb.len()].copy_from_slice(&glb);

        // 2. FL Studio Project (.flp) at sector 6 (offset 3072)
        let mut flp = Vec::new();
        flp.extend_from_slice(b"FLhd");
        flp.extend_from_slice(&6u32.to_le_bytes());
        flp.extend_from_slice(&[0x00, 0x00, 0x05, 0x00, 0x60, 0x00]); // format/channels/ppq
        flp.extend_from_slice(b"FLdt");
        let fl_payload = b"REVIVEDISK_DAW_PROJECT_PAYLOAD_123456";
        flp.extend_from_slice(&(fl_payload.len() as u32).to_le_bytes());
        flp.extend_from_slice(fl_payload);
        disk[3072..3072 + flp.len()].copy_from_slice(&flp);

        // 3. Apache Parquet (.parquet) at sector 10 (offset 5120)
        let mut parquet = Vec::new();
        parquet.extend_from_slice(b"PAR1");
        parquet.extend_from_slice(b"ROW_GROUP_COLUMN_DATA_XYZ");
        let footer = b"PARQUET_METADATA_FOOTER";
        parquet.extend_from_slice(footer);
        parquet.extend_from_slice(&(footer.len() as u32).to_le_bytes());
        parquet.extend_from_slice(b"PAR1");
        disk[5120..5120 + parquet.len()].copy_from_slice(&parquet);

        // 4. WebAssembly (.wasm) at sector 14 (offset 7168)
        let wasm: Vec<u8> = vec![
            0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00, // magic + v1
            0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // Type section (len 4)
            0x03, 0x02, 0x01, 0x00, // Function section (len 2)
        ];
        disk[7168..7168 + wasm.len()].copy_from_slice(&wasm);

        let reader: Arc<dyn io::RawReader> = Arc::new(MemReader(disk));
        let control = ScanControl::new();
        let session = carver::scan_deep_carve(&reader, &control, |_| {}).unwrap();

        let expected: Vec<(&str, &[u8])> = vec![
            ("glb", &glb),
            ("flp", &flp),
            ("parquet", &parquet),
            ("wasm", &wasm),
        ];

        for (ext, orig_bytes) in expected {
            let entry = session
                .entries
                .iter()
                .find(|e| e.public.extension == ext)
                .unwrap_or_else(|| panic!("Expected carved .{ext} entry"));
            let mut extracted = Vec::new();
            session
                .stream_entry_to_writer(reader.as_ref(), entry.public.id, &mut extracted)
                .unwrap();
            assert_eq!(
                hex::encode(Sha256::digest(&extracted)),
                hex::encode(Sha256::digest(orig_bytes)),
                "SHA-256 mismatch for carved .{ext}"
            );
        }
    }

    #[test]
    fn deep_scan_skips_live_allocated_ntfs_clusters_and_recovers_smart_named_deleted_files() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "revivedisk_unalloc_deep_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let img_path = tmp_dir.join("ntfs_unalloc.img");
        let _ = sample_ntfs::write_sample_ntfs_image(&img_path).unwrap();
        let mut disk = std::fs::read(&img_path).unwrap();

        // Cluster 121 is marked ALLOCATED (=1) in sample_ntfs $Bitmap (simulating a live Windows OS file!).
        // Place a valid PDF inside allocated cluster 121 -> Deep Scan MUST SKIP it!
        let live_pdf = b"%PDF-1.7\n1 0 obj\n<< /Title (Windows Active System Manual) >>\nendobj\n%%EOF\n";
        let alloc_off = 121 * 4096;
        disk[alloc_off..alloc_off + live_pdf.len()].copy_from_slice(live_pdf);

        // Cluster 200 is FREE/UNALLOCATED (=0) in sample_ntfs $Bitmap (and has NO MFT entry!).
        // Place a deleted user PDF with /Title + /CreationDate -> Deep Scan MUST recover it with smart name + date + exact SHA-256!
        let deleted_pdf = b"%PDF-1.7\n1 0 obj\n<< /Title (Proposal Bisnis 2026) /CreationDate (D:20260318114500+07'00') >>\nendobj\n%%EOF\n";
        let free_off = 200 * 4096;
        disk[free_off..free_off + deleted_pdf.len()].copy_from_slice(deleted_pdf);

        std::fs::write(&img_path, &disk).unwrap();

        let control = ScanControl::new();
        let (session, summary) = ActiveScanSession::scan_source(
            "unalloc_test".into(),
            img_path.display().to_string(),
            None,
            true,
            ScanMode::Deep,
            None,
            &control,
            |_| {},
        )
        .expect("Unallocated Deep Scan failed");

        assert!(
            !summary
                .entries
                .iter()
                .any(|e| e.name.contains("Windows Active System Manual")),
            "Deep Scan MUST NOT carve files residing in live allocated NTFS clusters!"
        );

        let recovered_pdf = summary
            .entries
            .iter()
            .find(|e| e.name == "Proposal Bisnis 2026.pdf")
            .expect("Expected smart-named deleted PDF from unallocated cluster");
        assert!(
            recovered_pdf.modified_unix.is_some(),
            "Expected recovered timestamp from PDF /CreationDate"
        );
        assert!(!recovered_pdf.is_system_noise);

        let out_dir = tmp_dir.join("out");
        let rep = session
            .recover_entries(&[recovered_pdf.id], &out_dir, false, true)
            .expect("Recovery failed");
        assert_eq!(rep.recovered_count, 1);
        assert_eq!(rep.files[0].sha256, hex::encode(Sha256::digest(deleted_pdf)));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn recycle_bin_restore_preserves_original_extension_and_folder_structure() {
        // Verify that restored Recycle Bin paths (`\$Recycle.Bin\Video\Liburan_Bali.mp4`)
        // keep the exact `.mp4` extension when recovered with `preserve_structure = true`
        // and are NOT flagged as system noise.
        let mut entry = RecoveredEntry {
            id: 1,
            mft_record: 42,
            name: "Liburan_Bali.mp4".into(),
            full_path: r"\$Recycle.Bin\Video\Liburan_Bali.mp4".into(),
            extension: "mp4".into(),
            category: FileCategory::Videos,
            size: 2_500_000,
            is_deleted: true,
            is_directory: false,
            is_resident: false,
            created_unix: Some(1_760_000_000),
            modified_unix: Some(1_760_000_000),
            recovery_chance: RecoveryChance::High,
            overwritten_clusters: 0,
            total_clusters: 611,
            source_method: "NTFS MFT".into(),
            is_system_noise: false,
            relevance_score: 0,
            integrity: IntegrityStatus::Verified,
            integrity_note: None,
        };
        relevance::classify_and_score_entry(&mut entry);
        assert!(
            !entry.is_system_noise,
            "Restored Recycle Bin personal video must NOT be flagged as noise"
        );
        let rel = io::safety::sanitize_relative_path(&entry.full_path, &entry.name);
        assert_eq!(
            rel.extension().and_then(|s| s.to_str()),
            Some("mp4"),
            "Extension must stay intact when preserving Recycle Bin folder structure"
        );
    }
}
