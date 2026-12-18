use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMode {
    /// Fast filesystem metadata scan (NTFS MFT, FAT32, exFAT — restores original filenames & folders)
    Quick,
    /// Sector-by-sector signature carving (works even on Quick-Formatted or RAW drives)
    Deep,
    /// Combined Quick Scan + Deep Scan with physical offset deduplication
    Combined,
    /// Advanced Camera Recovery: reassembles fragmented MP4/MOV camera videos (orphan moov + interleaved clusters)
    Camera,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaType {
    Ssd,
    Hdd,
    Removable,
    DiskImage,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub id: String,
    pub display_name: String,
    /// Win32 raw volume path (e.g. `\\.\D:`) or filesystem path to `.img`/`.vhd`
    pub device_path: String,
    /// Optional mount point (e.g. `D:\`)
    pub mount_point: Option<String>,
    pub label: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub media_type: MediaType,
    pub trim_enabled: Option<bool>,
    pub is_system_drive: bool,
    pub requires_admin: bool,
    pub physical_disk_index: Option<u32>,
    pub sector_size: u32,
    #[serde(default)]
    pub is_bitlocker: bool,
    #[serde(default)]
    pub bitlocker_info: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    Pictures,
    Videos,
    Documents,
    Audio,
    Archives,
    Other,
}

impl FileCategory {
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg"
            | "heic" | "heif" | "avif" | "jp2" | "jxl" | "qoi" | "exr" | "raw" | "cr2"
            | "cr3" | "nef" | "arw" | "dng" | "orf" | "raf" | "rw2" | "x3f" | "psd"
            | "ai" | "eps" | "xcf" | "cdr" | "kra" | "sketch" | "dwg"
            | "dxf" | "blend" | "fbx" | "glb" | "3mf" => FileCategory::Pictures,

            "mp4" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "flv" | "f4v" | "m4v"
            | "3gp" | "3g2" | "mpg" | "mpeg" | "ts" | "mts" | "mxf" | "aep" | "rm" => {
                FileCategory::Videos
            }

            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md"
            | "rtf" | "csv" | "odt" | "ods" | "odp" | "epub" | "djvu" | "chm" | "indd"
            | "vsdx" | "pages" | "numbers" | "key" | "tex" | "wps" | "pst" => {
                FileCategory::Documents
            }

            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "m4b" | "wma" | "opus"
            | "aiff" | "mid" | "midi" | "wv" | "caf" | "au" | "flp" => {
                FileCategory::Audio
            }

            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "zst" | "lz4"
            | "apk" | "jar" => FileCategory::Archives,

            _ => FileCategory::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryChance {
    High,
    Medium,
    Low,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityStatus {
    /// Header & container structure verified intact on disk (playable/openable)
    Verified,
    /// Disk sectors are all zero (e.g. wiped by SSD TRIM or uninitialized)
    Zeroed,
    /// Header mismatch, missing container trailer (e.g. MP4 missing moov), incomplete runs, or encrypted
    Corrupted,
    /// Not yet deeply inspected or format without strict container signature
    #[default]
    Unchecked,
}

/// Honest, evidence-based recoverability verdict communicated directly to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryVerdict {
    /// Structurally verified intact on disk — safe to recover.
    Recoverable,
    /// Partially damaged container/structure, but real payload bytes remain — repair may help.
    Repairable,
    /// Sectors zero-filled by SSD TRIM / wipe — physically impossible to recover by any software.
    ImpossibleTrim,
    /// Clusters reallocated and completely overwritten by other data — physically impossible.
    ImpossibleOverwritten,
    /// File has 0 bytes or no allocated data runs — nothing exists to recover.
    ImpossibleEmpty,
    /// File is encrypted (EFS / BitLocker) without keys — impossible to decrypt without original key.
    ImpossibleEncrypted,
    /// Not deeply verified or format without strict container signature.
    #[default]
    Uncertain,
}

impl RecoveryVerdict {
    pub fn is_impossible(self) -> bool {
        matches!(
            self,
            Self::ImpossibleTrim
                | Self::ImpossibleOverwritten
                | Self::ImpossibleEmpty
                | Self::ImpossibleEncrypted
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataRun {
    /// None represents a sparse (all-zero) cluster run
    pub lcn: Option<u64>,
    pub cluster_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DataLocation {
    /// Small file stored directly inside the MFT record
    Resident {
        mft_record_index: u64,
        data_offset_in_record: usize,
        length: usize,
    },
    /// Standard/large file stored in cluster runs on disk
    NonResident {
        runs: Vec<DataRun>,
        real_size: u64,
        initialized_size: u64,
        is_compressed: bool,
        #[serde(default)]
        is_encrypted: bool,
        #[serde(default)]
        compression_unit_clusters: u64,
    },
    /// Empty (0-byte) file or directory
    Empty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveredEntry {
    pub id: u64,
    pub mft_record: u64,
    pub name: String,
    pub full_path: String,
    pub extension: String,
    pub category: FileCategory,
    pub size: u64,
    pub is_deleted: bool,
    pub is_directory: bool,
    pub is_resident: bool,
    pub created_unix: Option<i64>,
    pub modified_unix: Option<i64>,
    pub recovery_chance: RecoveryChance,
    pub overwritten_clusters: u64,
    pub total_clusters: u64,
    pub source_method: String,
    #[serde(default)]
    pub is_system_noise: bool,
    #[serde(default)]
    pub relevance_score: i32,
    #[serde(default)]
    pub integrity: IntegrityStatus,
    #[serde(default)]
    pub integrity_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InternalEntry {
    pub public: RecoveredEntry,
    pub data_location: DataLocation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgress {
    pub phase: String,
    pub scanned_records: u64,
    pub total_records: u64,
    pub found_deleted: u64,
    pub found_active: u64,
    pub percent: f32,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSummary {
    pub volume_id: String,
    pub device_path: String,
    pub file_system: String,
    pub partition_offset: u64,
    pub cluster_size: u64,
    pub total_mft_records: u64,
    pub deleted_files: usize,
    pub active_files: usize,
    #[serde(default)]
    pub verified_deleted_files: usize,
    #[serde(default)]
    pub oldest_deleted_unix: Option<i64>,
    #[serde(default)]
    pub newest_deleted_unix: Option<i64>,
    #[serde(default)]
    pub oldest_verified_unix: Option<i64>,
    #[serde(default)]
    pub oldest_deleted_name: Option<String>,
    pub elapsed_ms: u64,
    pub entries: Vec<RecoveredEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewPayload {
    /// "image" | "pdf" | "video" | "audio" | "text" | "hex" | "empty" | "unsupported"
    pub kind: String,
    pub mime: Option<String>,
    pub text_content: Option<String>,
    pub base64_data: Option<String>,
    pub hex_dump: String,
    pub previewed_bytes: usize,
    pub total_size: u64,
    pub truncated: bool,
    #[serde(default)]
    pub integrity: IntegrityStatus,
    #[serde(default)]
    pub integrity_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveredFileResult {
    pub entry_id: u64,
    pub name: String,
    pub output_path: String,
    pub bytes_written: u64,
    pub sha256: String,
    pub success: bool,
    #[serde(default)]
    pub skipped_corrupt: bool,
    #[serde(default)]
    pub integrity: IntegrityStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub destination_dir: String,
    pub recovered_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub skipped_corrupt_count: usize,
    pub total_bytes: u64,
    pub files: Vec<RecoveredFileResult>,
}
