---
description: Konteks permanen, keputusan arsitektur, aturan keamanan, status progres, dan backlog proyek ReviveDisk. Otomatis aktif di seluruh sesi chat pada workspace ini.
---

# ReviveDisk — Memori Proyek & Aturan Kerja

## 1. Visi & Preferensi Pengguna
- **Bahasa:** Gunakan **Bahasa Indonesia** yang jelas, ringkas, dan jujur secara teknis.
- **Tujuan Akhir:** Membangun **ReviveDisk** — aplikasi *data recovery* Windows gratis buatan sendiri yang **benar-benar mampu memulihkan data terhapus secara nyata** (bukan simulasi), sangat ringan, dan dikerjakan bertahap menuju paritas fitur **Disk Drill Pro**.
- **Keputusan Stack (Disetujui Pengguna):**
  - **Core & Desktop:** **Rust + Tauri v2** (React 19 + TypeScript + Tailwind CSS v4 + Vite 6).
  - **Strategi Engine:** Bangun *recovery engine* sendiri dari nol di `crates/recovery-core` (bukan membungkus CLI pihak ketiga).

## 2. Aturan Keamanan Wajib (Non-Negotiable)
1. **Strict Read-Only:** Drive/partisi sumber selalu dibuka hanya dengan `GENERIC_READ` (`FILE_SHARE_READ | FILE_SHARE_WRITE`). Jangan pernah menambahkan operasi tulis ke handle drive sumber.
2. **Same-Drive Write Blocker:** Pertahankan validasi `validate_destination_safe()` di `crates/recovery-core/src/io/safety.rs` untuk memblokir penyimpanan file hasil *recovery* atau `.img` backup ke huruf drive yang sama dengan sumber.
3. **Pengujian Aman:** Jangan pernah menjalankan tes destruktif pada drive asli (`C:`, `D:`, `E:`). Gunakan unit test in-memory, `sample-ntfs.img`, atau virtual disk uji coba (`scripts/create-test-ntfs.ps1`).
4. **Bukti Nyata (SHA-256):** Setiap fitur *recovery* baru (parser *file system* atau *carver* format baru) wajib memiliki pengujian otomatis yang membuktikan kesamaan **SHA-256 bit-for-bit**.

