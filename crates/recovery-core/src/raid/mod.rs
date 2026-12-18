//! Read-Only Virtual RAID Reconstructor (RAID 0, RAID 1, RAID 5, RAID 6, RAID 10, JBOD / NAS).
//!
//! Assembles member drives or disk images into a virtual `RawReader` in memory
//! without ever writing to any member disk. Supports:
//! - RAID 5 degraded reconstruction (1 missing disk via XOR parity)
//! - RAID 6 dual-parity P+Q reconstruction (up to 2 missing disks via GF(2^8) Reed-Solomon)
//! - RAID 10 (stripe of mirrors) with fault tolerance across mirror pairs
//! - Automatic filesystem/boot-sector probing to verify stripe size & disk order.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{RecoveryError, Result};
use crate::io::partition::detect_partitions;
use crate::io::{open_source_reader, RawReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaidLevel {
    Raid0,
    Raid1,
    Raid5,
    Raid6,
    Raid10,
    Jbod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Raid5ParityLayout {
    /// Linux mdadm / Synology / QNAP default
    #[default]
    LeftSynchronous,
    LeftAsynchronous,
    RightSynchronous,
    RightAsynchronous,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaidMemberSpec {
    /// Device path (`\\.\PhysicalDrive1` or `.img`/`.vhd` path). `None` represents a missing/failed disk in RAID 1/5.
    pub device_path: Option<String>,
    /// Starting byte offset on this member disk (e.g., to skip NAS mdadm/Synology partition header).
    #[serde(default)]
    pub start_offset: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaidConfig {
    pub name: String,
    pub level: RaidLevel,
    /// Stripe / chunk size in bytes (e.g., 65536 for 64 KiB, 131072 for 128 KiB).
    pub stripe_size: u64,
    #[serde(default)]
    pub parity_layout: Raid5ParityLayout,
    pub members: Vec<RaidMemberSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaidProbeResult {
    pub valid: bool,
    pub virtual_size: u64,
    pub detected_fs: String,
    pub partitions_found: usize,
    pub degraded: bool,
    pub notes: String,
}

/// Virtual strictly read-only `RawReader` over a reconstructed RAID 0/1/5/JBOD array.
pub struct RaidReader {
    level: RaidLevel,
    stripe_size: u64,
    parity_layout: Raid5ParityLayout,
    members: Vec<Option<(Arc<dyn RawReader>, u64)>>,
    virtual_size: u64,
    sector_size: u32,
}

impl RaidReader {
    /// Opens all present member drives/images (strictly read-only) and constructs a virtual RAID reader.
    pub fn open(config: &RaidConfig) -> Result<Self> {
        let mut opened: Vec<Option<(Arc<dyn RawReader>, u64)>> =
            Vec::with_capacity(config.members.len());
        for m in &config.members {
            if let Some(ref path) = m.device_path {
                if path.trim().is_empty() {
                    opened.push(None);
                } else {
                    let r = open_source_reader(path)?;
                    opened.push(Some((r, m.start_offset)));
                }
            } else {
                opened.push(None);
            }
        }
        Self::from_readers(
            config.level,
            config.stripe_size,
            config.parity_layout,
            opened,
        )
    }

    /// Constructs a virtual RAID reader from already-opened `RawReader` instances (ideal for unit tests & in-memory images).
    pub fn from_readers(
        level: RaidLevel,
        stripe_size: u64,
        parity_layout: Raid5ParityLayout,
        members: Vec<Option<(Arc<dyn RawReader>, u64)>>,
    ) -> Result<Self> {
        let n = members.len();
        let present_count = members.iter().filter(|m| m.is_some()).count();

        if present_count == 0 {
            return Err(RecoveryError::InvalidStructure(
                "Minimal 1 disk anggota RAID harus tersedia.".into(),
            ));
        }

        match level {
            RaidLevel::Raid0 => {
                if n < 2 || present_count != n {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 0 membutuhkan minimal 2 disk dan seluruh disk anggota harus hadir."
                            .into(),
                    ));
                }
            }
            RaidLevel::Raid1 => {
                if n < 2 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 1 membutuhkan minimal 2 disk anggota.".into(),
                    ));
                }
            }
            RaidLevel::Raid5 => {
                if n < 3 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 5 membutuhkan minimal 3 disk anggota.".into(),
                    ));
                }
                if n - present_count > 1 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 5 hanya dapat merekonstruksi maksimal 1 disk yang hilang (degraded mode)."
                            .into(),
                    ));
                }
            }
            RaidLevel::Raid6 => {
                if n < 4 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 6 membutuhkan minimal 4 disk anggota (data + P + Q).".into(),
                    ));
                }
                if n - present_count > 2 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 6 hanya dapat merekonstruksi maksimal 2 disk yang hilang (dual-parity degraded mode)."
                            .into(),
                    ));
                }
            }
            RaidLevel::Raid10 => {
                if n < 4 || n % 2 != 0 {
                    return Err(RecoveryError::InvalidStructure(
                        "RAID 10 membutuhkan minimal 4 disk anggota dengan jumlah genap (pasangan mirror: 0+1, 2+3, ...)."
                            .into(),
                    ));
                }
                for pair in 0..(n / 2) {
                    if members[pair * 2].is_none() && members[pair * 2 + 1].is_none() {
                        return Err(RecoveryError::InvalidStructure(format!(
                            "Pasangan mirror RAID 10 #{} (Disk {} & {}) keduanya hilang — tidak dapat direkonstruksi.",
                            pair + 1,
                            pair * 2 + 1,
                            pair * 2 + 2
                        )));
                    }
                }
            }
            RaidLevel::Jbod => {
                if present_count != n {
                    return Err(RecoveryError::InvalidStructure(
                        "JBOD / Linear Span membutuhkan seluruh disk anggota hadir.".into(),
                    ));
                }
            }
        }

        let effective_stripe = if matches!(
            level,
            RaidLevel::Raid0 | RaidLevel::Raid5 | RaidLevel::Raid6 | RaidLevel::Raid10
        ) {
            if stripe_size < 512 || !stripe_size.is_power_of_two() {
                return Err(RecoveryError::InvalidStructure(
                    "Stripe size RAID harus kelipatan pangkat 2 >= 512 byte (mis. 64 KB / 128 KB)."
                        .into(),
                ));
            }
            stripe_size
        } else {
            stripe_size.max(4096)
        };

        let mut min_usable = u64::MAX;
        let mut total_jbod = 0u64;
        let mut sector_size = 512u32;

        for m in members.iter().flatten() {
            let usable = m.0.size().saturating_sub(m.1);
            if usable < min_usable {
                min_usable = usable;
            }
            total_jbod = total_jbod.saturating_add(usable);
            sector_size = sector_size.max(m.0.sector_size());
        }

        if min_usable == 0 || min_usable == u64::MAX {
            return Err(RecoveryError::InvalidStructure(
                "Ukuran efektif disk anggota RAID adalah 0 byte.".into(),
            ));
        }

        let stripes_per_disk = min_usable / effective_stripe;
        let virtual_size = match level {
            RaidLevel::Raid0 => stripes_per_disk.saturating_mul(effective_stripe).saturating_mul(n as u64),
            RaidLevel::Raid1 => min_usable,
            RaidLevel::Raid5 => stripes_per_disk
                .saturating_mul(effective_stripe)
                .saturating_mul((n - 1) as u64),
            RaidLevel::Raid6 => stripes_per_disk
                .saturating_mul(effective_stripe)
                .saturating_mul((n - 2) as u64),
            RaidLevel::Raid10 => stripes_per_disk
                .saturating_mul(effective_stripe)
                .saturating_mul((n / 2) as u64),
            RaidLevel::Jbod => total_jbod,
        };

        Ok(Self {
            level,
            stripe_size: effective_stripe,
            parity_layout,
            members,
            virtual_size,
            sector_size,
        })
    }

    pub fn is_degraded(&self) -> bool {
        self.members.iter().any(|m| m.is_none())
    }

    /// Maps a RAID 5 `(stripe_row, data_col_in_row)` to the physical disk index `0..n`.
    fn raid5_disk_for_data_col(&self, row: u64, data_col: usize) -> usize {
        let n = self.members.len();
        let parity_disk = match self.parity_layout {
            Raid5ParityLayout::LeftSynchronous | Raid5ParityLayout::LeftAsynchronous => {
                (n - 1) - ((row as usize) % n)
            }
            Raid5ParityLayout::RightSynchronous | Raid5ParityLayout::RightAsynchronous => {
                (row as usize) % n
            }
        };

        match self.parity_layout {
            Raid5ParityLayout::LeftSynchronous | Raid5ParityLayout::RightSynchronous => {
                // Data blocks start immediately after parity disk, wrapping around
                (parity_disk + 1 + data_col) % n
            }
            Raid5ParityLayout::LeftAsynchronous | Raid5ParityLayout::RightAsynchronous => {
                // Data blocks fill from disk 0..n skipping parity_disk
                if data_col < parity_disk {
                    data_col
                } else {
                    data_col + 1
                }
            }
        }
    }

    /// Returns `(p_disk, q_disk, data_disks_in_logical_order)` for a RAID 6 stripe row.
    fn raid6_row_layout(&self, row: u64) -> (usize, usize, Vec<usize>) {
        let n = self.members.len();
        let (p_disk, q_disk) = match self.parity_layout {
            Raid5ParityLayout::LeftSynchronous | Raid5ParityLayout::LeftAsynchronous => {
                let q = (n - 1) - ((row as usize) % n);
                let p = (q + n - 1) % n;
                (p, q)
            }
            Raid5ParityLayout::RightSynchronous | Raid5ParityLayout::RightAsynchronous => {
                let p = (row as usize) % n;
                let q = (p + 1) % n;
                (p, q)
            }
        };

        let mut data_disks = Vec::with_capacity(n - 2);
        match self.parity_layout {
            Raid5ParityLayout::LeftSynchronous | Raid5ParityLayout::RightSynchronous => {
                for step in 1..=n {
                    let d = (q_disk + step) % n;
                    if d != p_disk && d != q_disk {
                        data_disks.push(d);
                    }
                }
            }
            Raid5ParityLayout::LeftAsynchronous | Raid5ParityLayout::RightAsynchronous => {
                for d in 0..n {
                    if d != p_disk && d != q_disk {
                        data_disks.push(d);
                    }
                }
            }
        }
        (p_disk, q_disk, data_disks)
    }

    /// Reads a raw byte slice directly from a present member disk without parity fallback.
    fn read_present_member_raw(&self, disk_idx: usize, offset: u64, out: &mut [u8]) -> Result<()> {
        let Some((ref reader, base_off)) = self.members[disk_idx] else {
            return Err(RecoveryError::InvalidStructure(format!(
                "Disk anggota RAID #{disk_idx} tidak tersedia."
            )));
        };
        let mut done = 0usize;
        while done < out.len() {
            let n = reader.read_at(base_off + offset + done as u64, &mut out[done..])?;
            if n == 0 {
                out[done..].fill(0);
                break;
            }
            done += n;
        }
        Ok(())
    }

    /// Reads a RAID 6 data stripe slice (`row`, logical `data_col`) with automatic
    /// 1-disk (XOR P or GF Q) and 2-disk (GF(2^8) Reed-Solomon P+Q) degraded reconstruction.
    fn read_raid6_data_slice(
        &self,
        row: u64,
        data_col: usize,
        disk_off: u64,
        out: &mut [u8],
    ) -> Result<()> {
        let (p_disk, q_disk, data_disks) = self.raid6_row_layout(row);
        let target_disk = data_disks[data_col];

        // Fast path: target data disk is present!
        if self.members[target_disk].is_some() {
            return self.read_present_member_raw(target_disk, disk_off, out);
        }

        // Find all missing logical data columns in this row
        let missing_cols: Vec<usize> = data_disks
            .iter()
            .enumerate()
            .filter_map(|(col, &d)| if self.members[d].is_none() { Some(col) } else { None })
            .collect();

        let p_present = self.members[p_disk].is_some();
        let q_present = self.members[q_disk].is_some();
        let len = out.len();

        // Case 1: Only 1 data disk missing AND P parity is present -> simple XOR with P
        if missing_cols.len() == 1 && p_present {
            self.read_present_member_raw(p_disk, disk_off, out)?;
            let mut tmp = vec![0u8; len];
            for (col, &d) in data_disks.iter().enumerate() {
                if col == data_col {
                    continue;
                }
                self.read_present_member_raw(d, disk_off, &mut tmp)?;
                for (dst, &src) in out.iter_mut().zip(tmp.iter()) {
                    *dst ^= src;
                }
            }
            return Ok(());
        }

        // Case 2: Only 1 data disk missing, P is missing, Q is present -> recover via GF(2^8) Q syndrome
        // Q = sum(g^i * D_i)  =>  D_x = g^{-x} * (Q ^ sum_{j != x} g^j * D_j)
        if missing_cols.len() == 1 && q_present {
            let mut q_buf = vec![0u8; len];
            self.read_present_member_raw(q_disk, disk_off, &mut q_buf)?;
            let mut tmp = vec![0u8; len];
            for (col, &d) in data_disks.iter().enumerate() {
                if col == data_col {
                    continue;
                }
                self.read_present_member_raw(d, disk_off, &mut tmp)?;
                let coeff = gf_pow2(col);
                for (q, &src) in q_buf.iter_mut().zip(tmp.iter()) {
                    *q ^= gf_mul(coeff, src);
                }
            }
            let inv_gx = gf_inv(gf_pow2(data_col));
            for (dst, &q) in out.iter_mut().zip(q_buf.iter()) {
                *dst = gf_mul(inv_gx, q);
            }
            return Ok(());
        }

        // Case 3: 2 data disks missing (x and y), both P and Q present -> solve 2x2 system in GF(2^8)
        // P_xy = D_x ^ D_y
        // Q_xy = g^x * D_x ^ g^y * D_y
        // => D_y = (g^x * P_xy ^ Q_xy) / (g^x ^ g^y)
        // => D_x = P_xy ^ D_y
        if missing_cols.len() == 2 && p_present && q_present {
            let x = missing_cols[0];
            let y = missing_cols[1];
            let mut p_xy = vec![0u8; len];
            let mut q_xy = vec![0u8; len];
            self.read_present_member_raw(p_disk, disk_off, &mut p_xy)?;
            self.read_present_member_raw(q_disk, disk_off, &mut q_xy)?;

            let mut tmp = vec![0u8; len];
            for (col, &d) in data_disks.iter().enumerate() {
                if col == x || col == y {
                    continue;
                }
                self.read_present_member_raw(d, disk_off, &mut tmp)?;
                let coeff = gf_pow2(col);
                for i in 0..len {
                    p_xy[i] ^= tmp[i];
                    q_xy[i] ^= gf_mul(coeff, tmp[i]);
                }
            }

            let gx = gf_pow2(x);
            let gy = gf_pow2(y);
            let inv_denom = gf_inv(gx ^ gy);
            for i in 0..len {
                let dy = gf_mul(gf_mul(gx, p_xy[i]) ^ q_xy[i], inv_denom);
                out[i] = if data_col == y { dy } else { p_xy[i] ^ dy };
            }
            return Ok(());
        }

        Err(RecoveryError::InvalidStructure(
            "Lebih dari 2 disk RAID 6 hilang; rekonstruksi P+Q tidak mungkin.".into(),
        ))
    }

    fn read_member_exact(&self, disk_idx: usize, offset: u64, out: &mut [u8]) -> Result<()> {
        if let Some((ref reader, base_off)) = self.members[disk_idx] {
            let mut done = 0usize;
            while done < out.len() {
                let n = reader.read_at(base_off + offset + done as u64, &mut out[done..])?;
                if n == 0 {
                    out[done..].fill(0);
                    break;
                }
                done += n;
            }
            Ok(())
        } else {
            // Reconstruct missing disk via XOR of all other members (RAID 5 degraded mode)
            out.fill(0);
            let mut tmp = vec![0u8; out.len()];
            for (i, m) in self.members.iter().enumerate() {
                if i == disk_idx {
                    continue;
                }
                let Some((ref reader, base_off)) = m else {
                    return Err(RecoveryError::InvalidStructure(
                        "Lebih dari 1 disk RAID 5 hilang; rekonstruksi XOR tidak mungkin.".into(),
                    ));
                };
                tmp.fill(0);
                let mut done = 0usize;
                while done < tmp.len() {
                    let n = reader.read_at(base_off + offset + done as u64, &mut tmp[done..])?;
                    if n == 0 {
                        break;
                    }
                    done += n;
                }
                for (dst, &src) in out.iter_mut().zip(tmp.iter()) {
                    *dst ^= src;
                }
            }
            Ok(())
        }
    }
}

