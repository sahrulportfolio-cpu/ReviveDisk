use crate::types::DataRun;

/// Decodes an NTFS non-resident attribute data run list into logical cluster runs.
/// Handles arbitrary run lengths (1..=8 bytes), signed relative LCN offsets (including negative jumps),
/// and sparse runs (`offset_bytes == 0`).
pub fn decode_data_runs(raw: &[u8]) -> Vec<DataRun> {
    let mut runs = Vec::new();
    let mut pos = 0usize;
    let mut current_lcn: i64 = 0;

    while pos < raw.len() {
        let header = raw[pos];
        if header == 0x00 {
            break;
        }
        pos += 1;

        let len_size = (header & 0x0F) as usize;
        let off_size = ((header >> 4) & 0x0F) as usize;

        if len_size == 0 || len_size > 8 || off_size > 8 {
            break;
        }
        if pos + len_size + off_size > raw.len() {
            break;
        }

        // Unsigned little-endian cluster length
        let mut len_buf = [0u8; 8];
        len_buf[..len_size].copy_from_slice(&raw[pos..pos + len_size]);
        let cluster_count = u64::from_le_bytes(len_buf);
        pos += len_size;

        if off_size == 0 {
            // Sparse run: logical zero clusters
            if cluster_count > 0 {
                runs.push(DataRun {
                    lcn: None,
                    cluster_count,
                });
            }
            continue;
        }

        // Signed little-endian relative LCN delta with sign extension
        let off_slice = &raw[pos..pos + off_size];
        pos += off_size;

        let is_negative = (off_slice[off_size - 1] & 0x80) != 0;
        let mut off_buf = if is_negative { [0xFFu8; 8] } else { [0x00u8; 8] };
        off_buf[..off_size].copy_from_slice(off_slice);
        let delta = i64::from_le_bytes(off_buf);

        match current_lcn.checked_add(delta) {
            Some(next) if next >= 0 => {
                current_lcn = next;
                if cluster_count > 0 {
                    runs.push(DataRun {
                        lcn: Some(current_lcn as u64),
                        cluster_count,
                    });
                }
            }
            _ => break,
        }
    }

    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_positive_negative_and_sparse_runs() {
        // Run 1: len=0x10 (1 byte), off=+0x0100 (2 bytes) -> header 0x21
        // Run 2: len=0x04 (1 byte), sparse (off_size=0) -> header 0x01
        // Run 3: len=0x08 (1 byte), off=-0x10 (1 byte = 0xF0) -> header 0x11 -> LCN = 0x100 - 0x10 = 0xF0
        // End: 0x00
        let raw = [0x21, 0x10, 0x00, 0x01, 0x01, 0x04, 0x11, 0x08, 0xF0, 0x00];
        let runs = decode_data_runs(&raw);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].lcn, Some(0x0100));
        assert_eq!(runs[0].cluster_count, 0x10);
        assert_eq!(runs[1].lcn, None);
        assert_eq!(runs[1].cluster_count, 0x04);
        assert_eq!(runs[2].lcn, Some(0x00F0));
        assert_eq!(runs[2].cluster_count, 0x08);
    }
}