## 3. Struktur Proyek (`D:\ReviveDisk`)
- `Cargo.toml` — Cargo workspace (`recovery-core`, `recovery-cli`, `src-tauri`) dengan profil release `lto = true`, `strip = true`, `opt-level = "s"`.
- `crates/recovery-core/src/`
  - `control.rs` — `ScanControl` (Cancel + zero-CPU Pause/Resume berbasis `Condvar`).
  - `validator.rs` — Verifikasi integritas & kelayakan putar nyata di disk (`IntegrityStatus`: `Verified | Zeroed | Corrupted | Unchecked`): validasi `ftyp + moov (mvhd/trak) + mdat` non-nol pada MP4/MOV, deteksi SSD TRIM zero-fill, cek trailer JPEG/PNG/PDF/ZIP/Office/MKV/AVI/RAW/Audio.
  - `io/windows.rs` — Win32 `CreateFileW`, sector-aligned `WindowsRawReader`, `is_elevated()`, `relaunch_elevated()` (UAC `ShellExecuteW("runas")`), deteksi SSD/TRIM & BitLocker, `VOLUME_DISK_EXTENTS`.
  - `io/smart.rs` — **S.M.A.R.T. Disk Health Monitor** real-time (NVMe Health Information Log Page `0x02`, ATA S.M.A.R.T. `IOCTL_STORAGE_PREDICT_FAILURE`, Windows Storage Temperature API, skor kesehatan 0–100, rekomendasi backup otomatis).
  - `io/bitlocker.rs` — Deteksi volume terenkripsi Windows **BitLocker (`-FVE-FS-`)** v1/v2, GUID volume, offset metadata FVE, **validasi checksum modulo-11 48-digit Recovery Key**, serta **unlock volume BitLocker** via `manage-bde.exe` (`unlock_bitlocker_volume`).
  - `io/partition.rs` — Deteksi boot sector & superblock (NTFS, FAT32, exFAT, **ext4, HFS+, APFS, ReFS, BitLocker**), MBR & GPT, serta **Lost Partition Search** multithread (`search_lost_partitions`).
  - `io/safety.rs` — Proteksi anti-timpa drive sumber + sanitasi path Windows.
  - `fs/ntfs/` — BPB (`bpb.rs`), signed delta Data Runs (`datarun.rs`), dekompresi **NTFS LZNT1** (`lznt1.rs`), MFT parser + USA 512B fixup + deteksi EFS & extension records (`mft.rs`), `$Bitmap` health (`bitmap.rs`), pemulihan nama asli Recycle Bin (`$I* -> $R*`), validasi kelengkapan cluster-run, dan streaming extractor (`mod.rs`).
  - `fs/fat32.rs` — FAT32 scanner, rekonstruksi LFN pada file terhapus (`0xE5`), evaluasi alokasi FAT, random-access validator read.
  - `fs/exfat.rs` — exFAT scanner (`0x05`/`0x40`/`0x41`), UTF-16 penuh, Allocation Bitmap (`0x81`), random-access validator read.
  - `fs/ext4.rs` — **ext2/ext3/ext4** parser (superblock, BGDT 32/64-bit, extent tree & indirect blocks, pemulihan nama file terhapus dari slack `rec_len` direktori, evaluasi block bitmap).
  - `fs/hfsplus.rs` — **HFS+ / HFSX** parser (Volume Header big-endian, Catalog B-Tree + pemulihan orphan/deleted leaf nodes, nama UTF-16BE, data fork extents).
  - `fs/apfs_refs.rs` — Inspector kontainer **APFS (`NXSB` + deteksi FileVault)** & **ReFS (`ReFS` VBR + `SUPB` superblock)** dengan fallback Deep Recovery tervalidasi.
  - `camera/mod.rs` — **Advanced Camera Recovery** multithread untuk merangkai ulang video kamera MP4/MOV yang terfragmentasi (pairing orphan `moov`, melewati cluster proxy/JPEG yang terselip, re-anchoring `stco`/`co64`).
  - `repair/video.rs` — **Video Repair Engine** non-destruktif untuk MP4/MOV/M4V/3GP (rekonstruksi penuh atom `moov` + **track audio AAC `mp4a`/`esds` interleaved** dari video referensi sehat H.264/H.265 atau SPS/PPS inline, perbaikan ukuran `mdat`, re-anchor `stco`/`co64`) & AVI (rebuild indeks `idx1` + ukuran RIFF/movi).
  - `repair/audio.rs` — **Audio Repair Engine** non-destruktif untuk **WAV** (rebuild header `RIFF/WAVE` & alignment `data`), **MP3** (resync frame MPEG-1/2/2.5 Layer III + pertahankan ID3v2/v1), dan **FLAC** (validasi `STREAMINFO`, flag metadata & alignment frame audio `0xFFF8/F9`).
  - `repair/document.rs` — **Document & Photo Repair Engine** non-destruktif untuk PDF (rebuild `xref` + `trailer` + `startxref` + `%%EOF`), Office OOXML (`DOCX`/`XLSX`/`PPTX`/`ZIP`/`EPUB`/`ODT`: recovery Local File Headers + **XML Tag Auto-Balancer** + rebuild Central Directory & EOCD + ekstrak cuplikan teks), JPEG (`EOI` fix), PNG (perbaikan CRC-32 chunk + `IEND`), serta JSON/XML/CSV/TXT.
  - `carver/mod.rs` & `carver/extended.rs` — Deep Scan *File Carving* multithread (`rayon`) **85+ format tervalidasi** (Foto/RAW kamera, Desain/3D/CAD: `DWG`, `DXF`, `BLEND`, `FBX`, `GLB`, `3MF`, `AI`, `EPS`, `SVG`, `PSD`, `XCF`, `CDR`, `INDD`, `KRA`, `SKETCH`, `EXR`, `JP2`, `JXL`, `QOI`, `AVIF`, `ORF`, `RAF`, `RW2`, `X3F`; Audio/Video Pro: `MP4/MOV/MKV/WebM/AVI/FLV/WMV/WMA/MPG/TS/MXF/AIFF/MIDI/CAF/WV/AU/OPUS/FLP/AEP`; Database & Forensik: `SQLite`, `Parquet`, `MDB/ACCDB`, `DBF`, `PST`, `EVTX`, `REGF`, `WASM`, `DEX`, `PCAP/PCAPNG`, `EXE/DLL`; Dokumen/Font/Arsip: `PDF`, `DOCX/XLSX/PPTX/VSDX`, `ODT/ODS/ODP`, `EPUB`, `DJVU`, `CHM`, `TTF/OTF/WOFF/WOFF2`, `ZIP/RAR/7Z/GZ/BZ2/XZ/ZST/LZ4/CAB/APK/JAR`).
  - `raid/mod.rs` — **Virtual Read-Only RAID Reconstructor** (`RaidReader` untuk **RAID 0, RAID 1, RAID 5** 4 layout parity + **Degraded Mode 1 disk hilang via XOR**, **RAID 6 Dual-Parity P+Q GF(2^8) hingga 2 disk hilang**, **RAID 10 Stripe of Mirrors**, & **JBOD/NAS**; terintegrasi langsung ke `ActiveScanSession::scan_with_reader`).
  - `preview.rs` — **Hybrid Rich Preview Engine** (ekstraksi embedded JPEG resolusi tinggi dari RAW kamera `CR2/CR3/NEF/ARW/DNG/ORF/RAF/RW2/PEF/SRW`, thumbnail `8BIM` ID 1036/1033 PSD, parser ZIP+XML native untuk `DOCX/XLSX/PPTX/ODT/ODS/ODP`, plus auto-deteksi sidecar opsional `ffmpeg.exe` & `soffice.exe` untuk video codec berat & render Office pixel-perfect PDF).
  - `winpe.rs` — **WinPE Bootable USB Creator** ringan (~50 KB, berbasis `Winre.wim` bawaan Windows + `DISM` + `bcdboot`) dengan proteksi keras anti-format disk internal/sistem (hanya `BusType == "USB"`) serta mode non-destruktif *Export Folder Staging WinPE*.
  - `vault/mod.rs` — **Recovery Vault** (background watcher ringan + snapshot terkompresi gzip content-addressed by SHA-256 + deteksi file terhapus otomatis + pemulihan 1-klik terverifikasi SHA-256).
  - `imager.rs` — Byte-to-Byte Disk Imager (`.img`) dengan fallback baca sektor-per-sektor (*retry* + *skip bad sectors*).
  - `recover.rs` — `ActiveScanSession` (`FsSession`: `Ntfs | Fat32 | ExFat | Ext4 | HfsPlus | Camera | Carved | Combined`), deduplikasi offset Quick+Deep, verifikasi integritas otomatis, proteksi `only_verified` saat recovery, `extract_and_repair_entry` 1-klik, pratinjau aman (Gambar/PDF/Video/Audio/Teks/Hex), Save/Load sesi `.rdscan` (gzipped JSON), ekstraksi streaming + SHA-256.
  - `relevance.rs` — Klasifikasi `is_system_noise` dan `relevance_score` (memprioritaskan file terverifikasi utuh, foto/video/dokumen pribadi, dan Recycle Bin asli).
  - `sample_ntfs.rs` — Generator disk image NTFS valid untuk pengujian cepat tanpa Administrator.