impl RawReader for RaidReader {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        if offset >= self.virtual_size || buf.is_empty() {
            return Ok(0);
        }
        let total_want = ((self.virtual_size - offset) as usize).min(buf.len());
        let out = &mut buf[..total_want];

        match self.level {
            RaidLevel::Raid1 => {
                // Try each healthy mirror in order
                for (i, m) in self.members.iter().enumerate() {
                    if m.is_some() && self.read_member_exact(i, offset, out).is_ok() {
                        return Ok(total_want);
                    }
                }
                Err(RecoveryError::InvalidStructure(
                    "Seluruh mirror RAID 1 gagal dibaca.".into(),
                ))
            }
            RaidLevel::Jbod => {
                let mut done = 0usize;
                let mut cur_off = offset;
                while done < total_want {
                    let mut acc = 0u64;
                    let mut found = false;
                    for (i, m) in self.members.iter().enumerate() {
                        let Some((ref r, base)) = m else { continue };
                        let sz = r.size().saturating_sub(*base);
                        if cur_off < acc + sz {
                            let local_off = cur_off - acc;
                            let step = ((sz - local_off) as usize).min(total_want - done);
                            self.read_member_exact(i, local_off, &mut out[done..done + step])?;
                            done += step;
                            cur_off += step as u64;
                            found = true;
                            break;
                        }
                        acc += sz;
                    }
                    if !found {
                        break;
                    }
                }
                Ok(done)
            }
            RaidLevel::Raid0 => {
                let n = self.members.len() as u64;
                let s = self.stripe_size;
                let mut done = 0usize;
                let mut cur_off = offset;
                while done < total_want {
                    let stripe_idx = cur_off / s;
                    let in_stripe = cur_off % s;
                    let disk_idx = (stripe_idx % n) as usize;
                    let row = stripe_idx / n;
                    let disk_off = row * s + in_stripe;
                    let step = ((s - in_stripe) as usize).min(total_want - done);
                    self.read_member_exact(disk_idx, disk_off, &mut out[done..done + step])?;
                    done += step;
                    cur_off += step as u64;
                }
                Ok(done)
            }
            RaidLevel::Raid5 => {
                let data_disks = (self.members.len() - 1) as u64;
                let s = self.stripe_size;
                let mut done = 0usize;
                let mut cur_off = offset;
                while done < total_want {
                    let stripe_idx = cur_off / s;
                    let in_stripe = cur_off % s;
                    let row = stripe_idx / data_disks;
                    let data_col = (stripe_idx % data_disks) as usize;
                    let disk_idx = self.raid5_disk_for_data_col(row, data_col);
                    let disk_off = row * s + in_stripe;
                    let step = ((s - in_stripe) as usize).min(total_want - done);
                    self.read_member_exact(disk_idx, disk_off, &mut out[done..done + step])?;
                    done += step;
                    cur_off += step as u64;
                }
                Ok(done)
            }
            RaidLevel::Raid6 => {
                let data_disks = (self.members.len() - 2) as u64;
                let s = self.stripe_size;
                let mut done = 0usize;
                let mut cur_off = offset;
                while done < total_want {
                    let stripe_idx = cur_off / s;
                    let in_stripe = cur_off % s;
                    let row = stripe_idx / data_disks;
                    let data_col = (stripe_idx % data_disks) as usize;
                    let disk_off = row * s + in_stripe;
                    let step = ((s - in_stripe) as usize).min(total_want - done);
                    self.read_raid6_data_slice(row, data_col, disk_off, &mut out[done..done + step])?;
                    done += step;
                    cur_off += step as u64;
                }
                Ok(done)
            }
            RaidLevel::Raid10 => {
                let pairs = (self.members.len() / 2) as u64;
                let s = self.stripe_size;
                let mut done = 0usize;
                let mut cur_off = offset;
                while done < total_want {
                    let stripe_idx = cur_off / s;
                    let in_stripe = cur_off % s;
                    let pair_idx = (stripe_idx % pairs) as usize;
                    let row = stripe_idx / pairs;
                    let disk_off = row * s + in_stripe;
                    let step = ((s - in_stripe) as usize).min(total_want - done);
                    let d_a = pair_idx * 2;
                    let d_b = d_a + 1;
                    if self.members[d_a].is_some()
                        && self.read_present_member_raw(d_a, disk_off, &mut out[done..done + step]).is_ok()
                    {
                        // read from primary mirror
                    } else {
                        self.read_present_member_raw(d_b, disk_off, &mut out[done..done + step])?;
                    }
                    done += step;
                    cur_off += step as u64;
                }
                Ok(done)
            }
        }
    }

    fn size(&self) -> u64 {
        self.virtual_size
    }

    fn sector_size(&self) -> u32 {
        self.sector_size
    }
}

