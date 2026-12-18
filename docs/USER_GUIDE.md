# Panduan Penggunaan ReviveDisk v1.2.0

![ReviveDisk — Drives & Locations](screenshots/cover-drives.jpg)

Panduan praktis langkah demi langkah untuk menggunakan seluruh fitur **ReviveDisk** secara aman dan maksimal.

---

## 1. Instalasi & Menjalankan Aplikasi

1. Pilih salah satu paket dari halaman GitHub Releases:
   - **NSIS Installer (`ReviveDisk_1.2.0_x64-setup.exe`)** — paling praktis untuk pemasangan di Windows.
   - **MSI Installer (`ReviveDisk_1.2.0_x64_en-US.msi`)** — cocok untuk pemasangan standar Windows/enterprise.
   - **Portable (`revivedisk.exe`)** — langsung jalan tanpa instalasi.
   - **CLI (`recovery-cli.exe`)** — untuk otomasi dan pengujian lewat PowerShell/CMD.
2. Saat `revivedisk.exe` dibuka, Windows otomatis menampilkan dialog **User Account Control (UAC)**. Klik **Yes** agar ReviveDisk memperoleh akses baca mentah (*read-only*) ke seluruh partisi & sensor S.M.A.R.T.
3. Untuk mengganti bahasa antarmuka, klik tombol bendera di pojok kanan atas (**English, Bahasa Indonesia, 한국어, 简体中文, Español, Русский**), atau buka **Settings → General**.

> **Penting:** Jangan pernah menyimpan file hasil pemulihan atau file backup `.img` ke drive yang sama dengan drive sumber yang sedang dipulihkan.

---

## 2. Memulihkan File Terhapus

### A. Pilih Drive atau Lokasi Spesifik
- **Detected drives:** Klik kartu partisi (`C:`, `D:`, `E:`, USB, SD card) yang ingin dipindai. Indikator suhu S.M.A.R.T. dan status **TRIM active** (untuk SSD) akan tampil langsung di kartu.
- **Specify a location:** Gunakan pintasan cepat untuk memfokuskan hasil scan pada **Recycle Bin**, **Desktop**, **Documents**, atau folder tertentu (**Select Folder**).
- **Disk Images:** Jika Anda memiliki image `.img`, `.vhd`, `.dd`, atau `.raw`, buka lewat menu **Disk Images** di sidebar kiri.

### B. Pilih Mode Pemindaian
| Mode | Kapan Digunakan | Keunggulan |
|---|---|---|
| **Full Scan (Combined)** | Pilihan terbaik untuk sebagian besar kasus | Menggabungkan Quick Scan + Deep Scan khusus ruang kosong (*unallocated-only*) tanpa duplikat |
| **Quick Scan** | File baru saja terhapus | Paling cepat, memulihkan nama & struktur folder asli dari `$MFT` / direktori |
| **Deep Scan** | Partisi sudah terformat / RAW / metadata hilang | Memindai ruang kosong dengan 85+ format tervalidasi + *Smart Metadata Naming* |
| **Camera** | Kartu SD kamera / video terfragmentasi | Merangkai ulang atom `ftyp`/`mdat`/`moov` MP4/MOV yang terpisah |

![Deep Scan in Progress](screenshots/deep-scan-progress.png)

### C. Kontrol Scan & Simpan Sesi
- Anda dapat menekan **Pause** (penggunaan CPU turun ke 0%), **Resume**, atau **Cancel** kapan saja.
- Setelah scan selesai, gunakan **Save Session (`.rdscan`)** agar hasil pemindaian drive besar bisa dibuka kembali lewat **Load session (`.rdscan`)** tanpa perlu memindai ulang.

### D. Filter, Pratinjau, dan Recovery
1. Gunakan tab kategori (*Personal*, *Pictures*, *Videos*, *Documents*, *Audio*, *Archives*) atau **Folder Structure** di panel kiri.
2. Aktifkan filter **Hide corrupted/TRIM** dan **Hide system files** (aktif secara default) agar hanya file pribadi yang layak pulih yang tampil.
3. Gunakan **Date Filter** untuk menyaring berdasarkan tanggal file paling lama hingga terbaru.
4. Klik ikon **mata (Preview)** untuk memeriksa gambar, RAW kamera, PSD, dokumen Office, PDF, audio, teks, Hex, atau memutar video MP4/MOV/WebM langsung dari memori.
5. Centang file yang diinginkan → klik **Recover** → pilih **drive tujuan yang berbeda** → aktifkan **Only recover verified intact files** agar tidak menghasilkan file rusak.

---

## 3. Menggunakan Alat Perbaikan (Repair Tools)