- `crates/recovery-cli/` — CLI lengkap (`drives`, `smart`, `create-sample`, `backup-image`, `lost-partitions`, `repair-video`, `repair-doc`, `scan [--deep] [--combined] [--camera] [--allow-corrupt] [--recover-to]`).
- `src-tauri/` — Bridge Tauri v2 (`start_scan`, `pause_scan`, `resume_scan`, `cancel_scan`, `find_lost_partitions`, `save_scan_session`, `load_scan_session`, `preview_entry`, `recover_selected`, `backup_volume_image`, `list_disk_smart`, `repair_video`, `repair_document`, `repair_scan_entry`, `relaunch_admin`, `open_folder`, `add_disk_image`, `list_volumes`, `get_system_status`).
- `src/` — Frontend React + Tailwind (`Sidebar` 3 grup: Pemulihan Data / Alat Perbaikan / Alat Lanjutan, `DriveOverview` grid kartu drive + badge BitLocker & suhu S.M.A.R.T. + panel *Kamera & Video*, `SmartHealthPanel`, `RepairWorkbench` Video & Dokumen/Foto, `ScanWorkspace` dengan **Virtualized Table** + filter rentang tanggal + modal notifikasi awal `ScanCompleteModal`, `FolderTree`, `FilePreviewModal` + tombol 1-klik **Ekstrak & Perbaiki File Ini**, `RecoveryDialog`, **`SettingsModal`** 4 tab + `settings.tsx` persistence, dan sistem **Multibahasa 6 bahasa** di `src/i18n/`).
- `scripts/` — `create-test-ntfs.ps1` (pembuat VHD NTFS Windows asli) & `verify-real-ntfs-vhd.ps1` (uji E2E VHD NTFS otomatis + verifikasi SHA-256).
- `assets/` — Aset brand resmi [revivedisk-icon-source.jpg](assets/revivedisk-icon-source.jpg), sudah dikonversi ke `src-tauri/icons/icon.png`, multi-res `icon.ico`, dan `src/assets/app-icon.png`.
- `bin/` — Rilis **v0.3.0** siap pakai: `revivedisk.exe` (8,78 MB portable), `recovery-cli.exe` (1,47 MB), **`ReviveDisk_0.3.0_x64-setup.exe`** (2,43 MB NSIS Installer), dan **`ReviveDisk_0.3.0_x64_en-US.msi`** (3,55 MB MSI Installer).
- `docs/ROADMAP.md` & `docs/SESSION_LOG.md` — Roadmap penuh dan riwayat sesi pengembangan.

