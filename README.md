<p align="center">
  <img src="docs/screenshots/cover-drives.jpg" alt="ReviveDisk — Windows Data Recovery & Repair" width="100%" />
</p>

<h1 align="center">ReviveDisk</h1>

<p align="center">
  Aplikasi <em>data recovery</em>, perbaikan media &amp; dokumen, rekonstruksi RAID, dan pemantauan kesehatan S.M.A.R.T. untuk Windows — gratis, ringan, <strong>strict read-only</strong> pada drive sumber, dan dibangun dari nol dengan <strong>Rust + Tauri v2</strong>.
</p>

---

## Tangkapan Layar

| Pemindaian Ruang Terhapus (Deep Scan) | Pemantau Kesehatan Disk (S.M.A.R.T.) |
| :---: | :---: |
| ![Deep Scan Progress](docs/screenshots/deep-scan-progress.png) | ![Disk Health S.M.A.R.T. Monitor](docs/screenshots/disk-health-smart.jpg) |

---

## Fitur Utama (v1.0.0 beta)

### 1. Pemulihan Data (Data Recovery)
- **Izin Administrator Otomatis (UAC):** Aplikasi menyertakan manifest Windows `requireAdministrator` sehingga langsung meminta elevasi hak akses saat dibuka—tanpa perlu klik kanan *Run as administrator* atau tombol manual.
- **Quick Scan Multi-Filesystem (`recovery-core`):**
  - **NTFS:** Parser BPB, `$MFT` (termasuk terfragmentasi), USA fixup, dekompresi **LZNT1**, analisis `$Bitmap`, serta pemulihan nama & struktur folder asli Recycle Bin (`$I* → $R*`).
  - **FAT32 & exFAT:** Rekonstruksi nama file panjang (LFN / UTF-16) dan evaluasi Allocation Bitmap.
  - **Cross-OS:** Parser **ext2/ext3/ext4** (extent tree + slack direktori), **HFS+/HFSX** (Catalog B-Tree), serta inspektor **APFS** & **ReFS**.
- **Deep Scan & Combined Scan Khusus Ruang Kosong (*Unallocated-Only*):**
  - Membaca peta alokasi (`NTFS $Bitmap`, `FAT32 FAT`, `exFAT Allocation Bitmap`) agar seluruh cluster milik file aktif Windows, `Program Files`, cache browser, dan game **dilewati total** dan tidak lagi di-carve sebagai file terhapus.
  - Mendukung **85+ format tervalidasi struktur** secara multithread (`rayon`): Foto & RAW kamera, Desain/3D/CAD, Video, Audio, Dokumen/Font/Arsip, serta Database.
  - **Smart Metadata Naming:** Secara otomatis membaca EXIF (`JPG/TIFF/RAW`), `/Title` & `/CreationDate` (`PDF`), `docProps/core.xml` (`DOCX/XLSX/PPTX/ODT/EPUB`), atom `moov/mvhd` (`MP4/MOV`), ID3v2/Vorbis (`MP3/FLAC`), dan chunk `tEXt`/`tIME` (`PNG`) untuk memberi nama & tanggal yang bermakna.
- **Advanced Camera Recovery:** Merangkai ulang video kamera MP4/MOV yang terfragmentasi (pairing atom `moov` non-aligned/orphan, melewati cluster JPEG/proxy, re-anchoring `stco`/`co64`).
- **Lost Partition Search, Pause/Resume 0% CPU, & Save/Load Sesi (`.rdscan`).**
- **Virtual Read-Only RAID Reconstructor:** Rekonstruksi non-destruktif untuk **RAID 0, RAID 1, RAID 5** (termasuk Degraded Mode 1 disk hilang via XOR), **RAID 6** (Dual-Parity P+Q `GF(2^8)` hingga 2 disk hilang), **RAID 10**, dan **JBOD/NAS**.

### 2. Alat Perbaikan (Repair Tools)
- **Video Repair:** Perbaikan non-destruktif MP4/MOV/M4V/3GP (rekonstruksi atom `moov` + track audio AAC dari video referensi sehat H.264/H.265 atau SPS/PPS inline) dan AVI (`idx1` rebuild).
- **Audio Repair:** Perbaikan header & resync frame untuk **WAV**, **MP3** (menjaga ID3v2/v1), dan **FLAC** (menjaga Vorbis Comment).
- **Document & Photo Repair:** Perbaikan **PDF** (`xref`/`trailer`/`startxref`/`%%EOF`), **Office OOXML** (`DOCX/XLSX/PPTX/ZIP/EPUB/ODT` + XML Tag Auto-Balancer), **JPEG** (`EOI`), **PNG** (CRC-32 + `IEND`), serta JSON/XML/CSV/TXT.

