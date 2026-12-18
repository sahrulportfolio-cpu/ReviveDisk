# ReviveDisk — Log Sesi Pengembangan

## Sesi 1 — 2026-12-17 (Inisiasi, Fondasi Engine, Build Release, Migrasi ke `D:\ReviveDisk`)

### Keputusan Utama
- Pengguna menyetujui pembangunan aplikasi data recovery Windows dari nol bernama **ReviveDisk** dengan stack **Rust + Tauri v2** dan engine *native* buatan sendiri (ringan, gratis, benar-benar memulihkan data).
- Lokasi proyek resmi dipindahkan dari scratch ke `D:\ReviveDisk` beserta file memori permanen `AGENTS.md`.

### Yang Berhasil Dibangun & Diverifikasi
1. **Instalasi Toolchain:**
   - Memasang **Rust `1.100.1`** (`x86_64-pc-windows-msvc`) dan **Visual Studio 2022 C++ Build Tools** (MSVC `14.44` + Windows 11 SDK).
2. **Core Engine (`crates/recovery-core`):**
   - `io/windows.rs`: enumerasi volume, deteksi SSD/HDD & TRIM (teruji di PC ini: `C:` SSD TRIM ON, `D:` HDD TRIM OFF, `E:` SSD TRIM ON), `WindowsRawReader` read-only sector-aligned.
   - `io/partition.rs`: deteksi langsung volume + partisi MBR/GPT.
   - `io/safety.rs`: blokir penulisan ke drive yang sama + sanitasi nama/path Windows.
   - `fs/ntfs/`: parser BPB, MFT + USA 512B fixup, extension MFT records, signed delta data runs, rekonstruksi folder asli, `$Bitmap` recovery chance (High/Medium/Low).
   - `fs/fat32.rs`: parser FAT32 + perbaikan penting untuk mencocokkan checksum LFN file terhapus (karena Windows mengganti byte 0 nama 8.3 dengan `0xE5` sehingga checksum 8.3 berubah).
   - `fs/exfat.rs`: parser exFAT (`0x05`/`0x40`/`0x41`) + Allocation Bitmap (`0x81`).
   - `carver/mod.rs`: Deep Scan sektor-aligned 512B dengan validasi struktur PNG, JPEG, BMP, WebP, GIF, PDF, ZIP/DOCX/XLSX/PPTX, MP4/MOV, WAV/AVI, SQLite, 7-Zip.
   - `imager.rs`: Byte-to-Byte Disk Backup `.img` dengan fallback bad-sector.
3. **UI Desktop & CLI:**
   - UI Tauri v2 + React 19 + Tailwind v4 (tema Precision Windows Forensic light-slate).
   - `recovery-cli.exe` (0,74 MB) & `revivedisk.exe` (6,52 MB) — build *release* lolos dengan **0 error, 0 warning**.
4. **Hasil Verifikasi:**
   - `cargo test --workspace`: **7/7 passed** (NTFS resident + fragmented non-resident + `$Bitmap`, FAT32 LFN, exFAT + Bitmap, Deep Scan PNG/PDF dari disk RAW, safety guards, datarun decoder).
   - CLI E2E pada `sample-ntfs.img`: semua 4 file terhapus pulih dengan **SHA-256 100% identik** (`laporan_q4.txt`, `desain_logo.bmp` terfragmentasi, `arsip_invoice.json`, `draft_lama.bin`).

### Langkah Lanjutan yang Disarankan untuk Sesi Berikutnya
- Pilih salah satu prioritas di `AGENTS.md` Bagian 6:
  1. Uji pada VHD NTFS asli Windows (`scripts/create-test-ntfs.ps1` sebagai Admin) atau scan drive nyata sebagai Administrator.
  2. Tambah **Folder Tree View + Virtualized Table** + **Tombol Relaunch as Administrator** di UI.
  3. Tambah **Save/Load Sesi Scan**, **Pause/Resume + Multithreaded Deep Scan**, dan **Lost Partition Search**.

## Sesi 2 — 2026-12-17 (Perbaikan Build Standalone GUI `revivedisk.exe`)

### Perbaikan Bug
- **Masalah:** `bin/revivedisk.exe` sebelumnya menampilkan halaman error WebView2 `localhost refused to connect (ERR_CONNECTION_REFUSED)` saat dijalankan standalone.
- **Penyebab:** Binary sebelumnya di-compile dengan `cargo build --release` tanpa fitur `tauri/custom-protocol`, sehingga `tauri-build` mengaktifkan mode `dev` dan mengarahkan WebView ke `http://localhost:1420` alih-alih menanamkan `dist/`.
- **Solusi & Verifikasi:**
  - Menambahkan script `"build:exe": "tauri build --no-bundle"` di `package.json` dan mendokumentasikan aturan build di `AGENTS.md`.
  - Mem-build ulang lewat `npm run tauri -- build --no-bundle` (0 error, 0 warning), memverifikasi bundel frontend `dist/assets/index-BAa3U0zt.js` tertanam di dalam executable (`6,60 MB`), dan menyalinnya ke `D:\ReviveDisk\bin\revivedisk.exe` (SHA-256 terverifikasi identik).

