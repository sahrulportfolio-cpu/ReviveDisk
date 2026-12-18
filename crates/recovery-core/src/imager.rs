use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::control::ScanControl;
use crate::error::Result;
use crate::io::open_source_reader;
use crate::io::safety::validate_destination_safe;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageProgress {
    pub bytes_copied: u64,
    pub total_bytes: u64,
    pub bad_sectors: u64,
    pub percent: f32,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageReport {
    pub source_path: String,
    pub output_path: String,
    pub bytes_copied: u64,
    pub bad_sectors: u64,
    pub elapsed_ms: u64,
}

/// Creates a strictly READ-ONLY byte-to-byte raw `.img` backup of a volume or disk.
/// If a large read encounters a failing/bad sector, automatically falls back to sector-level
/// reads, retries up to 2 times, and zero-fills unreadable sectors so the backup completes safely.
pub fn create_disk_image<F>(
    source_device_path: &str,
    source_mount_point: Option<&str>,
    is_source_image: bool,
    output_path: &Path,
    control: &ScanControl,
    mut on_progress: F,
) -> Result<ImageReport>
where
    F: FnMut(ImageProgress),
{
    let dest_parent = output_path.parent().unwrap_or_else(|| Path::new("."));
    validate_destination_safe(
        source_device_path,
        source_mount_point,
        is_source_image,
        dest_parent,
    )?;

    let reader = open_source_reader(source_device_path)?;
    let total_bytes = reader.size();
    let sector_size = reader.sector_size().max(512) as usize;

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let out_file = File::create(output_path)?;
    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, out_file);

    let start = Instant::now();
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    let mut chunk_buf = vec![0u8; CHUNK_SIZE];
    let mut sec_buf = vec![0u8; sector_size];
    let zero_sec = vec![0u8; sector_size];

    let mut pos = 0u64;
    let mut bad_sectors = 0u64;
    let mut last_report = 0u64;

    while pos < total_bytes {
        control.check()?;

        let want = (total_bytes - pos).min(CHUNK_SIZE as u64) as usize;
        match reader.read_at(pos, &mut chunk_buf[..want]) {
            Ok(0) => break,
            Ok(n) => {
                writer.write_all(&chunk_buf[..n])?;
                pos += n as u64;
            }
            Err(_) => {
                // Bad sector fallback: step sector-by-sector with retry so we salvage maximum data
                let mut offset_in_chunk = 0usize;
                while offset_in_chunk < want {
                    control.check()?;
                    let step = (want - offset_in_chunk).min(sector_size);
                    let sec_off = pos + offset_in_chunk as u64;
                    let mut read_ok = false;
                    for _retry in 0..2 {
                        if let Ok(n) = reader.read_at(sec_off, &mut sec_buf[..step]) {
                            if n == step {
                                writer.write_all(&sec_buf[..step])?;
                                read_ok = true;
                                break;
                            }
                        }
                    }
                    if !read_ok {
                        bad_sectors += 1;
                        writer.write_all(&zero_sec[..step])?;
                    }
                    offset_in_chunk += step;
                }
                pos += want as u64;
            }
        }

        if pos.saturating_sub(last_report) >= 16 * 1024 * 1024 || pos >= total_bytes {
            last_report = pos;
            let pct = if total_bytes > 0 {
                ((pos as f64 / total_bytes as f64) * 100.0).min(100.0) as f32
            } else {
                100.0
            };
            on_progress(ImageProgress {
                bytes_copied: pos,
                total_bytes,
                bad_sectors,
                percent: pct,
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
    }

    writer.flush()?;

    Ok(ImageReport {
        source_path: source_device_path.to_string(),
        output_path: output_path.display().to_string(),
        bytes_copied: pos,
        bad_sectors,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