### 3. Alat Lanjutan & Keamanan
- **S.M.A.R.T. Disk Health Monitor:** Membaca NVMe Health Log Page `0x02`, ATA S.M.A.R.T., dan suhu disk secara real-time dengan skor kesehatan 0–100.
- **BitLocker Support:** Deteksi volume terenkripsi BitLocker (`-FVE-FS-`) dan unlock langsung via 48-digit Recovery Key (validasi checksum modulo-11) atau password.
- **Byte-to-Byte Disk Backup (`.img`):** Klona sektor mentah dengan fallback *retry* & *skip bad sectors*.
- **Recovery Vault:** Penjaga latar belakang ringan (content-addressed gzip + SHA-256) untuk melindungi folder penting bahkan pada SSD dengan TRIM aktif.
- **WinPE Bootable USB Creator:** Pembuatan flashdisk pemulihan bootable ringan berbasis `Winre.wim` bawaan Windows dengan proteksi keras anti-format disk internal.
- **Pratinjau Aman & Verifikasi SHA-256:** Pratinjau langsung (Gambar, RAW, PSD, Office, PDF, Video, Audio, Teks, Hex), pemblokiran otomatis simpan ke drive sumber, serta **6 bahasa** dengan **ikon bendera SVG** (English, Bahasa Indonesia, 한국어, 简体中文, Español, Русский).

---

## Cara Penggunaan Singkat

1. **Unduh & Instal:** Unduh installer `ReviveDisk_1.0.0-beta_x64-setup.exe` dari halaman [Releases](https://github.com/sahrulportfolio-cpu/ReviveDisk/releases), setujui *Terms & Conditions*, dan selesaikan instalasi. Saat dibuka, Windows akan menampilkan prompt UAC — klik **Yes** untuk memberikan akses Administrator otomatis.
2. **Pilih Drive / Lokasi:** Di menu **Drives & Locations**, pilih drive sumber (mis. `C:`, `D:`, `E:`, USB) atau buka file disk image (`.img`, `.vhd`, `.dd`). Kamu juga bisa langsung klik pintasan **Recycle Bin**, **Desktop**, **Documents**, atau **Select Folder**.
3. **Pilih Mode Scan:**
   - **Full Scan (Combined):** Paling direkomendasikan (Quick Scan + Deep Scan khusus ruang kosong tanpa duplikat).
   - **Quick Scan:** Paling cepat, memulihkan nama & struktur folder asli dari metadata file system.
   - **Deep Scan:** Mencari file terhapus di ruang kosong berdasarkan struktur signature + Smart Metadata Naming.
   - **Camera:** Khusus merangkai ulang video kamera MP4/MOV yang terfragmentasi.
4. **Filter, Pratinjau & Pulihkan:** Gunakan kategori, filter tanggal, pencarian, dan **Folder Tree** untuk menemukan file. Klik ikon **mata** untuk pratinjau/putar langsung sebelum memulihkan. Centang file yang diinginkan, klik **Recover**, lalu **simpan ke drive BERBEDA** dari drive sumber.
5. **Perbaiki File Rusak:** Jika video, audio, foto, atau dokumen tidak bisa dibuka, buka menu **Video Repair** atau **Document Repair** (atau klik **Extract & Repair This File** dari jendela pratinjau).

Panduan lengkap per fitur tersedia di [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Keamanan Data
- **Strict Read-Only:** Drive/partisi sumber selalu dibuka hanya dengan `GENERIC_READ` — tidak ada operasi tulis ke sumber.
- **Same-Drive Write Blocker:** Aplikasi secara otomatis memblokir penyimpanan file hasil recovery maupun backup `.img` ke huruf drive yang sama dengan sumber.
- **Verifikasi Integritas:** File yang sudah nol karena TRIM SSD atau rusak strukturnya ditandai dan disembunyikan secara default agar tidak menghasilkan file palsu yang tidak bisa dibuka.

---

## Cara Membangun dari Source

```powershell
# 1. Jalankan seluruh unit & integration test (51/51)
cargo test --workspace

# 2. Jalankan aplikasi desktop (mode pengembangan)
npm install
npm run tauri dev

# 3. Build binary portable (.exe)
npm run build:exe

# 4. Build installer Windows (.exe NSIS & .msi)
npm run build:installer

# 5. Contoh penggunaan CLI
cargo run -p recovery-cli -- drives
cargo run -p recovery-cli -- smart
cargo run -p recovery-cli -- create-sample .\test-fixtures\sample-ntfs.img
cargo run -p recovery-cli -- scan .\test-fixtures\sample-ntfs.img --combined --recover-to .\test-fixtures\recovered
```
