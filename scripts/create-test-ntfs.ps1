<#
.SYNOPSIS
    Membuat Virtual Hard Disk (.vhd) NTFS asli yang diformat oleh Windows,
    mengisi file uji coba, mencatat SHA-256 aslinya, lalu menghapus permanen file tersebut
    untuk menguji ReviveDisk secara 100% nyata dan aman (tanpa menyentuh drive utama).
.NOTES
    Jalankan PowerShell sebagai Administrator:
    powershell -ExecutionPolicy Bypass -File .\scripts\create-test-ntfs.ps1
#>
param(
    [string]$OutputDir = "$PSScriptRoot\..\test-fixtures"
)

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Error "Skrip ini memerlukan PowerShell Administrator untuk mount/format Virtual Disk (.vhd) Windows."
    exit 1
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$vhdPath = Join-Path (Resolve-Path $OutputDir) "windows-real-ntfs-test.vhd"
$manifestPath = Join-Path (Resolve-Path $OutputDir) "expected-hashes.json"

if (Test-Path $vhdPath) {
    Remove-Item -Force $vhdPath
}

Write-Host "[1/6] Membuat fixed VHD 32 MB di $vhdPath ..."
$dpCreate = @"
create vdisk file="$vhdPath" maximum=32 type=fixed
attach vdisk
create partition primary
format fs=ntfs quick label="ReviveTest"
assign letter=R
"@
$dpCreate | diskpart | Out-Null
Start-Sleep -Seconds 2

# Catat status NTFS TRIM (DisableDeleteNotify) agar bisa dikembalikan persis seperti semula di blok finally
$trimQueryOut = (fsutil behavior query DisableDeleteNotify NTFS) -join "`n"
$wasTrimActive = $trimQueryOut -match "=\s*0\b"

try {
    Write-Host "[2/6] Menulis file uji coba ke R:\ ..."
    $docsDir = "R:\DokumenKerja\Laporan2026"
    $mediaDir = "R:\Foto"
    New-Item -ItemType Directory -Force -Path $docsDir, $mediaDir | Out-Null

    $f1 = Join-Path $docsDir "ringkasan_proyek.txt"
    $f2 = Join-Path $docsDir "data_besar.bin"
    $f3 = Join-Path $mediaDir "catatan_rahasia.json"

    Set-Content -Path $f1 -Encoding UTF8 -Value "ReviveDisk Real Windows NTFS Test`nBaris kedua: file resident kecil untuk verifikasi MFT."

    # 128 KB non-resident file spanning multiple clusters
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $bytes = New-Object byte[] (128 * 1024)
    $rng.GetBytes($bytes)
    [System.IO.File]::WriteAllBytes($f2, $bytes)

    $jsonPayload = @{
        project = "ReviveDisk"
        status = "deleted_for_real_ntfs_test"
        timestamp = (Get-Date).ToString("o")
        items = 1..200
    } | ConvertTo-Json -Depth 4
    Set-Content -Path $f3 -Encoding UTF8 -Value $jsonPayload

    Write-Host "[3/6] Menghitung SHA-256 file asli sebelum dihapus..."
    $hashes = @()
    foreach ($file in @($f1, $f2, $f3)) {
        $h = Get-FileHash -Algorithm SHA256 -Path $file
        $hashes += [PSCustomObject]@{
            name = (Split-Path $file -Leaf)
            relative_path = $file.Substring(2)
            size = (Get-Item $file).Length
            sha256 = $h.Hash.ToLowerInvariant()
        }
    }
    $hashes | ConvertTo-Json -Depth 4 | Set-Content -Path $manifestPath -Encoding UTF8

    Write-Host "[4/6] Flush write-cache Windows ke sektor fisik VHD (memastikan data non-resident tertulis penuh)..."
    Write-VolumeCache -DriveLetter R
    Start-Sleep -Seconds 1

    # Nonaktifkan TRIM/UNMAP sementara (hanya saat Remove-Item uji coba, dikembalikan otomatis di finally)
    # agar perilaku VHD menyerupai HDD / flashdisk / media non-TRIM dan cluster data tetap utuh di sektor VHD
    if ($wasTrimActive) {
        fsutil behavior set DisableDeleteNotify NTFS 1 | Out-Null
    }

    Write-Host "[5/6] Menghapus permanen seluruh file uji coba..."
    Remove-Item -Force $f1, $f2, $f3
    Write-VolumeCache -DriveLetter R
    Start-Sleep -Seconds 1
}
finally {
    if ($wasTrimActive) {
        fsutil behavior set DisableDeleteNotify NTFS 0 | Out-Null
    }
    Write-Host "[6/6] Melepas (detach) VHD..."
    $dpDetach = @"
select vdisk file="$vhdPath"
detach vdisk
"@
    $dpDetach | diskpart | Out-Null
}

Write-Host "`nSelesai!"
Write-Host "Disk Image NTFS asli: $vhdPath"
Write-Host "Manifest SHA-256    : $manifestPath"
Write-Host "Sekarang buka file .vhd tersebut di ReviveDisk dan bandingkan hasil SHA-256 recovery!"