## 4. Identitas Desain UI (Jaga Konsistensi)
- Tema: **Modern Airy Light Mode (Senada Ikon ReviveDisk)** — terinspirasi kerapian navigasi & grid kartu EaseUS namun lebih bersih, bebas tombol upgrade, dan selaras penuh dengan palet ikon resmi.
  - Frame & rail navigasi kiri `#F1F6FC`, lembar utama mengambang putih `#FFFFFF` (`rounded-tl-2xl`), garis halus `#DCE7F3`, teks `#102336` / `#526A82`.
  - Aksen utama Brand Azure `#0086E6` (gradien `#0098F0 -> #0077DC`), status utuh/pemulihan Emerald-Aqua `#0EA882`, aksen peringatan/partisi hilang Brand Amber `#F5820D`, bahaya `#D63649`.
- Tipografi: Sentence case di seluruh label, `tabular-nums` untuk ukuran/persen/tanggal/record, `font-mono-tech` khusus device path & Hex Viewer.

## 5. Toolchain & Mesin Pengembangan
- **OS/Shell:** Windows, PowerShell 5.1 (jangan pakai `&&`, gunakan `;` + cek `$LASTEXITCODE`).
- **Rust:** `1.100.1` (`x86_64-pc-windows-msvc`) di `%USERPROFILE%\.cargo\bin` (tambahkan ke `$env:PATH` jika shell baru belum memuatnya).
- **C++ / SDK:** Visual Studio 2022 Build Tools (`MSVC 14.44` + Windows 11 SDK) terpasang.
- **Node & WebView2:** Node `v26.13.0`, npm `11.20.0`, WebView2 `159.x`.
- **Drive Mesin:** `C:` (NTFS, SSD, TRIM ON), `D:` (`DATAKU`, NTFS, HDD, TRIM OFF — lokasi proyek ini), `E:` (`SSD BACKUP`, NTFS, SSD, TRIM ON).
- **Perintah Build GUI Wajib:** Selalu build binary GUI release lewat `npm run build:exe` (`tauri build --no-bundle`) atau `--features tauri/custom-protocol`, **jangan** pakai `cargo build --release` biasa (tanpa `custom-protocol`, WebView2 akan mencari dev server `localhost:1420` alih-alih memuat aset `dist/` yang tertanam).