/// GF(2^8) multiplication under standard Linux mdadm RAID 6 primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11D).
#[inline]
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

/// Computes `2^exp` in GF(2^8) (modulo 0x11D).
#[inline]
fn gf_pow2(exp: usize) -> u8 {
    let mut val = 1u8;
    for _ in 0..(exp % 255) {
        val = gf_mul(val, 2);
    }
    val
}

/// Computes multiplicative inverse `a^{-1} = a^{254}` in GF(2^8).
#[inline]
fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    let mut res = 1u8;
    let mut base = a;
    let mut exp = 254u8;
    while exp > 0 {
        if (exp & 1) != 0 {
            res = gf_mul(res, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    res
}

/// Validates a RAID configuration by assembling it read-only and inspecting its
/// boot sector, MBR/GPT partition table, and filesystem signature.
pub fn probe_raid_array(config: &RaidConfig) -> Result<RaidProbeResult> {
    let reader = RaidReader::open(config)?;
    let degraded = reader.is_degraded();
    let virtual_size = reader.size();
    let parts = detect_partitions(&reader).unwrap_or_default();

    let (valid, detected_fs, notes) = if !parts.is_empty() {
        let fs_list: Vec<String> = parts.iter().map(|p| p.fs_hint.clone()).collect();
        let primary = fs_list.join(", ");
        let msg = if degraded {
            format!(
                "RAID valid (Mode Degraded — 1 disk direkonstruksi via XOR parity). Terdeteksi {} partisi: {primary}.",
                parts.len()
            )
        } else {
            format!(
                "Konfigurasi RAID valid. Terdeteksi {} partisi: {primary}.",
                parts.len()
            )
        };
        (true, primary, msg)
    } else {
        (
            false,
            "RAW / Unknown".to_string(),
            "Belum ditemukan tabel partisi/boot sector standar di offset awal. Coba ubah urutan disk, stripe size, atau layout parity — atau tetap pindai dengan Deep Scan.".to_string(),
        )
    };

    Ok(RaidProbeResult {
        valid,
        virtual_size,
        detected_fs,
        partitions_found: parts.len(),
        degraded,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::ScanControl;
    use crate::fs::ntfs::scan_ntfs;
    use sha2::{Digest, Sha256};

    struct VecReader(Vec<u8>);
    impl RawReader for VecReader {
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
            let off = offset as usize;
            if off >= self.0.len() {
                return Ok(0);
            }
            let n = (self.0.len() - off).min(buf.len());
            buf[..n].copy_from_slice(&self.0[off..off + n]);
            Ok(n)
        }
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn sector_size(&self) -> u32 {
            512
        }
    }

    #[test]
    fn raid0_and_raid5_degraded_reconstruct_data_bit_for_bit_sha256() {
        // Generate deterministic 256 KiB payload
        let stripe = 4096usize;
        let payload_len = stripe * 16; // 64 KiB
        let mut original = vec![0u8; payload_len];
        for (i, b) in original.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(73) ^ (i >> 3) ^ 0x5A) & 0xFF) as u8;
        }
        let orig_hash = hex::encode(Sha256::digest(&original));

        // 1. Test RAID 0 across 2 disks
        let mut r0_d0 = Vec::new();
        let mut r0_d1 = Vec::new();
        for (idx, chunk) in original.chunks_exact(stripe).enumerate() {
            if idx % 2 == 0 {
                r0_d0.extend_from_slice(chunk);
            } else {
                r0_d1.extend_from_slice(chunk);
            }
        }
        let raid0 = RaidReader::from_readers(
            RaidLevel::Raid0,
            stripe as u64,
            Raid5ParityLayout::LeftSynchronous,
            vec![
                Some((Arc::new(VecReader(r0_d0)), 0)),
                Some((Arc::new(VecReader(r0_d1)), 0)),
            ],
        )
        .unwrap();
        let mut out0 = vec![0u8; payload_len];
        let n0 = raid0.read_at(0, &mut out0).unwrap();
        assert_eq!(n0, payload_len);
        assert_eq!(hex::encode(Sha256::digest(&out0)), orig_hash);

        // 2. Test RAID 5 Left-Synchronous across 3 disks, then DROP disk #1 (Degraded Mode!)
        let rows = (payload_len / stripe) / 2; // 2 data stripes per row
        let mut disks = vec![vec![0u8; rows * stripe]; 3];
        for row in 0..rows {
            let d_col0 = &original[(row * 2) * stripe..(row * 2 + 1) * stripe];
            let d_col1 = &original[(row * 2 + 1) * stripe..(row * 2 + 2) * stripe];
            let mut parity = vec![0u8; stripe];
            for i in 0..stripe {
                parity[i] = d_col0[i] ^ d_col1[i];
            }
            let p_disk = 2 - (row % 3);
            let c0_disk = (p_disk + 1) % 3;
            let c1_disk = (p_disk + 2) % 3;
            disks[p_disk][row * stripe..(row + 1) * stripe].copy_from_slice(&parity);
            disks[c0_disk][row * stripe..(row + 1) * stripe].copy_from_slice(d_col0);
            disks[c1_disk][row * stripe..(row + 1) * stripe].copy_from_slice(d_col1);
        }

        // Drop disk #1 completely (None) -> XOR reconstruction must recover 100% identical SHA-256!
        let raid5_degraded = RaidReader::from_readers(
            RaidLevel::Raid5,
            stripe as u64,
            Raid5ParityLayout::LeftSynchronous,
            vec![
                Some((Arc::new(VecReader(disks[0].clone())), 0)),
                None,
                Some((Arc::new(VecReader(disks[2].clone())), 0)),
            ],
        )
        .unwrap();
        assert!(raid5_degraded.is_degraded());
        let mut out5 = vec![0u8; payload_len];
        // Read across unaligned boundary to stress stripe-splitting logic
        let first = raid5_degraded.read_at(0, &mut out5[..13337]).unwrap();
        let second = raid5_degraded.read_at(13337, &mut out5[13337..]).unwrap();
        assert_eq!(first + second, payload_len);
        assert_eq!(hex::encode(Sha256::digest(&out5)), orig_hash);

        // Also ensure empty/uninitialized scan doesn't panic
        let r5_arc: Arc<dyn RawReader> = Arc::new(raid5_degraded);
        let _ = scan_ntfs(&r5_arc, &ScanControl::new(), |_| {});
    }

    #[test]
    fn raid6_dual_parity_recovers_two_missing_disks_and_raid10_recovers_mirror_failures_sha256() {
        let stripe = 4096usize;
        let payload_len = stripe * 16; // 64 KiB
        let mut original = vec![0u8; payload_len];
        for (i, b) in original.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(131) ^ (i >> 2) ^ 0xA7) & 0xFF) as u8;
        }
        let orig_hash = hex::encode(Sha256::digest(&original));

        // 1. RAID 6 across 4 disks (2 data + P + Q per row), LeftSynchronous
        let rows = (payload_len / stripe) / 2;
        let mut r6_disks = vec![vec![0u8; rows * stripe]; 4];
        for row in 0..rows {
            let d0 = &original[(row * 2) * stripe..(row * 2 + 1) * stripe];
            let d1 = &original[(row * 2 + 1) * stripe..(row * 2 + 2) * stripe];
            let mut p = vec![0u8; stripe];
            let mut q = vec![0u8; stripe];
            let g0 = gf_pow2(0); // 1
            let g1 = gf_pow2(1); // 2
            for i in 0..stripe {
                p[i] = d0[i] ^ d1[i];
                q[i] = gf_mul(g0, d0[i]) ^ gf_mul(g1, d1[i]);
            }
            let q_disk = 3 - (row % 4);
            let p_disk = (q_disk + 3) % 4;
            let c0_disk = (q_disk + 1) % 4;
            let c1_disk = (q_disk + 2) % 4;
            r6_disks[p_disk][row * stripe..(row + 1) * stripe].copy_from_slice(&p);
            r6_disks[q_disk][row * stripe..(row + 1) * stripe].copy_from_slice(&q);
            r6_disks[c0_disk][row * stripe..(row + 1) * stripe].copy_from_slice(d0);
            r6_disks[c1_disk][row * stripe..(row + 1) * stripe].copy_from_slice(d1);
        }

        // Drop TWO disks simultaneously (disk #0 and disk #2)!
        let raid6_double_degraded = RaidReader::from_readers(
            RaidLevel::Raid6,
            stripe as u64,
            Raid5ParityLayout::LeftSynchronous,
            vec![
                None,
                Some((Arc::new(VecReader(r6_disks[1].clone())), 0)),
                None,
                Some((Arc::new(VecReader(r6_disks[3].clone())), 0)),
            ],
        )
        .unwrap();
        assert!(raid6_double_degraded.is_degraded());
        let mut out6 = vec![0u8; payload_len];
        let n6 = raid6_double_degraded.read_at(0, &mut out6).unwrap();
        assert_eq!(n6, payload_len);
        assert_eq!(hex::encode(Sha256::digest(&out6)), orig_hash);

        // 2. RAID 10 across 4 disks: mirror pair (0,1) + mirror pair (2,3), drop disk 0 and disk 3!
        let mut pair0 = Vec::new();
        let mut pair1 = Vec::new();
        for (idx, chunk) in original.chunks_exact(stripe).enumerate() {
            if idx % 2 == 0 {
                pair0.extend_from_slice(chunk);
            } else {
                pair1.extend_from_slice(chunk);
            }
        }
        let raid10 = RaidReader::from_readers(
            RaidLevel::Raid10,
            stripe as u64,
            Raid5ParityLayout::LeftSynchronous,
            vec![
                None, // disk 0 failed, fallback to mirror disk 1
                Some((Arc::new(VecReader(pair0)), 0)),
                Some((Arc::new(VecReader(pair1)), 0)),
                None, // disk 3 failed, primary disk 2 serves data
            ],
        )
        .unwrap();
        assert!(raid10.is_degraded());
        let mut out10 = vec![0u8; payload_len];
        let n10 = raid10.read_at(0, &mut out10).unwrap();
        assert_eq!(n10, payload_len);
        assert_eq!(hex::encode(Sha256::digest(&out10)), orig_hash);
    }
}
