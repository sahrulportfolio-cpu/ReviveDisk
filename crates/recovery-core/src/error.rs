use thiserror::Error;

#[derive(Debug, Error)]
pub enum RecoveryError {
    #[error("Akses ditolak untuk {path}. Jalankan ReviveDisk sebagai Administrator untuk memindai drive secara langsung.")]
    AccessDenied { path: String },

    #[error("File system tidak didukung atau tidak terdeteksi: {details}")]
    UnsupportedFileSystem { details: String },

    #[error("Struktur disk/file system tidak valid: {0}")]
    InvalidStructure(String),

    #[error("Keamanan: Folder tujuan ({destination}) berada di drive yang sama dengan sumber ({source_drive}). Pilih drive lain agar data terhapus tidak tertimpa.")]
    SameDriveWriteBlocked {
        source_drive: String,
        destination: String,
    },

    #[error("File tidak ditemukan pada hasil scan (ID: {0})")]
    EntryNotFound(u64),

    #[error("Proses dibatalkan oleh pengguna")]
    Cancelled,

    #[error("Gagal membaca/menulis data: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, RecoveryError>;
