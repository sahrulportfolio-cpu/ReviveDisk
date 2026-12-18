# Roadmap & Arsitektur: ReviveDisk (Rust + Tauri v2)

Dokumen ini adalah salinan resmi roadmap proyek yang disetujui pada awal pengembangan.

## 1. Arsitektur Modular (Cargo Workspace)
- `crates/recovery-core` — *Pure Rust recovery engine* (Raw Disk I/O Windows & `.img`/`.vhd`, MBR/GPT partition detector, NTFS/FAT32/exFAT parsers, Deep Scan File Carver, Byte-to-Byte Imager, Safety Guards).
- `crates/recovery-cli` — CLI untuk diagnostik cepat, otomasi, dan verifikasi SHA-256.
- `src-tauri` + `src/` — Aplikasi desktop Tauri v2 + React + TypeScript + Tailwind CSS v4.

## 2. Prinsip Keamanan
1. **Strict Read-Only** pada drive sumber (`GENERIC_READ` saja).
2. **Same-Drive Write Blocker** saat menyimpan file hasil recovery maupun disk backup.
3. **SSD TRIM Detection** untuk peringatan transparan kepada pengguna.
4. **Verifikasi SHA-256 bit-for-bit** pada setiap pengujian recovery.

## 3. Fase Pengembangan
- **Fase 0 — Environment & Scaffold:** Rust, MSVC Build Tools, Cargo workspace, Tauri v2, skrip test fixture. *(Selesai)*
- **Fase 1 — Raw Disk Reader & Deteksi Drive:** Win32 `CreateFileW`, sector-aligned reads, SSD/TRIM detection, `.img`/`.vhd`, MBR/GPT. *(Selesai)*
- **Fase 2 — NTFS MFT Quick Scan:** BPB, `$MFT` terfragmentasi, USA fixup, `$FILE_NAME` long name & folder tree, resident & non-resident data runs, `$Bitmap` recovery health. *(Selesai)*
- **Fase 3 — FAT32 & exFAT:** Rekonstruksi LFN terhapus (`0xE5`), exFAT (`0x05`/`0x40`/`0x41`), evaluasi alokasi cluster. *(Selesai)*
- **Fase 4 — Deep Scan (*File Carving*) & Preview:** Carver tervalidasi struktur (PNG, JPG, BMP, WebP, GIF, PDF, Office/ZIP, MP4/MOV, WAV/AVI, SQLite, 7z) + Safe Preview (Gambar/Teks/Hex). *(Fondasi selesai; ekspansi format RAW/audio/video + multithreading + Pause/Resume + deduplikasi Quick+Deep pada iterasi berikutnya)*
- **Fase 5 — Fitur Pro & Packaging:** Byte-to-Byte Disk Backup `.img` *(Selesai)*; Save/Load sesi scan, Lost Partition Search, Folder Tree View + Virtualized List, UAC Relaunch, dan Installer MSI/NSIS *(Backlog aktif)*.