### Fitur Baru — Prioritas File Pribadi & Filter Noise Sistem
- **Perapian Kategori (`crates/recovery-core/src/types.rs`):**
  - Kategori `Documents` difokuskan ke file kerja/tugas (`pdf`, `doc/docx`, `xls/xlsx`, `ppt/pptx`, `txt`, `md`, `rtf`, `csv`, `odt/ods/odp`, `epub`, `tex`, `wps`, dll.), sementara ekstensi teknis/cache (`.json`, `.xml`, `.html`, `.log`, `.sql`, `.db`) dipindahkan ke `Other`.
  - `.ico` (ikon kecil Windows) dan `.cab` (paket Windows Update) dipindahkan ke `Other`, sementara `.ai` ditambahkan ke `Pictures`.
- **Engine Relevansi & Deteksi Noise (`crates/recovery-core/src/relevance.rs`):**
  - Menandai `is_system_noise` pada file 0 byte, folder sistem/cache/build (`\Windows\`, `\ProgramData\`, `\AppData\`, `\Program Files\`, `node_modules`, `.git`, cache browser, dll.), ekstensi sistem (`.dll`, `.tmp`, `.log`, `.etl`, `.pf`, `.mui`, `.dat`, `.lnk`, `.ico`, dll.), metadata NTFS/Recycle Bin `$I*` (tetap mempertahankan file data asli `$R*`), lock Office `~$*`, serta media terlalu kecil (`Pictures < 5 KB`, `Videos < 16 KB`, `Audio < 8 KB`).
  - Menghitung `relevance_score` dan mengurutkan otomatis hasil scan agar Foto, Video, dan Dokumen dari folder pribadi (`Desktop`, `Documents`, `Downloads`, `Pictures`, `Videos`, dll.) serta `$R*` Recycle Bin tampil paling atas.
- **Upgrade UI (`src/components/ScanWorkspace.tsx`):**
  - Toggle default **Sembunyikan file sistem & cache** (dengan penghitung jumlah file tersembunyi + tombol cepat di state kosong), preset kategori **Fokus pribadi** (Foto, Video, Dokumen), filter **Ukuran minimal** (`> 10 KB`, `> 100 KB`, `> 1 MB`, `> 10 MB`), dropdown **Urutkan** (*Paling relevan*, *Terbaru diubah*, *Ukuran terbesar*, *Nama A–Z*), serta badge `Recycle Bin` untuk file `$R*`.
- **Verifikasi:**
  - `cargo test --workspace`: **10/10 passed** (termasuk 3 unit test baru untuk klasifikasi noise, prioritas relevansi, dan pemisahan kategori dokumen).
  - Build release 0 error & 0 warning (`bin/revivedisk.exe` 6,62 MB dengan bundel `index-BkUig44i.js` tertanam, `bin/recovery-cli.exe` 0,76 MB).
- **Aset Ikon Resmi Disimpan:** Ikon aplikasi yang diberikan pengguna disimpan permanen di `assets/revivedisk-icon-source.jpg` dan dicatat di `AGENTS.md` agar otomatis di-konversi (dengan sudut luar transparan ke `src-tauri/icons/icon.png` & `icon.ico` + logo header UI) dan disertakan pada update/build berikutnya.

### Fitur Besar — 4 Paket Paritas Disk Drill Pro + Perbaikan Integritas Video/File + Ikon Resmi
1. **Perbaikan Video 22 MB Tidak Bisa Diputar & Verifikasi Integritas Nyata (`validator.rs`, `ntfs/mod.rs`, `ntfs/lznt1.rs`, `carver/mod.rs`):**
   - Menemukan 4 akar masalah file video pulih gagal diputar: (a) `$Bitmap` tidak mendeteksi blok kosong nol dari SSD TRIM atau sektor yang sudah ditimpa lalu dihapus lagi, (b) `measure_mp4` sebelumnya menerima MP4 hanya dengan `mdat` tanpa `moov`, (c) file NTFS dengan peta cluster tidak lengkap (extension MFT record hilang) sebelumnya di-zero-pad diam-diam sambil tetap berstatus `High`, dan (d) file terkompresi NTFS (`LZNT1`) / EFS belum ditangani.
   - Membangun `validator.rs`: validasi acak O(atom) yang memeriksa `ftyp + moov (mvhd/trak) + mdat` non-nol pada MP4/MOV, deteksi TRIM zero-fill, serta validasi header & trailer untuk MKV/WebM, AVI/WAV, JPEG (SOI+EOI), PNG (IHDR+IEND), PDF (`%PDF-..%%EOF`), ZIP/Office (EOCD), OLE2, RAW kamera, audio, dll.
   - Menambahkan dekompresi NTFS LZNT1 (`lznt1.rs`), pengecekan kelengkapan run MFT + flag EFS, perbaikan `measure_mp4` wajib `moov && mdat`, toggle default **Sembunyikan rusak/TRIM**, serta guard **Hanya pulihkan file terverifikasi utuh** di `RecoveryDialog`.
2. **Paket 1 — Mode Gabungan (Quick + Deep) + Deduplikasi + Nama Asli Recycle Bin (`$I* -> $R*`):**
   - `ScanMode::Combined` menjalankan Quick Scan diikuti Deep Scan yang melewati offset fisik yang sudah ditemukan Quick Scan.
   - Parser metadata Recycle Bin `$I*` (Windows Vista/7/8 v1 & Windows 10/11 v2) mengembalikan nama file & path asli pada entry `$R*`.
3. **Paket 2 — UI Pro (`FolderTree.tsx`, `ScanWorkspace.tsx`, `FilePreviewModal.tsx`, `RecoveryDialog.tsx`, `App.tsx`):**
   - **Folder Tree View** collapsible di sisi kiri + **Virtualized Table** (windowing 60fps untuk >500.000 file).
   - Pratinjau langsung **Video** (putar MP4/MOV/WebM langsung dari memori hingga 48 MB), **Audio**, dan **PDF** (iframe Blob URL) di samping Gambar/Teks/Hex + banner status integritas.
   - Tombol **Jalankan sebagai Admin (UAC)** via `ShellExecuteW("runas")` dan tombol **Buka folder hasil** di laporan recovery.
4. **Paket 3 — Pause/Resume + Multithreaded Deep Scan (`rayon`) + Save/Load Sesi (`.rdscan`):**
   - `ScanControl` dengan `Condvar` (0% CPU saat dijeda), pemindaian sektor 16 MiB paralel dengan `rayon`, dan penyimpanan/pemuatan sesi scan `.rdscan` terkompresi gzip (`flate2`).
5. **Paket 4 — Lost Partition Search + Ekspansi Deep Scan 25+ Format:**
   - `search_lost_partitions` memindai boot sector utama & backup boot sector NTFS/FAT32/exFAT untuk menemukan partisi terhapus/hilang dan langsung memindainya.
   - Menambahkan carver tervalidasi untuk RAW Kamera (`CR2`, `CR3`, `NEF`, `ARW`, `DNG`, `TIF`), `HEIC`, `PSD`, `MKV`/`WebM`, `MP3`, `FLAC`, `OGG`, `RAR4`/`RAR5`, `DOC`/`XLS`/`PPT` (OLE2), dan `RTF`.
6. **Ikon Resmi Aplikasi:**
   - Mengonversi `assets/revivedisk-icon-source.jpg` dengan transparansi sudut squircle halus ke `src-tauri/icons/icon.png` (512x512), `src-tauri/icons/icon.ico` (16–256px multi-res), dan `src/assets/app-icon.png` (64px di header UI).
7. **Verifikasi Akhir:**
   - `cargo test --workspace`: **17/17 passed, 0 warning** (termasuk tes validasi MP4 `moov+mdat`, penolakan MP4 rusak/TRIM, LZNT1, Recycle Bin `$I*`, Lost Partition via backup boot sector, Combined Scan deduplikasi, dan Save/Load `.rdscan` SHA-256 bit-for-bit).
   - Build release 0 error & 0 warning (`bin/revivedisk.exe` 7,46 MB dengan `index-C5q8Qn-7.js` & `app-icon-3b6fH9PK.png` tertanam + ikon `.ico` baru; `bin/recovery-cli.exe` 0,98 MB).
   - CLI E2E `scan --combined` pada sample NTFS terverifikasi 0 duplikat & status `Verified`.

### Redesign UI Light Mode (Senada Ikon ReviveDisk) & Fitur Jangkauan Tanggal
1. **Perbaikan UI Terinspirasi EaseUS namun Lebih Bersih & Senada Ikon:**
   - Mengganti top bar gelap & daftar drive sempit menjadi frame *light-frost* (`#F1F6FC`) dengan rail navigasi kategori kiri (*Drive & Lokasi*, *Disk Image*, *Partisi Hilang*, *Backup Disk (.img)*, *Muat Sesi*) dan lembar kerja utama putih mengambang (`rounded-tl-2xl`).
   - Menyelaraskan seluruh aksen warna dengan ikon resmi ReviveDisk: Azure `#0086E6` (gradien tombol utama), Emerald-Aqua `#0EA882` (status utuh/read-only), dan Brand Amber `#F5820D` (peringatan/UAC/partisi hilang).
   - Membangun ilustrasi SVG berlapis khusus (`DriveIllustrations.tsx`) untuk HDD, SSD, USB/SD, Windows OS badge pada `C:`, Disk Image, Partisi Hilang, serta 4 kartu lokasi cepat yang bekerja nyata: **Recycle Bin**, **Desktop**, **Dokumen**, dan **Pilih Folder** (didukung deteksi path otomatis di `src-tauri/src/lib.rs`).
2. **Notifikasi Awal Tanggal Data Paling Lama & Filter Tanggal:**
   - Menambahkan statistik `oldest_deleted_unix`, `oldest_verified_unix`, `newest_deleted_unix`, `oldest_deleted_name`, dan `verified_deleted_files` di `ScanSummary` (`recover.rs`) dengan validasi anti-timestamp korup (1995..sekarang).
   - Menambahkan modal notifikasi **`ScanCompleteModal`** tepat saat pemindaian selesai yang menyorot tanggal data terhapus paling lama (beserta usia relatif & contoh nama file) dan metrik file utuh layak pulih.
   - Menambahkan bar **Filter Tanggal** (preset *Hari ini / 7 hari / 30 hari / 1 tahun / Rentang kustom*) + opsi urutan *Terlama diubah* + badge *Paling lama* di header `ScanWorkspace`.
3. **Verifikasi:**
   - `cargo test --workspace`: **18/18 passed, 0 warning** (termasuk unit test `computes_oldest_and_newest_deleted_dates_ignoring_corrupt_timestamps`).
   - `npm run build` & `npm run build:exe`: **0 error, 0 warning** (`bin/revivedisk.exe` 7,48 MB dengan `index-Bp48AIBQ.js` & `app-icon-3b6fH9PK.png` tertanam; `bin/recovery-cli.exe` 0,99 MB).


## Sesi 3 — 2026-12-17 (Rilis v0.2.0: Paritas Penuh Disk Drill Pro + Video & Document Repair + Installer Windows)

### Fitur Baru yang Dibangun & Diverifikasi
1. **S.M.A.R.T. Disk Health Monitor (`crates/recovery-core/src/io/smart.rs`, `src/components/SmartHealthPanel.tsx`):**
   - Membaca telemetri disk fisik nyata secara strictly read-only melalui Win32 `IOCTL_STORAGE_QUERY_PROPERTY` (**NVMe Health Information Log Page `0x02`** + **Storage Temperature API** + `StorageDeviceProperty`) dan `IOCTL_STORAGE_PREDICT_FAILURE` (**ATA S.M.A.R.T.** 30-atribut).
   - Evaluasi skor kesehatan 0–100, status (`Healthy | Caution | Critical | Unknown`), peringatan otomatis berbahasa Indonesia, tombol 1-klik **Buat Backup (.img) Sekarang** saat disk menunjukkan bad/pending sector, dan indikator suhu S.M.A.R.T. langsung di kartu drive.
   - **Uji Live di Mesin Ini (`recovery-cli.exe smart`, non-Admin):** Berhasil membaca ketiga disk fisik nyata (`Apacer AS340 240GB` 33°C, `WDC WD10EZEX-22MFCA0`, dan `ADATA SX8200PNP` NVMe 37°C, wear 14%, 16.082 jam, 0 media error).
2. **Deteksi BitLocker + File System Tambahan (`io/bitlocker.rs`, `fs/ext4.rs`, `fs/hfsplus.rs`, `fs/apfs_refs.rs`, `io/partition.rs`):**
   - Deteksi volume terenkripsi Windows **BitLocker (`-FVE-FS-`)** v1/v2 + Volume GUID + badge peringatan terkunci di UI & proteksi pesan informatif saat scan.
   - Parser penuh **ext4/ext3/ext2** (Superblock, BGDT 32/64-bit, Extent Tree & direct/indirect block pointers, pemulihan nama asli file terhapus dari *slack space* `rec_len` direktori, evaluasi block bitmap).
   - Parser penuh **HFS+ / HFSX** (Volume Header big-endian, Catalog B-Tree, pemulihan file dari orphan/unlinked leaf nodes, nama UTF-16BE, data fork extents).
   - Inspektor metadata **APFS** (`NXSB` + deteksi FileVault) dan **ReFS** (`ReFS` VBR + `SUPB` superblock) dengan jalur Deep Recovery tervalidasi.
   - Perluasan `detect_partitions` dan `search_lost_partitions` agar menemukan seluruh format baru tersebut.
3. **Advanced Camera Recovery (`crates/recovery-core/src/camera/mod.rs`):**
   - `ScanMode::Camera` & `FsSession::Camera`: memindai atom `ftyp+mdat` dan `moov` secara paralel (`rayon`), mencocokkan orphan `moov` terpisah melalui analisis `stco`/`co64` & `stsz`, melewati cluster asing yang terselip di tengah `mdat` (thumbnail JPEG, proxy `.LRV`, zero gap), mengkalibrasi ulang offset `stco`/`co64`, dan memvalidasi kelayakan putar hasil rakitan.
4. **Video Repair Engine (`crates/recovery-core/src/repair/video.rs`):**
   - Perbaikan non-destruktif untuk **MP4, MOV, M4V, 3GP, dan AVI**:
     - Mode Referensi Sehat: mengekstrak `stsd`/`avcC`/`hvcC`, timescale & dimensi dari video referensi kamera yang sama, memindai frame H.264/H.265 & keyframe IDR dari `mdat`, lalu membangun ulang atom `moov` lengkap (`mvhd`, `tkhd`, `mdhd`, `stsd`, `stts`, `stss`, `stsc`, `stsz`, `stco`/`co64`).
     - Mode Otomatis (tanpa referensi): memperbaiki file yang `moov`-nya masih ada (trim garbage, perbaiki ukuran `mdat`, re-anchor `stco`/`co64`), atau menyintesis `avcC` + `moov` dari SPS/PPS H.264 inline.
     - Perbaikan AVI (`RIFF....AVI `): memperbaiki ukuran header `RIFF`/`LIST movi` dan membangun ulang indeks `idx1`.
5. **Document & Photo Repair Engine (`crates/recovery-core/src/repair/document.rs`, `src/components/RepairWorkbench.tsx`):**
   - **PDF:** Trim garbage, selamatkan seluruh objek `obj..endobj`, bangun ulang tabel `xref` 20-byte standar + `trailer` (`/Root`, `/Info`) + `startxref` + `%%EOF`.
   - **Office OOXML (`DOCX`/`XLSX`/`PPTX`/`ODT`/`EPUB`) & `ZIP`:** Pemulihan dari Local File Headers saat Central Directory/EOCD hilang, **XML Tag Auto-Balancer** untuk menutup tag XML Office yang terpotong, hitung ulang CRC-32 IEEE, repack PKZIP 2.0 valid + tampilkan cuplikan teks terselamatkan.
   - **JPEG / PNG / JSON / XML / TXT / CSV:** Perbaikan EOI JPEG, perbaikan CRC-32 & IEND PNG, penyeimbang kurung/string JSON, dan pembersihan null-byte slack.
   - Integrasi tombol 1-klik **Ekstrak & Perbaiki File Ini** (`repair_scan_entry`) langsung di `FilePreviewModal` untuk file hasil scan yang berstatus `Corrupted`.
6. **Skrip Uji E2E VHD NTFS Windows Asli & Installer Windows (`.msi` + `.exe` NSIS):**
   - Menambahkan `scripts/verify-real-ntfs-vhd.ps1` untuk verifikasi 1-perintah E2E SHA-256 bit-for-bit pada VHD NTFS Windows asli (untuk dijalankan di PowerShell Administrator).
   - Memperbarui konfigurasi bundler `src-tauri/tauri.conf.json` (versi `0.2.0`, NSIS `installMode: "both"` + WiX MSI) dan membangun seluruh binary + installer ke `bin/`.

### Hasil Verifikasi Akhir v0.2.0
- `cargo test -p recovery-core`: **32/32 passed, 0 warning** (termasuk uji SHA-256 bit-for-bit untuk ext4, HFS+, Camera Recovery terfragmentasi, S.M.A.R.T. NVMe/ATA, BitLocker, Video Repair MP4+ref & AVI, Document Repair PDF/DOCX/PNG/JPEG/JSON, dan `extract_and_repair_entry`).
- `npm run build`: **0 error** (`dist/` 365,92 kB JS, 41,12 kB CSS).
- Build *release* & installer (`bin/`):
  - `bin/revivedisk.exe` (**8,04 MB**)
  - `bin/recovery-cli.exe` (**1,36 MB**)
  - `bin/ReviveDisk_0.2.0_x64-setup.exe` (**2,23 MB**, NSIS Installer)
  - `bin/ReviveDisk_0.2.0_x64_en-US.msi` (**3,27 MB**, MSI Installer)
- **Uji E2E VHD NTFS Windows Asli (`scripts/verify-real-ntfs-vhd.ps1`, PowerShell Administrator):** **3/3 PASS (SHA-256 100% identik bit-for-bit)** untuk file resident (`ringkasan_proyek.txt`) maupun non-resident multi-cluster (`data_besar.bin` 128 KB & `catatan_rahasia.json` 4,8 KB) setelah penambahan `Write-VolumeCache` & kontrol TRIM sementara di `scripts/create-test-ntfs.ps1`.


## Sesi 4 — 2026-12-17 (Multibahasa 6 Bahasa & Modal Pengaturan Lengkap)

### Fitur Baru yang Dibangun & Diverifikasi
1. **Sistem Multibahasa 6 Bahasa (`src/i18n/`):**
   - Mendukung **6 bahasa** dengan validasi key penuh oleh TypeScript (`TranslationDict`):
     - **English (`en`) — Default** (`en-US`)
     - **Bahasa Indonesia (`id`)** (`id-ID`)
     - **한국어 (`ko`)** (`ko-KR`)
     - **简体中文 (`zh`)** (`zh-CN`)
     - **Español (`es`)** (`es-ES`)
     - **Русский (`ru`)** (`ru-RU`)
   - Seluruh komponen UI (`App`, `Sidebar`, `DriveOverview`, `ScanWorkspace`, `FolderTree`, `ScanCompleteModal`, `FilePreviewModal`, `RecoveryDialog`, `SmartHealthPanel`, `RepairWorkbench`, `SettingsModal`) dan pemformat tanggal/angka (`format.ts`) kini berubah instan tanpa restart.
   - Menambahkan **Quick Language Switcher** (dropdown ikon bola dunia `EN/ID/KO/ZH/ES/RU`) di header kanan atas.
2. **Tombol & Modal Pengaturan (`src/settings.tsx`, `src/components/SettingsModal.tsx`):**
   - Menambahkan tombol **Settings** di header kanan atas dengan 4 tab bergaya Light Mode ReviveDisk (seluruh pengaturan tersimpan di `localStorage` dan langsung aktif):
     - **General:** Bahasa antarmuka, satuan suhu S.M.A.R.T. (`°C` / `°F`), tampilkan modal ringkasan pasca-scan, auto-cek S.M.A.R.T. saat startup.
     - **Scanning:** Mode scan default (*Full / Quick / Deep / Camera*), urutan default, serta 4 filter awal (*Sembunyikan rusak/TRIM*, *Sembunyikan sistem/cache*, *Hanya terhapus*, *Tampilkan pohon folder*).
     - **Recovery & Safety:** Folder tujuan recovery default (tetap divalidasi anti-timpa same-drive), pertahankan struktur folder asli default, hanya pulihkan file utuh default, auto-buka Windows Explorer setelah recovery selesai, dan ringkasan jaminan keamanan Read-Only permanen.
     - **About:** Info versi, engine, status hak akses, dan tombol *Reset All Settings to Default*.

### Verifikasi
- `npx tsc --noEmit` & `npm run build`: **0 error** (`dist/assets/index-gr5u7Yn0.js` 528,38 kB).
- `npm run build:exe`: **0 error**, binary standalone diperbarui di `bin/revivedisk.exe` (**8,08 MB**).


### Ekspansi Besar — Deep Carving 86 Format, RAID Reconstructor, BitLocker Unlock & Recovery Vault
1. **Deep Carving 85+ Format Tervalidasi (`crates/recovery-core/src/carver/extended.rs` & `mod.rs`):**
   - Menambahkan 60+ format populer baru dengan validasi struktur nyata (container walk / exact length / footer): Desain/3D/CAD (`glb`, `blend`, `fbx`, `dwg`, `ai`, `eps`, `svg`, `xcf`, `indd`, `cdr`, `kra`, `sketch`, `3mf`, `exr`, `jp2`, `jxl`, `qoi`, `avif`, `orf`, `raf`, `rw2`, `x3f`), Audio/Video Pro (`flv`, `wmv`, `wma`, `aiff`, `mid`, `flp`, `aep`, `wv`, `caf`, `au`, `mpg`, `ts`, `mxf`, `opus`, `m4b`, `3g2`, `f4v`), Database & Forensik (`parquet`, `mdb`, `accdb`, `dbf`, `pst`, `evtx`, `regf`, `wasm`, `dex`, `pcap`, `pcapng`, `exe`, `dll`), serta Dokumen/Font/Arsip (`odt`, `ods`, `odp`, `epub`, `djvu`, `chm`, `vsdx`, `ttf`, `otf`, `woff`, `woff2`, `gz`, `bz2`, `xz`, `zst`, `lz4`, `cab`, `apk`, `jar`).
2. **RAID Reconstructor (`crates/recovery-core/src/raid/mod.rs`, `src/components/RaidPanel.tsx`):**
   - `RaidReader` (strictly read-only `RawReader`) mendukung **RAID 0, RAID 1, RAID 5** (Left/Right Sync/Async + **Degraded Mode 1 disk hilang via XOR parity**), dan **JBOD/NAS**.
   - Terhubung langsung ke `ActiveScanSession::scan_with_reader` melalui `probe_raid` dan `scan_raid_array` di `src-tauri/src/lib.rs`.
3. **BitLocker Recovery Key Unlock (`crates/recovery-core/src/io/bitlocker.rs`, `src/components/DriveOverview.tsx`):**
   - Validasi checksum modulo-11 resmi Microsoft untuk **48-digit BitLocker Recovery Password** (`validate_bitlocker_recovery_key`) + pemanggilan aman `manage-bde.exe -unlock` (`unlock_bitlocker_volume`), terintegrasi langsung di banner BitLocker UI.
4. **Recovery Vault (`crates/recovery-core/src/vault/mod.rs`, `src/components/VaultPanel.tsx`):**
   - Layanan background watcher ringan yang menjaga snapshot terkompresi gzip + SHA-256 untuk folder pilihan user, menandai otomatis file yang terhapus di disk, dan memulihkannya 1-klik dengan verifikasi SHA-256 bit-for-bit.
5. **Verifikasi Akhir:**
   - `cargo test --workspace`: **36/36 passed, 0 warning** (SHA-256 bit-for-bit untuk carver baru, RAID 0 & RAID 5 Degraded XOR, BitLocker checksum, dan Recovery Vault).
   - `npx tsc --noEmit` & `npm run build:exe`: **0 error**, binary terbaru `bin/revivedisk.exe` (**8,56 MB**).


---

## Sesi 5 — 2026-12-17: Rilis v0.3.0 (Audio Repair, AAC Video Track Repair, RAID 6 & RAID 10, Installer v0.3.0)

### Fitur yang Ditambahkan
1. **Audio Repair Engine (`crates/recovery-core/src/repair/audio.rs`):**
   - Perbaikan non-destruktif + verifikasi integritas & SHA-256 untuk **WAV** (buang garbage, validasi `fmt `, selaraskan `block_align`, bangun ulang ukuran `RIFF` & `data`), **MP3** (pertahankan ID3v2/ID3v1, sinkronisasi ulang seluruh frame MPEG-1/2/2.5 Layer III valid sambil membuang korupsi di tengah), dan **FLAC** (validasi `STREAMINFO` & rantai blok metadata, perbaiki flag `last-metadata-block`, selaraskan ke sync frame `0xFFF8/F9`).
   - Terintegrasi ke CLI (`recovery-cli repair-audio`), Tauri (`repair_audio`), `RepairWorkbench.tsx`, dan tombol 1-klik **Ekstrak & Perbaiki File Ini** di `FilePreviewModal.tsx` (`extract_and_repair_entry`).
2. **Track Audio AAC pada Reference Video Repair (`crates/recovery-core/src/repair/video.rs`):**
   - `parse_reference_video` kini turut mengekstrak konfigurasi track audio AAC (`soun` / `mp4a` / `esds`).
   - Pemindaian `mdat` menangkap gap interleaved non-video dan mengekstrak paket AAC (baik ADTS `0xFFFx` maupun raw AAC-LC CPE/SCE) lalu membangun track kedua (`track_id = 2`, `soun`, `smhd`, `stbl`) di dalam atom `moov` hasil perbaikan.
3. **RAID 6 (GF(2^8) Dual-Parity) & RAID 10 (`crates/recovery-core/src/raid/mod.rs`, `src/components/RaidPanel.tsx`):**
   - **RAID 6:** Implementasi aritmetika Galois Field `GF(2^8)` (polinomial primitif `0x11D` standar Linux `mdadm`) untuk pemulihan on-the-fly hingga **2 disk hilang secara bersamaan** (kombinasi data+P, data+Q, maupun 2 data disk lewat solusi sistem persamaan P+Q).
   - **RAID 10:** Stripe of Mirrors (1+0) dengan fallback otomatis antar-pasangan mirror.
   - Seluruh level RAID (0, 1, 5, 6, 10, JBOD) kini aktif penuh di `RaidPanel.tsx`.
4. **Rilis Resmi v0.3.0 (`bin/`):**
   - Bump versi workspace (`Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`, `SettingsModal.tsx`) ke **0.3.0**.
   - Build ulang seluruh artefak rilis: `bin/revivedisk.exe` (8,64 MB), `bin/recovery-cli.exe` (1,47 MB), `bin/ReviveDisk_0.3.0_x64-setup.exe` (2,39 MB), dan `bin/ReviveDisk_0.3.0_x64_en-US.msi` (3,50 MB).

### Verifikasi
- `cargo test --workspace`: **41/41 passed, 0 failed, 0 warning** (termasuk 5 test baru untuk WAV/MP3/FLAC Repair, MP4 Video+AAC Reference Repair, dan SHA-256 bit-for-bit RAID 6 2-disk-hilang & RAID 10).
- `npx tsc --noEmit` & `npm run build:installer`: **0 error**.

### Tambahan Sesi 5 (Lanjutan) — Hybrid Rich Preview & WinPE Bootable USB Creator
1. **Hybrid Rich Preview Engine (`crates/recovery-core/src/preview.rs`, `recover.rs`):**
   - **Native Rust (< 100 KB):** Ekstraksi embedded JPEG resolusi tinggi dari RAW kamera (`CR2`, `CR3`, `NEF`, `ARW`, `DNG`, `ORF`, `RAF`, `RW2`, `PEF`, `SRW`), ekstraksi thumbnail `8BIM` ID 1036/1033 PSD, serta parser ZIP+XML native untuk pratinjau teks/tabel/slide `DOCX`, `XLSX`, `PPTX`, `ODT`, `ODS`, `ODP`.
   - **Sidecar Opsional (FFmpeg & LibreOffice):** `detect_preview_sidecars()` mendeteksi otomatis `tools/ffmpeg.exe` & `soffice.exe` (di sebelah `.exe`, `C:\Program Files\LibreOffice`, atau `PATH`) untuk upgrade otomatis ke pratinjau frame video codec berat (`AVI/MKV/FLV/WMV/MXF/TS/MPG`) dan render PDF Office pixel-perfect.
2. **WinPE Bootable USB Creator (`crates/recovery-core/src/winpe.rs`, `src/components/WinPePanel.tsx`):**
   - Memanfaatkan `Winre.wim` bawaan Windows + `DISM /Mount-Wim` + `bcdboot` untuk menyuntikkan `revivedisk.exe` + `winpeshl.ini` auto-launch tanpa membundel ISO 600 MB.
   - Proteksi keras `validate_usb_target_safety()` memblokir disk internal (`NVMe`/`SATA`/`System`/`Boot`) dan hanya mengizinkan `BusType == "USB"`, disertai mode non-destruktif *Export Folder Staging WinPE*.
3. **Verifikasi & Dampak Ukuran:**
   - `cargo test --workspace`: **45/45 passed, 0 warning**.
   - `npx tsc --noEmit` & `npm run build:installer`: **0 error**.
   - Ukuran `bin/revivedisk.exe` hanya naik **+137 KB** (`8,64 MB -> 8,78 MB`), NSIS Installer `2,43 MB`, MSI Installer `3,55 MB`.


---

## Sesi 6 — 2026-12-17: Audit QA Real End-to-End (`ffmpeg`/`ffprobe`) & 5 Perbaikan Bug Kritis

### Temuan Audit Real & Perbaikan yang Diterapkan
1. **Video Repair (`crates/recovery-core/src/repair/video.rs`):**
   - Memperbaiki bug offset `stco/co64` pada MP4 *faststart* (`ftyp + moov + mdat`) + leading garbage dengan mengurangkan `leading_garbage` saat menghitung `orig_mdat_data_start` (`ffmpeg` decode kini **PASS 0 error**).
   - Menambahkan `validate_rebuilt_mp4_bitstream()` untuk memverifikasi NAL unit H.264/H.265 nyata pada chunk #0 & >=90% chunk sampel di `mdat` — menghilangkan false-positive `[OK]` saat `mdat` tertimpa; otomatis mencoba menyelamatkan frame utuh atau jujur melapor `Corrupted`.
   - Memperketat batas ukuran frame raw AAC-LC berdasarkan `stsz` track audio referensi agar tidak menggabungkan 2 frame AAC ke dalam 1 sampel (menghilangkan error DTS audio pada mode referensi).
2. **Validator MP3 & UX RecoveryDialog (`crates/recovery-core/src/validator.rs`, `src/components/RecoveryDialog.tsx`):**
   - Menambahkan `has_valid_mp3_frame_sync()` + toleransi leading zero padding & RIFF/WAVE MP3 agar file MP3 valid tidak salah dicap `Corrupted`.
   - Mengubah banner hasil di `RecoveryDialog.tsx` menjadi amber peringatan saat `recovered_count === 0` serta menambahkan tombol **Pulihkan Paksa** agar pengguna dapat langsung mengekstrak file yang dilewati tanpa menutup dialog.
3. **Kalkulasi Tanggal Data Paling Lama (`crates/recovery-core/src/fs/ntfs/mft.rs`, `crates/recovery-core/src/recover.rs`):**
   - Membaca `mft_changed` (offset 16..24 `$STANDARD_INFORMATION`) dan memakai `max(created_unix, modified_unix)` di `compute_scan_date_stats()` sehingga file hasil ekstrak/installer dengan *Date Modified* lawas (mis. 2006) tidak diklaim sebagai data terhapus tahun 2006 pada storage baru.
4. **NTFS Recycle Bin Orphan (`crates/recovery-core/src/fs/ntfs/mod.rs`):**
   - Menambahkan `recycle_i_by_suffix` sebagai fallback sehingga file `$Rxxxxxx.ext` tetap memperoleh nama aslinya dari `$Ixxxxxx.ext` meskipun folder induk `$Recycle.Bin\S-1-5-...` terhapus/orphan.
5. **FLAC Carver & Audio Repair (`crates/recovery-core/src/carver/mod.rs`, `crates/recovery-core/src/repair/audio.rs`):**
   - Memperbaiki `measure_flac` agar berhenti segera saat menemui 1024 byte nol berturut-turut (tidak lagi menelan file DOCX/PDF di belakangnya; Deep Scan 10/10 file nyata kini **100% EXACT SHA-256 & playable**).
   - Menambahkan validasi CRC-16 (poly `0x8005` RFC 9639) di `repair_flac_bytes` untuk memangkas frame akhir yang terpotong + membersihkan `total_samples`/MD5 `STREAMINFO` (`ffmpeg` decode **0 error**).
