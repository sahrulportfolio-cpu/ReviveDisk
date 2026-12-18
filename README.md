# ReviveDisk

Aplikasi *data recovery*, perbaikan media/dokumen, dan pemantauan kesehatan disk untuk Windows yang gratis, ringan, **strict read-only** pada drive sumber, dan dibangun dari nol menggunakan **Rust + Tauri v2** (React 19 + TypeScript + Tailwind CSS v4).

## Fitur Utama (v1.0.0)

### Pemulihan Data (Data Recovery)
- **Akses Disk & Deteksi Hardware Windows:** Membaca partisi lokal (`C:`, `D:`, USB), ukuran sektor, status HDD/SSD, deteksi **TRIM**, deteksi & unlock volume terenkripsi **BitLocker** (validasi checksum 48-digit Recovery Key + `manage-bde`), serta membuka disk image (`.img`, `.vhd`, `.dd`, `.raw`) dengan deteksi partisi MBR/GPT otomatis.
- **Quick Scan Multi-Filesystem (`recovery-core`):**
  - **NTFS:** BPB, `$MFT` (termasuk terfragmentasi), USA fixup, dekompresi **LZNT1**, `$Bitmap` health scoring, serta pemulihan nama & path asli Recycle Bin (`$I* -> $R*`).
  - **FAT32 & exFAT:** Rekonstruksi nama file panjang (LFN / UTF-16) dan analisis Allocation Bitmap.
  - **Cross-OS:** Parser **ext2/ext3/ext4** (extent tree + slack direktori), **HFS+/HFSX** (Catalog B-Tree), serta inspektor **APFS** & **ReFS**.
- **Deep Scan (*File Carving* Multithread — 85+ Format):** Pemindaian sektor mentah paralel (`rayon`) tervalidasi struktur untuk Foto & RAW kamera (`CR2/CR3/NEF/ARW/DNG/ORF/RAF/RW2/X3F/HEIC/AVIF/JXL/EXR`), Desain/3D/CAD (`PSD/AI/EPS/SVG/DWG/BLEND/FBX/GLB/3MF/XCF/KRA/SKETCH/INDD`), Video & Audio (`MP4/MOV/MKV/WebM/AVI/FLV/WMV/MXF/MPG/TS/MP3/FLAC/WAV/OGG/OPUS/AIFF/MIDI/FLP`), Dokumen/Font/Arsip (`PDF/DOCX/XLSX/PPTX/ODT/ODS/ODP/EPUB/DJVU/ZIP/RAR/7Z/ZST/XZ/TTF/OTF/WOFF2`), serta Database & Forensik (`SQLite/Parquet/MDB/PST/EVTX/REGF/WASM/PCAP`).
- **Mode Gabungan (Quick + Deep Scan), Lost Partition Search, Pause/Resume 0% CPU, & Save/Load Sesi (`.rdscan`).**
- **Advanced Camera Recovery:** Merangkai ulang video kamera MP4/MOV yang terfragmentasi (pairing orphan `moov`, melewati cluster proxy/JPEG, re-anchoring `stco`/`co64`).
- **Virtual Read-Only RAID Reconstructor:** Rekonstruksi non-destruktif untuk **RAID 0, RAID 1, RAID 5** (termasuk Degraded Mode 1 disk hilang via XOR), **RAID 6** (Dual-Parity P+Q `GF(2^8)` hingga 2 disk hilang), **RAID 10**, dan **JBOD/NAS**.

### Alat Perbaikan (Media & Document Repair)
- **Video Repair:** Perbaikan non-destruktif MP4/MOV/M4V/3GP (rekonstruksi atom `moov` + track audio AAC dari video referensi sehat H.264/H.265) dan AVI (`idx1` rebuild).
- **Audio Repair:** Perbaikan header & resync frame untuk **WAV**, **MP3**, dan **FLAC**.
- **Document & Photo Repair:** Perbaikan **PDF** (`xref`/`trailer`/`%%EOF`), **Office OOXML** (`DOCX/XLSX/PPTX/ZIP/EPUB/ODT` + XML Tag Auto-Balancer), **JPEG** (`EOI`), **PNG** (CRC-32 + `IEND`), serta JSON/XML/CSV/TXT.

### Alat Lanjutan & Keamanan
- **S.M.A.R.T. Disk Health Monitor:** Membaca NVMe Health Log Page `0x02`, ATA S.M.A.R.T., dan suhu disk secara real-time dengan skor kesehatan 0–100.
- **Byte-to-Byte Disk Backup (`.img`):** Klona sektor mentah dengan fallback *retry* & *skip bad sectors*.
- **Recovery Vault:** Penjaga latar belakang ringan (content-addressed gzip + SHA-256) untuk melindungi folder penting bahkan pada SSD dengan TRIM aktif.
- **WinPE Bootable USB Creator:** Pembuatan media pemulihan bootable ringan berbasis `Winre.wim` bawaan Windows dengan proteksi keras anti-format disk internal.
- **Keamanan & Pratinjau:** Strict read-only pada sumber, pemblokiran otomatis simpan ke drive sumber, validasi integritas nyata sebelum recovery, pratinjau langsung (Gambar, RAW, PSD, Office, PDF, Video, Audio, Teks, Hex), verifikasi **SHA-256**, serta dukungan **6 bahasa** (EN, ID, KO, ZH, ES, RU).

## Cara Membangun & Menjalankan

```powershell
# 1. Jalankan seluruh unit & integration test
cargo test --workspace

# 2. Jalankan aplikasi desktop (mode pengembangan)
npm install
npm run tauri dev

# 3. Build binary portable (.exe)
npm run build:exe

# 4. Build installer Windows (.exe NSIS & .msi)
npm run build:installer

# 5. Contoh penggunaan CLI (tanpa perlu Administrator untuk disk image)
cargo run -p recovery-cli -- create-sample .\test-fixtures\sample-ntfs.img
cargo run -p recovery-cli -- scan .\test-fixtures\sample-ntfs.img --recover-to .\test-fixtures\recovered
```

> **Catatan:** Untuk memindai partisi Windows fisik secara langsung (`\\.\C:`, `\\.\D:`, flashdisk), jalankan aplikasi dengan **Run as administrator**. Untuk memindai file `.img` / `.vhd`, mode standar sudah cukup.
