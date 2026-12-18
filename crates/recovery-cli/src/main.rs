use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use recovery_core::{
    create_disk_image, is_running_as_admin, list_disk_smart_reports, list_system_volumes,
    open_source_reader, repair_audio_file, repair_document_file, repair_video_file,
    search_lost_partitions,
    write_sample_ntfs_image, ActiveScanSession, ScanControl, ScanMode,
};

#[derive(Parser)]
#[command(name = "recovery-cli", about = "ReviveDisk CLI — Real Windows Data Recovery Engine")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List all Windows volumes and hardware info (SSD/HDD/TRIM/Admin status)
    Drives,
    /// Generate a valid 1 MiB NTFS test disk image with real deleted files & expected SHA-256
    CreateSample {
        /// Output .img file path
        output: PathBuf,
    },
    /// Create a safe byte-to-byte raw .img backup of a volume or disk (with bad-sector skip)
    BackupImage {
        /// Source volume (`\\.\D:`) or disk image
        source: String,
        /// Destination `.img` file path (must be on a different drive!)
        output: PathBuf,
    },
    /// Search a disk or image for lost/deleted NTFS, FAT32, and exFAT partitions
    LostPartitions {
        /// Device path (`\\.\PhysicalDrive1`) or disk image file
        source: String,
    },
    /// Check S.M.A.R.T. disk health, temperature, wear level, and bad sectors for all physical disks
    Smart,
    /// Repair a corrupted video file (MP4/MOV/M4V/3GP/AVI), optionally using a healthy reference video
    RepairVideo {
        /// Corrupted video file path
        input: PathBuf,
        /// Destination path for repaired video (must differ from input)
        #[arg(long, short)]
        output: PathBuf,
        /// Optional healthy reference video recorded from the same camera/phone
        #[arg(long, short)]
        reference: Option<PathBuf>,
    },
    /// Repair a corrupted document, archive, or photo (PDF, DOCX, XLSX, PPTX, ZIP, JPG, PNG, JSON, XML, TXT)
    RepairDoc {
        /// Corrupted document/photo file path
        input: PathBuf,
        /// Destination path for repaired file (must differ from input)
        #[arg(long, short)]
        output: PathBuf,
    },
    /// Repair a corrupted audio file (WAV, MP3, FLAC)
    RepairAudio {
        /// Corrupted audio file path
        input: PathBuf,
        /// Destination path for repaired audio file (must differ from input)
        #[arg(long, short)]
        output: PathBuf,
    },
    /// Scan a volume (e.g. `\\.\D:`) or raw disk image (`.img`/`.vhd`)
    Scan {
        /// Device path (`\\.\D:`) or path to disk image file
        source: String,
        /// Use Deep Scan (sector-by-sector file carving) instead of Quick Scan
        #[arg(long, default_value_t = false)]
        deep: bool,
        /// Use Combined Scan (Quick + Deep with deduplication)
        #[arg(long, default_value_t = false)]
        combined: bool,
        /// Use Advanced Camera Recovery (fragmented MP4/MOV video reconstruction)
        #[arg(long, default_value_t = false)]
        camera: bool,
        /// Show only deleted files
        #[arg(long, default_value_t = true)]
        deleted_only: bool,
        /// Allow recovering files flagged as corrupt/zeroed
        #[arg(long, default_value_t = false)]
        allow_corrupt: bool,
        /// Recover all matching deleted files to this destination directory
        #[arg(long)]
        recover_to: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Drives => {
            println!("Running as Administrator: {}", is_running_as_admin());
            println!(
                "{:<12} {:<10} {:<10} {:<10} {:<8} {:<10}",
                "Device", "FS", "Media", "TRIM", "Admin?", "Label"
            );
            println!("{}", "-".repeat(72));
            for v in list_system_volumes() {
                let trim = match v.trim_enabled {
                    Some(true) => "ON",
                    Some(false) => "OFF",
                    None => "-",
                };
                println!(
                    "{:<12} {:<10} {:<10?} {:<10} {:<8} {}",
                    v.device_path,
                    v.file_system,
                    v.media_type,
                    trim,
                    if v.requires_admin { "Need" } else { "OK" },
                    v.display_name
                );
            }
        }
        Commands::CreateSample { output } => {
            let manifests = write_sample_ntfs_image(&output)?;
            println!("Sample NTFS image created at: {}", output.display());
            println!("Expected deleted files & SHA-256:");
            for m in &manifests {
                println!(
                    "  {:<22} ({:>6} B, chance={:<6}) SHA-256: {}",
                    m.name, m.size, m.expected_chance, m.sha256
                );
            }
        }
        Commands::BackupImage { source, output } => {
            let is_image = !(source.starts_with(r"\\.\") || source.starts_with(r"\\?\"));
            let control = ScanControl::new();
            let report = create_disk_image(&source, None, is_image, &output, &control, |p| {
                eprintln!(
                    "[{:5.1}%] {:.1} / {:.1} MB (bad sectors: {})",
                    p.percent,
                    p.bytes_copied as f64 / (1024.0 * 1024.0),
                    p.total_bytes as f64 / (1024.0 * 1024.0),
                    p.bad_sectors
                );
            })?;
            println!(
                "Backup selesai: {} bytes disalin ke {} (bad sectors: {}, {} ms)",
                report.bytes_copied, report.output_path, report.bad_sectors, report.elapsed_ms
            );
        }
        Commands::LostPartitions { source } => {
            let reader = open_source_reader(&source)?;
            let control = ScanControl::new();
            let parts = search_lost_partitions(reader.as_ref(), &control, |p| {
                eprintln!("[{:5.1}%] {}", p.percent, p.phase);
            })?;
            println!("\nFound {} partitions:", parts.len());
            for (i, p) in parts.iter().enumerate() {
                println!(
                    "  #{} {:<6} offset={} len={} B via_backup={} active={}",
                    i + 1,
                    p.fs_type,
                    p.offset_bytes,
                    p.length_bytes,
                    p.via_backup_boot,
                    p.is_listed_in_table
                );
            }
        }
        Commands::Smart => {
            let reports = list_disk_smart_reports();
            println!(
                "S.M.A.R.T. Disk Health ({} physical disks, Admin={}):\n",
                reports.len(),
                is_running_as_admin()
            );
            for r in &reports {
                let letters = if r.drive_letters.is_empty() {
                    "-".to_string()
                } else {
                    r.drive_letters.join(", ")
                };
                println!(
                    "Disk #{} [{}] ({}) | Bus: {} | Health: {:?} ({}/100) | Source: {}",
                    r.physical_disk_index,
                    letters,
                    r.model,
                    r.bus_type,
                    r.health_level,
                    r.health_score,
                    r.protocol_source
                );
                println!(
                    "  Temp: {} | Wear: {} | Hours: {} | Realloc: {} | Pending: {} | MediaErr: {}",
                    r.temperature_celsius
                        .map(|t| format!("{t} C"))
                        .unwrap_or_else(|| "-".into()),
                    r.wear_level_percent
                        .map(|w| format!("{w}%"))
                        .unwrap_or_else(|| "-".into()),
                    r.power_on_hours
                        .map(|h| format!("{h}h"))
                        .unwrap_or_else(|| "-".into()),
                    r.reallocated_sectors
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    r.pending_sectors
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    r.media_errors
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                );
                for w in &r.warnings {
                    println!("  WARNING: {w}");
                }
            }
        }
        Commands::RepairVideo {
            input,
            output,
            reference,
        } => {
            let report = repair_video_file(&input, reference.as_deref(), &output)?;
            println!(
                "[{}] {} -> {}",
                if report.success { "OK" } else { "FAILED" },
                report.format,
                report.summary
            );
            println!(
                "  Output: {} ({} bytes) | Integrity: {:?} | SHA-256: {}",
                report.output_path, report.output_bytes, report.integrity_status, report.output_sha256
            );
            for act in &report.actions_taken {
                println!("  + {act}");
            }
            for w in &report.warnings {
                println!("  ! {w}");
            }
            if !report.success {
                std::process::exit(1);
            }
        }
        Commands::RepairAudio { input, output } => {
            let report = repair_audio_file(&input, &output)?;
            println!(
                "[{}] {} -> {}",
                if report.success { "OK" } else { "FAILED" },
                report.format,
                report.summary
            );
            println!(
                "  Output: {} ({} bytes) | Integrity: {:?} | SHA-256: {}",
                report.output_path, report.output_bytes, report.integrity_status, report.output_sha256
            );
            for act in &report.actions_taken {
                println!("  + {act}");
            }
            for w in &report.warnings {
                println!("  ! {w}");
            }
            if !report.success {
                std::process::exit(1);
            }
        }
        Commands::RepairDoc { input, output } => {
            let report = repair_document_file(&input, &output)?;
            println!(
                "[{}] {} -> {}",
                if report.success { "OK" } else { "FAILED" },
                report.format,
                report.summary
            );
            println!(
                "  Output: {} ({} bytes) | Integrity: {:?} | SHA-256: {}",
                report.output_path, report.output_bytes, report.integrity_status, report.output_sha256
            );
            for act in &report.actions_taken {
                println!("  + {act}");
            }
            for w in &report.warnings {
                println!("  ! {w}");
            }
            if !report.success {
                std::process::exit(1);
            }
        }
        Commands::Scan {
            source,
            deep,
            combined,
            camera,
            deleted_only,
            allow_corrupt,
            recover_to,
        } => {
            let is_image = !(source.starts_with(r"\\.\") || source.starts_with(r"\\?\"));
            let mode = if camera {
                ScanMode::Camera
            } else if combined {
                ScanMode::Combined
            } else if deep {
                ScanMode::Deep
            } else {
                ScanMode::Quick
            };
            let control = ScanControl::new();
            let (session, summary) = ActiveScanSession::scan_source(
                source.clone(),
                source.clone(),
                None,
                is_image,
                mode,
                None,
                &control,
                |p| {
                    eprintln!("[{:5.1}%] {}", p.percent, p.phase);
                },
            )?;

            println!(
                "\nScan complete in {} ms | FS: {} | MFT records: {} | Deleted: {} | Active: {}\n",
                summary.elapsed_ms,
                summary.file_system,
                summary.total_mft_records,
                summary.deleted_files,
                summary.active_files
            );

            let mut recover_ids = Vec::new();
            for entry in &summary.entries {
                if deleted_only && !entry.is_deleted {
                    continue;
                }
                if entry.is_deleted {
                    recover_ids.push(entry.id);
                }
                println!(
                    "#{:<6} [{:<7}] [{:<6?}] [{:<9?}] {:>10} B  {}",
                    entry.id,
                    if entry.is_deleted { "DELETED" } else { "ACTIVE" },
                    entry.recovery_chance,
                    entry.integrity,
                    entry.size,
                    entry.full_path
                );
            }

            if let Some(dest) = recover_to {
                println!(
                    "\nRecovering {} deleted files to {}...",
                    recover_ids.len(),
                    dest.display()
                );
                let report =
                    session.recover_entries(&recover_ids, &dest, true, !allow_corrupt)?;
                println!(
                    "Recovered: {} | Skipped corrupt: {} | Failed: {} | Total bytes: {}",
                    report.recovered_count,
                    report.skipped_corrupt_count,
                    report.failed_count,
                    report.total_bytes
                );
                for f in &report.files {
                    if f.success {
                        println!(
                            "  OK   {} -> {} (SHA-256: {})",
                            f.name, f.output_path, f.sha256
                        );
                    } else {
                        println!("  FAIL {} -> {:?}", f.name, f.error);
                    }
                }
            }
        }
    }

    Ok(())
}