## 6. Status Progres & Backlog Lanjutan
### Sudah Selesai & Terverifikasi (Sesi 1 — 2026-12-17)
- [x] Setup Rust + Visual Studio 2022 C++ Build Tools + Cargo Workspace + Tauri v2.
- [x] Raw Disk Reader Windows (read-only, sector-aligned, SSD/TRIM detection, MBR/GPT, `.img`/`.vhd`).
- [x] Quick Scan: NTFS (`$MFT` + `$Bitmap`), FAT32 (LFN terhapus), exFAT (Allocation Bitmap).
- [x] Deep Scan (*File Carving*): 12+ format tervalidasi struktur (PNG, JPG, BMP, WebP, GIF, PDF, Office/ZIP, MP4/MOV, WAV/AVI, SQLite, 7z).
- [x] Byte-to-Byte Disk Backup (`.img`) dengan *bad-sector skip*.
- [x] UI Desktop lengkap + Pratinjau Gambar/Teks/Hex + Dialog Recovery anti-timpa + SHA-256.
- [x] 7/7 unit & integration test lolos, CLI E2E terverifikasi SHA-256 identik, build *release* 0 warning (`revivedisk.exe` 6,60 MB, aset UI tertanam via `tauri build --no-bundle`).
- [x] **Smart Relevance Ranking & Filter File Sistem/Cache (Sesi 2):** Pembersihan kategori Dokumen, deteksi `is_system_noise` + `relevance_score`, preset *Fokus pribadi*, filter ukuran minimal, dan pengurutan.
- [x] **Paket Paritas Pro 1–4 + Verifikasi Integritas Video/File + Ikon Resmi (Sesi 2):**
  - Perbaikan penyebab video 22 MB tidak bisa diputar: `validator.rs` mengecek header & kontainer nyata (`ftyp + moov/mvhd + mdat` non-nol untuk MP4/MOV, deteksi TRIM zero-fill, cek trailer JPG/PNG/PDF/ZIP/Office), fix `measure_mp4` (wajib `moov && mdat`), deteksi cluster-run MFT tidak lengkap & EFS, dekompresi NTFS LZNT1 (`lznt1.rs`), filter default *Sembunyikan rusak/TRIM*, dan proteksi `only_verified` di Recovery Dialog.
  - Mode Gabungan (**Quick + Deep Scan**) dengan deduplikasi offset fisik + pemulihan nama & path asli Recycle Bin (`$I* -> $R*`).
  - **Pause / Resume Scan** (0% CPU via `Condvar`), **Multithreaded Deep Scan (`rayon`)**, dan **Save / Load Sesi Scan (`.rdscan`)**.
  - **Lost Partition Search** (backup boot sector NTFS/FAT32/exFAT) + ekspansi Deep Scan ke **25+ format** (RAW `CR2/CR3/NEF/ARW/DNG`, `HEIC`, `PSD`, `MKV/WebM`, `MP3/FLAC/OGG`, `RAR4/5`, OLE2 `DOC/XLS/PPT`, `RTF`).
  - **UI Pro:** **Folder Tree View** collapsible, **Virtualized Table** (60fps untuk 500k+ file), pratinjau **Video (putar MP4/MOV/WebM langsung)**, **Audio**, dan **PDF**, tombol **Jalankan sebagai Admin (UAC)**, tombol **Buka folder hasil**, dan **Ikon Resmi ReviveDisk** (squircle transparan 512px PNG + multi-res ICO + header UI).
  - **Verifikasi:** **17/17 unit & integration test lolos (0 warning)**, build release 0 error (`revivedisk.exe` 7,46 MB, `recovery-cli.exe` 0,98 MB).
- [x] **Redesign UI Light Mode Senada Ikon + Fitur Jangkauan Tanggal & Filter Tanggal (Sesi 2):**
  - Shell & palet Light Mode baru (`#F1F6FC` frost rail + `#FFFFFF` floating workspace sheet `rounded-tl-2xl` + aksen `#0086E6` Azure, `#0EA882` Emerald-Aqua, `#F5820D` Brand Amber).
  - Rail navigasi kiri terkelompok (*Drive & Lokasi*, *Disk Image*, *Partisi Hilang*, *Backup Disk*, *Muat Sesi*), grid kartu drive 3 kolom dengan ilustrasi hardware SVG berlapis (`DriveIllustrations.tsx`), pintasan lokasi kerja nyata (*Recycle Bin*, *Desktop*, *Dokumen*, *Pilih Folder*), dan bar aksi bawah *sticky* dengan segmented pill mode scan + tombol CTA *Cari Data Hilang*.
  - Perhitungan otomatis tanggal data terhapus paling lama & terbaru di `recover.rs` (menyaring timestamp korup <1995/masa depan), modal notifikasi awal **`ScanCompleteModal`** begitu scan selesai, badge jangkauan tanggal di header, filter tanggal (*Hari ini / 7 hari / 30 hari / 1 tahun / Rentang kustom*), serta urutan *Terlama diubah*.
  - **Verifikasi:** **18/18 unit & integration test lolos (0 warning)**, build release 0 error (`revivedisk.exe` 7,48 MB, `recovery-cli.exe` 0,99 MB).

