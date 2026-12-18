<#
.SYNOPSIS
    Uji End-to-End (E2E) otomatis ReviveDisk pada Virtual Hard Disk (.vhd) NTFS asli yang dibuat
    & diformat langsung oleh Windows! Memverifikasi bahwa setiap file yang dihapus permanen berhasil
    dipulihkan dengan SHA-256 100% identik bit-for-bit.
.NOTES
    Jalankan di PowerShell sebagai Administrator:
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-real-ntfs-vhd.ps1
#>
param(
    [string]$FixturesDir = "$PSScriptRoot\..\test-fixtures",
    [string]$CliExe = "$PSScriptRoot\..\bin\recovery-cli.exe"
)

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Error "Skrip ini memerlukan PowerShell Administrator untuk membuat/mount VHD NTFS asli via diskpart."
    exit 1
}

if (-not (Test-Path $CliExe)) {
    Write-Error "Binary CLI tidak ditemukan di $CliExe. Jalankan build release terlebih dahulu."
    exit 1
}

Write-Host "=== [Step 1/3] Membuat VHD NTFS Windows Asli & Menghapus File Uji ===" -ForegroundColor Cyan
& "$PSScriptRoot\create-test-ntfs.ps1" -OutputDir $FixturesDir
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$vhdPath = Join-Path (Resolve-Path $FixturesDir) "windows-real-ntfs-test.vhd"
$manifestPath = Join-Path (Resolve-Path $FixturesDir) "expected-hashes.json"
$recoverDir = Join-Path (Resolve-Path $FixturesDir) "recovered-real-ntfs"

if (Test-Path $recoverDir) {
    Remove-Item -Recurse -Force $recoverDir
}

Write-Host "`n=== [Step 2/3] Menjalankan ReviveDisk CLI (Quick Scan + Recovery) ===" -ForegroundColor Cyan
& $CliExe scan $vhdPath --recover-to $recoverDir
if ($LASTEXITCODE -ne 0) {
    Write-Error "recovery-cli.exe gagal saat memindai $vhdPath"
    exit $LASTEXITCODE
}

Write-Host "`n=== [Step 3/3] Memverifikasi SHA-256 Bit-for-Bit ===" -ForegroundColor Cyan
$expected = Get-Content -Path $manifestPath -Raw | ConvertFrom-Json
$passed = 0
$failed = 0

foreach ($item in $expected) {
    $rel = $item.relative_path.TrimStart('\')
    $candidate = Join-Path $recoverDir $rel
    if (-not (Test-Path $candidate)) {
        # Fallback search by filename in recovered folder
        $found = Get-ChildItem -Path $recoverDir -Recurse -Filter $item.name -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($found) { $candidate = $found.FullName }
    }

    if (-not (Test-Path $candidate)) {
        Write-Host "  [FAIL] $($item.name) tidak ditemukan di folder recovery!" -ForegroundColor Red
        $failed++
        continue
    }

    $actualHash = (Get-FileHash -Algorithm SHA256 -Path $candidate).Hash.ToLowerInvariant()
    if ($actualHash -eq $item.sha256) {
        Write-Host "  [PASS] $($item.name) ($($item.size) B) — SHA-256 100% IDENTIK ($actualHash)" -ForegroundColor Green
        $passed++
    } else {
        Write-Host "  [FAIL] $($item.name) — SHA-256 TIDAK COCOK!" -ForegroundColor Red
        Write-Host "         Expected: $($item.sha256)" -ForegroundColor Yellow
        Write-Host "         Actual  : $actualHash" -ForegroundColor Yellow
        $failed++
    }
}

Write-Host "`nRingkasan E2E VHD NTFS Windows Asli: $passed lolos, $failed gagal." -ForegroundColor Cyan
if ($failed -gt 0) { exit 1 }
exit 0
