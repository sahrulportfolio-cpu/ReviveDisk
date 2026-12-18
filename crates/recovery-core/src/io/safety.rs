use std::path::{Component, Path, PathBuf};

use crate::error::{RecoveryError, Result};

/// Extract normalized Windows drive letter (e.g. 'C') from paths like:
/// `\\.\C:`, `C:\`, `C:\Users\...`, `\\?\C:\foo`
pub fn extract_drive_letter(path_str: &str) -> Option<char> {
    let trimmed = path_str.trim();
    if let Some(rest) = trimmed.strip_prefix(r"\\.\") {
        let mut chars = rest.chars();
        let first = chars.next()?;
        let second = chars.next()?;
        if first.is_ascii_alphabetic() && second == ':' {
            return Some(first.to_ascii_uppercase());
        }
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        let mut chars = rest.chars();
        let first = chars.next()?;
        let second = chars.next()?;
        if first.is_ascii_alphabetic() && second == ':' {
            return Some(first.to_ascii_uppercase());
        }
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    let second = chars.next()?;
    if first.is_ascii_alphabetic() && second == ':' {
        return Some(first.to_ascii_uppercase());
    }
    None
}

/// Ensures we NEVER write recovered files onto the same drive letter being scanned.
/// Disk image files (`.img`, `.vhd`, `.dd`) are allowed to recover to the same host drive
/// as long as the destination is not overwriting the image file itself.
pub fn validate_destination_safe(
    source_device_path: &str,
    source_mount_point: Option<&str>,
    is_disk_image: bool,
    destination_dir: &Path,
) -> Result<()> {
    if is_disk_image {
        // Ensure destination is not the exact image file path
        let src_path = Path::new(source_device_path);
        if destination_dir == src_path {
            return Err(RecoveryError::SameDriveWriteBlocked {
                source_drive: source_device_path.to_string(),
                destination: destination_dir.display().to_string(),
            });
        }
        return Ok(());
    }

    let source_letter = source_mount_point
        .and_then(extract_drive_letter)
        .or_else(|| extract_drive_letter(source_device_path));

    let abs_dest = if destination_dir.is_absolute() {
        destination_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(destination_dir)
    };
    let dest_str = abs_dest.to_string_lossy();
    let dest_letter = extract_drive_letter(&dest_str);

    if let (Some(src), Some(dst)) = (source_letter, dest_letter) {
        if src == dst {
            return Err(RecoveryError::SameDriveWriteBlocked {
                source_drive: format!("{src}:\\"),
                destination: abs_dest.display().to_string(),
            });
        }
    }

    Ok(())
}

const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitizes a single path segment for safe creation on Windows.
pub fn sanitize_filename_segment(segment: &str) -> String {
    let mut cleaned: String = segment
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    cleaned = cleaned.trim_end_matches([' ', '.']).to_string();

    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        cleaned = "_unnamed".to_string();
    }

    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if RESERVED_WINDOWS_NAMES.contains(&stem.as_str()) {
        cleaned = format!("_{cleaned}");
    }

    cleaned
}

/// Converts a reconstructed volume path (e.g. `\Docs\2026\report.pdf`) into a safe
/// relative `PathBuf` under the chosen recovery output directory.
pub fn sanitize_relative_path(volume_path: &str, fallback_name: &str) -> PathBuf {
    let mut out = PathBuf::new();
    let normalized = volume_path.replace('/', "\\");
    for raw_seg in normalized.split('\\') {
        let trimmed = raw_seg.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            continue;
        }
        // Skip drive prefix if somehow present
        if trimmed.len() == 2 && trimmed.ends_with(':') {
            continue;
        }
        out.push(sanitize_filename_segment(trimmed));
    }

    if out.as_os_str().is_empty() {
        out.push(sanitize_filename_segment(fallback_name));
    }

    // Final sanity check: guarantee strictly Normal path components
    let mut verified = PathBuf::new();
    for comp in out.components() {
        if let Component::Normal(s) = comp {
            verified.push(s);
        }
    }
    if verified.as_os_str().is_empty() {
        verified.push(sanitize_filename_segment(fallback_name));
    }
    verified
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_same_drive_recovery() {
        let res = validate_destination_safe(r"\\.\D:", Some(r"D:\"), false, Path::new(r"D:\recovered"));
        assert!(matches!(res, Err(RecoveryError::SameDriveWriteBlocked { .. })));

        let ok = validate_destination_safe(r"\\.\D:", Some(r"D:\"), false, Path::new(r"E:\recovered"));
        assert!(ok.is_ok());
    }

    #[test]
    fn sanitizes_traversal_and_reserved_names() {
        let p = sanitize_relative_path(r"\..\..\Windows\CON.txt", "fallback.bin");
        assert_eq!(p, PathBuf::from("Windows").join("_CON.txt"));
    }
}