- [x] **Paket Paritas Penuh v0.2.0 — S.M.A.R.T., BitLocker, ext4/HFS+/APFS/ReFS, Advanced Camera Recovery, Video Repair, Document & Photo Repair, & Installer Windows (Sesi 3):**
  - **S.M.A.R.T. Disk Health Monitor (`io/smart.rs`, `SmartHealthPanel.tsx`):** Membaca real-time NVMe Health Log Page `0x02`, ATA S.M.A.R.T. (`IOCTL_STORAGE_PREDICT_FAILURE`), dan Windows Storage Temperature API; terverifikasi live di mesin ini (`ADATA SX8200PNP` NVMe 37°C, wear 14%, 16.082 jam, 0 media error; `Apacer AS340` 33°C); skor 0–100 + rekomendasi backup otomatis.
  - **BitLocker & Cross-OS File Systems (`io/bitlocker.rs`, `fs/ext4.rs`, `fs/hfsplus.rs`, `fs/apfs_refs.rs`):** Deteksi volume terenkripsi BitLocker (`-FVE-FS-` v1/v2 + GUID + badge UI), parser penuh **ext4/ext3/ext2** (extent tree + pemulihan nama dari slack direktori), **HFS+/HFSX** (Catalog B-Tree + orphan leaf nodes), inspektor **APFS** (`NXSB` + deteksi FileVault) & **ReFS** (`ReFS` + `SUPB`), plus perluasan `search_lost_partitions`.
  - **Advanced Camera Recovery (`camera/mod.rs`):** Rekonstruksi video kamera MP4/MOV terfragmentasi (pairing orphan `moov`, skip cluster JPEG/proxy yang terselip, re-anchor `stco`/`co64`) dengan uji SHA-256 bit-for-bit.
  - **Video Repair & Document/Photo Repair (`repair/video.rs`, `repair/document.rs`, `RepairWorkbench.tsx`):** Perbaikan MP4/MOV/M4V/3GP (mode referensi sehat H.264/H.265, sintesis inline SPS/PPS, re-anchor `stco`/`co64`), AVI (`idx1` rebuild), PDF (`xref`/`trailer`/`%%EOF` rebuild), DOCX/XLSX/PPTX/ZIP (pulihkan Local File Headers + XML Tag Auto-Balancer + rebuild CD/EOCD + cuplikan teks), JPEG (`EOI`), PNG (CRC-32 + `IEND`), JSON/XML/TXT — termasuk tombol 1-klik **Ekstrak & Perbaiki File Ini** di `FilePreviewModal`.
  - **Installer Windows Resmi & Uji E2E VHD:** Build sukses **NSIS Setup `.exe` (2,23 MB)** dan **MSI `.msi` (3,27 MB)** di `bin/`, ditambah skrip uji otomatis `scripts/verify-real-ntfs-vhd.ps1` (untuk dijalankan di PowerShell Administrator).
  - **Verifikasi:** **32/32 unit & integration test lolos (0 warning)**, build release + installer 0 error (`revivedisk.exe` 8,04 MB, `recovery-cli.exe` 1,36 MB, `ReviveDisk_0.2.0_x64-setup.exe` 2,23 MB, `ReviveDisk_0.2.0_x64_en-US.msi` 3,27 MB).

  - **Uji E2E VHD NTFS Windows Asli (3/3 PASS):** Terverifikasi langsung di PowerShell Administrator via `scripts/verify-real-ntfs-vhd.ps1` (setelah flush `Write-VolumeCache` & non-TRIM sementara di `create-test-ntfs.ps1`): seluruh file resident (`ringkasan_proyek.txt`) dan non-resident (`data_besar.bin` 128 KB, `catatan_rahasia.json` 4,8 KB) pulih dengan **SHA-256 100% identik bit-for-bit**.
- [x] **Multibahasa (6 Bahasa) & Panel Pengaturan Lengkap (Sesi 4):**
  - Sistem i18n type-safe (`src/i18n/`) mendukung **6 bahasa**: **English (default)**, **Bahasa Indonesia**, **한국어 (Korea)**, **简体中文 (Cina)**, **Español (Spanyol)**, dan **Русский (Rusia)** lengkap dengan format tanggal/angka per-locale + *quick switcher* di header.
  - Tombol & modal **Pengaturan (`SettingsModal.tsx` + `src/settings.tsx`)** dengan 4 tab (*General / Scanning / Recovery & Safety / About*), tersimpan permanen di `localStorage`, seluruh opsi bekerja nyata: bahasa, satuan suhu S.M.A.R.T. (`°C`/`°F`), auto-check S.M.A.R.T. saat startup, modal ringkasan pasca-scan, mode scan default, 4 filter hasil default, urutan default, folder tujuan recovery default, struktur folder & hanya-utuh default, auto-buka folder hasil setelah recovery, dan tombol reset ke bawaan.
  - **Verifikasi:** `tsc --noEmit` & `npm run build` 0 error, `npm run build:exe` 0 error (`bin/revivedisk.exe` 8,08 MB).
