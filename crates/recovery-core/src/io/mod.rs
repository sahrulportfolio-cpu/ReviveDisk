pub mod bitlocker;
pub mod partition;
pub mod safety;
pub mod smart;
#[cfg(windows)]
pub mod windows;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::error::{RecoveryError, Result};
use crate::types::{MediaType, VolumeInfo};

/// Thread-safe, strictly READ-ONLY random-access reader over a disk, volume, or disk image.
pub trait RawReader: Send + Sync {
    /// Reads up to `buf.len()` bytes starting at exact byte `offset`.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize>;

    /// Reads exact `buf.len()` bytes at `offset` or errors on unexpected EOF.
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let mut total = 0;
        while total < buf.len() {
            let n = self.read_at(offset + total as u64, &mut buf[total..])?;
            if n == 0 {
                return Err(RecoveryError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!(
                        "EOF tak terduga pada offset {} (terbaca {} dari {} byte)",
                        offset,
                        total,
                        buf.len()
                    ),
                )));
            }
            total += n;
        }
        Ok(())
    }

    fn size(&self) -> u64;
    fn sector_size(&self) -> u32;
}

/// View into a sub-region (partition) of a larger RawReader.
pub struct SubRegionReader {
    inner: Arc<dyn RawReader>,
    base_offset: u64,
    length: u64,
}

impl SubRegionReader {
    pub fn new(inner: Arc<dyn RawReader>, base_offset: u64, length: u64) -> Self {
        Self {
            inner,
            base_offset,
            length,
        }
    }
}

impl RawReader for SubRegionReader {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        if offset >= self.length {
            return Ok(0);
        }
        let max_len = (self.length - offset).min(buf.len() as u64) as usize;
        self.inner
            .read_at(self.base_offset + offset, &mut buf[..max_len])
    }

    fn size(&self) -> u64 {
        self.length
    }

    fn sector_size(&self) -> u32 {
        self.inner.sector_size()
    }
}

/// Read-only reader for local raw disk images (`.img`, `.dd`, `.raw`, fixed `.vhd`).
pub struct ImageFileReader {
    file: Mutex<File>,
    size: u64,
    sector_size: u32,
}

impl ImageFileReader {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            file: Mutex::new(file),
            size,
            sector_size: 512,
        })
    }
}

impl RawReader for ImageFileReader {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        if offset >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let mut guard = self.file.lock().unwrap();
        guard.seek(SeekFrom::Start(offset))?;
        let max_len = (self.size - offset).min(buf.len() as u64) as usize;
        let n = guard.read(&mut buf[..max_len])?;
        Ok(n)
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn sector_size(&self) -> u32 {
        self.sector_size
    }
}

/// Opens either a Windows raw device/volume (`\\.\D:`, `\\.\PhysicalDrive0`) or a local disk image file.
pub fn open_source_reader(device_path: &str) -> Result<Arc<dyn RawReader>> {
    #[cfg(windows)]
    if device_path.starts_with(r"\\.\") || device_path.starts_with(r"\\?\") {
        let reader = windows::WindowsRawReader::open(device_path)?;
        return Ok(Arc::new(reader));
    }

    let reader = ImageFileReader::open(Path::new(device_path))?;
    Ok(Arc::new(reader))
}

/// Inspects a local disk image file (`.img`, `.raw`, `.vhd`, `.dd`) and returns a `VolumeInfo` card for UI/CLI.
pub fn inspect_disk_image(path: &Path) -> Result<VolumeInfo> {
    let reader = ImageFileReader::open(path)?;
    let size = reader.size();
    let partitions = partition::detect_partitions(&reader)?;
    let fs = partitions
        .iter()
        .find(|p| {
            matches!(
                p.fs_hint.as_str(),
                "NTFS" | "FAT32" | "exFAT" | "ext4" | "HFS+" | "APFS" | "ReFS" | "BitLocker"
            )
        })
        .or_else(|| partitions.first())
        .map(|p| p.fs_hint.clone())
        .unwrap_or_else(|| "RAW / Unknown".to_string());

    let bitlocker = bitlocker::inspect_bitlocker_volume(&reader, 0).or_else(|| {
        partitions
            .iter()
            .find(|p| p.fs_hint == "BitLocker")
            .and_then(|p| bitlocker::inspect_bitlocker_volume(&reader, p.offset_bytes))
    });

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());

    Ok(VolumeInfo {
        id: format!("img:{}", path.display()),
        display_name: file_name.clone(),
        device_path: path.display().to_string(),
        mount_point: None,
        label: format!("Disk Image ({file_name})"),
        file_system: fs,
        total_bytes: size,
        free_bytes: 0,
        media_type: MediaType::DiskImage,
        trim_enabled: None,
        is_system_drive: false,
        requires_admin: false,
        physical_disk_index: None,
        sector_size: 512,
        is_bitlocker: bitlocker.is_some(),
        bitlocker_info: bitlocker.map(|b| b.description),
    })
}

pub fn list_system_volumes() -> Vec<VolumeInfo> {
    #[cfg(windows)]
    {
        windows::enumerate_volumes()
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

pub fn is_running_as_admin() -> bool {
    #[cfg(windows)]
    {
        windows::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn relaunch_as_admin() -> Result<()> {
    #[cfg(windows)]
    {
        windows::relaunch_elevated()
    }
    #[cfg(not(windows))]
    {
        Err(RecoveryError::InvalidStructure(
            "UAC elevation hanya tersedia di Windows".into(),
        ))
    }
}

pub fn open_folder_in_explorer(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}
