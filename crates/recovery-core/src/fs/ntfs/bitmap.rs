use crate::types::{DataRun, RecoveryChance};

/// Represents NTFS `$Bitmap` (MFT record #6): 1 bit per volume cluster.
/// Bit = 1 means currently allocated by a live file; Bit = 0 means free/unallocated.
pub struct ClusterBitmap {
    bytes: Vec<u8>,
}

impl ClusterBitmap {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn is_allocated(&self, lcn: u64) -> Option<bool> {
        let byte_idx = (lcn / 8) as usize;
        let bit_idx = (lcn % 8) as u8;
        let b = *self.bytes.get(byte_idx)?;
        Some(((b >> bit_idx) & 1) != 0)
    }

    /// Evaluates how many clusters of a deleted file's data runs are still free (unoverwritten).
    /// Returns `(RecoveryChance, overwritten_clusters, total_clusters)`.
    pub fn evaluate_deleted_runs(&self, runs: &[DataRun]) -> (RecoveryChance, u64, u64) {
        let mut total = 0u64;
        let mut overwritten = 0u64;

        for run in runs {
            let Some(start_lcn) = run.lcn else {
                // Sparse run (virtual zeros) doesn't occupy disk clusters
                continue;
            };
            // Cap sampling per huge run to stay ultra-fast while keeping exact counts for normal files
            let count = run.cluster_count;
            total = total.saturating_add(count);

            if count <= 65_536 {
                for i in 0..count {
                    if self.is_allocated(start_lcn + i) == Some(true) {
                        overwritten += 1;
                    }
                }
            } else {
                // Stride sample for multi-GB files so scanning remains instantaneous
                let stride = (count / 8192).max(1);
                let mut sampled = 0u64;
                let mut sampled_alloc = 0u64;
                let mut i = 0u64;
                while i < count {
                    sampled += 1;
                    if self.is_allocated(start_lcn + i) == Some(true) {
                        sampled_alloc += 1;
                    }
                    i += stride;
                }
                if sampled > 0 {
                    overwritten += (sampled_alloc.saturating_mul(count)) / sampled;
                }
            }
        }

        if total == 0 {
            return (RecoveryChance::Unknown, 0, 0);
        }

        let chance = if overwritten == 0 {
            RecoveryChance::High
        } else if overwritten < total {
            RecoveryChance::Medium
        } else {
            RecoveryChance::Low
        };

        (chance, overwritten, total)
    }
}