- [x] **Ekspansi Paritas 90%+ Disk Drill Pro — Deep Carving 85+ Format, RAID Reconstructor, BitLocker Unlock & Recovery Vault (Sesi 4):**
  - **Deep Carving 85+ Format (`carver/extended.rs` + `carver/mod.rs`):** Ekspansi dari 25+ → **86 format tervalidasi struktur** mencakup Desain/3D/CAD (`GLB`, `BLEND`, `FBX`, `DWG`, `AI/EPS`, `SVG`, `XCF`, `INDD`, `CDR`, `KRA`, `SKETCH`, `3MF`, `EXR`, `JP2`, `JXL`, `QOI`, `AVIF`, RAW `ORF/RAF/RW2/X3F`), Audio/Video Pro (`FLV`, `WMV/WMA`, `AIFF`, `MIDI`, `FLP`, `AEP`, `WV`, `CAF`, `AU`, `MPG`, `TS`, `MXF`, `OPUS`), Database/Forensik (`Parquet`, `MDB/ACCDB`, `DBF`, `PST`, `EVTX`, `REGF`, `WASM`, `DEX`, `PCAP/PCAPNG`, `PE EXE/DLL`), serta Dokumen/Font/Arsip (`ODT/ODS/ODP`, `EPUB`, `DJVU`, `CHM`, `VSDX`, `TTF/OTF/WOFF/WOFF2`, `GZ/BZ2/XZ/ZST/LZ4/CAB/APK/JAR`).
  - **RAID Reconstructor (`raid/mod.rs`, `RaidPanel.tsx`):** Virtual read-only assembly untuk **RAID 0, RAID 1, RAID 5** (4 layout parity: Left/Right Sync/Async + **Degraded Mode 1 disk hilang via XOR parity**), dan **JBOD/NAS**, dilengkapi `probe_raid` dan pemindaian langsung via `scan_raid_array`.
  - **BitLocker Recovery Key Unlock (`io/bitlocker.rs`, `DriveOverview.tsx`):** Validasi checksum modulo-11 48-digit Recovery Key sesuai spesifikasi Microsoft + form unlock langsung di banner BitLocker (Recovery Key / Password via `manage-bde.exe`).
  - **Recovery Vault (`vault/mod.rs`, `VaultPanel.tsx`):** Penjaga latar belakang ringan (content-addressed gzip + SHA-256) yang memantau folder penting, menangkap file yang terhapus bahkan pada SSD TRIM ON, dan memulihkannya 1-klik dengan verifikasi SHA-256 bit-for-bit.
  - **Verifikasi:** **36/36 unit & integration test lolos (0 warning)** termasuk uji SHA-256 bit-for-bit untuk carver baru (`glb`, `flp`, `parquet`, `wasm`), RAID 0 & RAID 5 Degraded XOR, BitLocker 48-digit checksum, dan Recovery Vault; `tsc --noEmit` & `npm run build:exe` 0 error (`bin/revivedisk.exe` 8,56 MB).

- [x] **Rilis v0.3.0 — Audio Repair (WAV/MP3/FLAC), AAC Audio Track Video Repair, RAID 6 (GF 2^8 Dual-Parity) & RAID 10, serta Installer v0.3.0 (Sesi 5):**
  - **Audio Repair Engine (`repair/audio.rs`):** Perbaikan non-destruktif untuk **WAV** (rebuild `RIFF`/`WAVE` & `data` alignment), **MP3** (resync frame MPEG-1/2/2.5 Layer III + ID3v2/v1), dan **FLAC** (validasi `STREAMINFO` + frame sync), terintegrasi ke CLI (`repair-audio`), Tauri (`repair_audio`), `RepairWorkbench`, dan 1-klik Preview (`extract_and_repair_entry`).
  - **Reference Video Repair + Track Audio AAC (`repair/video.rs`):** Ekstraksi konfigurasi `mp4a`/`esds` dari track audio referensi, pemulihan paket AAC (ADTS & raw AAC-LC) dari gap interleaved `mdat`, dan pembangunan track `soun` lengkap di atom `moov`.
  - **RAID 6 & RAID 10 (`raid/mod.rs`, `RaidPanel.tsx`):** Rekonstruksi virtual read-only **RAID 6** dengan dual-parity P+Q berbasis Galois Field `GF(2^8)` (polinomial `0x11D`, mendukung hingga **2 disk hilang simultan**) serta **RAID 10** (Stripe of Mirrors dengan toleransi kegagalan tiap pasangan mirror).
  - **Hybrid Rich Preview (`preview.rs`, `recover.rs`):** Pratinjau native Rust untuk RAW kamera (embedded JPEG), PSD (`8BIM` 1036/1033), dan Office (`DOCX/XLSX/PPTX/ODT/ODS/ODP` via ZIP+XML), plus deteksi otomatis sidecar opsional `tools/ffmpeg.exe` & `soffice.exe` untuk video codec berat (`AVI/MKV/FLV/WMV/MXF/HEVC`) & render Office PDF pixel-perfect.
  - **WinPE Bootable USB Creator (`winpe.rs`, `WinPePanel.tsx`):** Pembuatan flashdisk bootable Windows PE ringan memanfaatkan `Winre.wim` bawaan Windows + `DISM` + `bcdboot` (suntik `revivedisk.exe` + `winpeshl.ini` auto-launch), proteksi anti-format disk internal/sistem, plus mode non-destruktif *Export Folder Staging WinPE*.
  - **Packaging v0.3.0:** Build sukses `revivedisk.exe` (8,78 MB), `recovery-cli.exe` (1,47 MB), **`ReviveDisk_0.3.0_x64-setup.exe`** (2,43 MB), dan **`ReviveDisk_0.3.0_x64_en-US.msi`** (3,55 MB) di `bin/`.
  - **Verifikasi:** **45/45 unit & integration test lolos (0 warning)** termasuk SHA-256 bit-for-bit RAID 6 double-degraded & RAID 10, Audio Repair WAV/MP3/FLAC, MP4 Video+AAC Reference Repair, RAW/PSD/DOCX Preview, dan proteksi anti-format WinPE; `tsc --noEmit` & `npm run build:installer` 0 error.

