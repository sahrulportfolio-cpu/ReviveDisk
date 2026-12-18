pub mod audio;
pub mod document;
pub mod video;

use serde::{Deserialize, Serialize};

use crate::types::IntegrityStatus;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepairDetails {
    pub video_frames_recovered: Option<usize>,
    pub audio_frames_recovered: Option<usize>,
    pub keyframes_recovered: Option<usize>,
    pub codec_detected: Option<String>,
    pub estimated_duration_secs: Option<f64>,
    pub used_reference_video: bool,
    pub objects_recovered: Option<usize>,
    pub subfiles_recovered: Vec<String>,
    pub extracted_text_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairReport {
    pub input_path: String,
    pub output_path: String,
    pub format: String,
    pub success: bool,
    pub verified_after_repair: bool,
    pub integrity_status: IntegrityStatus,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub output_sha256: String,
    pub summary: String,
    pub actions_taken: Vec<String>,
    pub warnings: Vec<String>,
    pub details: RepairDetails,
}

pub use audio::repair_audio_file;
pub use document::repair_document_file;
pub use video::repair_video_file;