### Video & Audio Repair
1. Buka menu **Video Repair** di sidebar kiri.
2. Pilih file yang rusak (`MP4`, `MOV`, `M4V`, `3GP`, `AVI`, `WAV`, `MP3`, atau `FLAC`).
3. Khusus `MP4`/`MOV`/`M4V`/`3GP`, sangat disarankan menambahkan **1 video referensi sehat** dari kamera/HP yang sama agar konfigurasi codec H.264/H.265 dan track audio AAC dapat direkonstruksi penuh. (Untuk file dengan SPS/PPS inline, mode otomatis tanpa referensi juga didukung.)
4. Klik tombol **Repair** dan pilih lokasi output baru (file asli tidak pernah diubah).

### Document & Photo Repair
1. Buka menu **Document Repair**.
2. Pilih file rusak (`PDF`, `DOCX`, `XLSX`, `PPTX`, `ZIP`, `ODT`, `EPUB`, `JPEG`, `PNG`, `JSON`, `XML`, `CSV`, atau `TXT`).
3. Klik tombol **Repair** untuk membangun ulang struktur (`xref`/`%%EOF` PDF, Central Directory/EOCD + auto-balance XML pada DOCX/XLSX, `EOI` JPEG, CRC-32 & `IEND` PNG).

> Anda juga dapat memperbaiki file langsung dari hasil scan melalui tombol **Extract & Repair This File** di jendela pratinjau.

---

## 4. Alat Lanjutan

### Disk Health (S.M.A.R.T. Monitor)
![Disk Health S.M.A.R.T. Monitor](screenshots/disk-health-smart.jpg)

Membaca suhu, usia/aus NAND SSD, total jam menyala (*Power-On Hours*), bad/pending sectors, dan media integrity errors dari seluruh disk fisik secara real-time. Klik **View S.M.A.R.T. attribute details** untuk memeriksa tabel atribut lengkap.

### Recovery Vault
1. Buka **Recovery Vault** → klik **Add Folder** untuk menambahkan folder penting (mis. Dokumen kerja/kuliah).
2. Aktifkan penjaga Vault. File yang tersimpan di folder tersebut dicadangkan secara terkompresi (deduplikasi SHA-256).
3. Jika file tidak sengaja terhapus (bahkan pada SSD dengan TRIM aktif), filter **Deleted only** lalu klik **Restore**.

### RAID Reconstructor
1. Buka **RAID Reconstructor**, pilih level (**RAID 0, RAID 1, RAID 5, RAID 6, RAID 10, JBOD**), stripe size, dan parity layout.
2. Tambahkan disk/image anggota sesuai urutan. Gunakan **Add Missing Slot** untuk mode *degraded* (hingga 1 disk hilang pada RAID 5 atau 2 disk hilang pada RAID 6).
3. Klik **Probe** untuk memverifikasi partisi virtual, lalu **Scan**.

### Lost Partitions
Pilih disk atau image yang tabel partisinya hilang/terformat → klik **Search Lost Partitions** → setelah partisi ditemukan (termasuk lewat backup boot sector NTFS/FAT32), klik **Scan** pada partisi tersebut.

### Disk Backup (`.img`)
Jika drive mulai menunjukkan bad sector atau peringatan S.M.A.R.T., buat klona sektor mentah ke drive lain yang lebih besar dengan menu **Disk Backup (`.img`)**. Recovery selanjutnya dapat dijalankan dengan aman dari file `.img` tersebut.

### Bootable USB (WinPE)
Gunakan menu **Bootable USB (WinPE)** untuk membuat flashdisk pemulihan darurat berbasis `Winre.wim` bawaan Windows (atau pilih **Export Folder** untuk mode non-destruktif). Disk internal/sistem secara keras diblokir agar tidak mungkin terformat.

---

## 5. Penggunaan CLI (`recovery-cli.exe`)

```powershell
# Menampilkan daftar drive & status TRIM/BitLocker
.\recovery-cli.exe drives

# Menampilkan kesehatan S.M.A.R.T. seluruh disk fisik
.\recovery-cli.exe smart

# Mencari partisi hilang pada disk image
.\recovery-cli.exe lost-partitions D:\path\disk.img

# Scan & pulihkan (Quick / Deep / Combined / Camera)
.\recovery-cli.exe scan D:\path\disk.img --combined --recover-to E:\Recovered

# Membuat backup byte-to-byte (.img)
.\recovery-cli.exe backup-image \\.\D: E:\Backup\drive_d.img

# Perbaikan video, audio, dan dokumen
.\recovery-cli.exe repair-video rusak.mp4 --reference sehat.mp4 --output hasil.mp4
.\recovery-cli.exe repair-audio rusak.mp3 --output hasil.mp3
.\recovery-cli.exe repair-doc rusak.docx --output hasil.docx
```