- [x] **Audit QA Real End-to-End (`ffmpeg`/`ffprobe`) & 5 Perbaikan Bug Kritis (Sesi 6):**
  - **Video Repair (`repair/video.rs`):** Perbaikan kalkulasi offset `stco/co64` pada MP4 *faststart* (`ftyp + moov + mdat`) + leading garbage (`orig_mdat_data_start = md_data_start - leading_garbage`), validasi bitstream H.264/H.265 nyata (`validate_rebuilt_mp4_bitstream`) anti false-positive `[OK]` saat `mdat` korup (otomatis coba selamatkan frame atau jujur lapor `Corrupted`), dan pembatasan ukuran 1 frame AAC (`stsz`) agar bebas error DTS audio.
  - **Validator MP3 & UX Recovery Dialog (`validator.rs`, `RecoveryDialog.tsx`):** Mendukung deteksi MP3 dengan leading zero padding, RIFF/WAVE MP3, dan frame sync MPEG Layer III 2-chain valid dalam 4 KB awal; tampilan banner peringatan amber saat `0 file dipulihkan` + tombol 1-klik **Pulihkan Paksa** langsung di dialog hasil.
  - **Tanggal Data Paling Lama (`mft.rs`, `recover.rs`):** Membaca `MFT Modified Time` dan memakai `max(created_unix, modified_unix)` agar file ekstrak/installer bermodifikasi lawas (misal 2006) tidak diklaim sebagai usia penghapusan di storage baru.
  - **NTFS Recycle Bin Orphan (`fs/ntfs/mod.rs`):** Menambahkan fallback `recycle_i_by_suffix` agar pemulihan nama asli `$I* -> $R*` tetap bekerja meskipun folder induk `$Recycle.Bin\S-1-5-...` terhapus/orphan.
  - **FLAC Carver & Audio Repair (`carver/mod.rs`, `repair/audio.rs`):** `measure_flac` berhenti tepat di 1024 byte nol pertama (memperbaiki Deep Scan 10/10 file nyata 100% SHA-256 & mencegah menelan DOCX/PDF di belakangnya); `repair_flac_bytes` memvalidasi CRC-16 RFC 9639 dan memangkas frame akhir terpotong (0 error `ffmpeg`).
  - **Verifikasi:** 45/45 `cargo test` lolos, 10/10 Deep Scan real files 100% SHA-256 & playable, seluruh skenario Video/Audio/Photo/Document Repair terverifikasi `ffmpeg`/`ffprobe`, 35/35 Tauri IPC cocok, rebuild GUI + CLI + NSIS/MSI installer v0.3.0 sukses.

### Backlog Tahap Berikutnya (Opsional — Sesuai Kebutuhan Lanjutan)
- [ ] **Paritas Lanjutan (Opsional):** Parser metadata penuh **APFS** & **ReFS**, tanda tangan kode (*Code Signing*) untuk installer Windows, dan ekspansi format niche Deep Carving.

## 7. Protokol Pembaruan Memori
Setiap kali menyelesaikan fitur besar, perbaikan bug penting, atau perubahan arsitektur, **selalu perbarui**:
1. Checklist **Bagian 6** di `AGENTS.md` ini.
2. Catatan kronologis di `docs/SESSION_LOG.md`.
