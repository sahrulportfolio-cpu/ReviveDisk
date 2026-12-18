use crate::fs::ntfs::datarun::decode_data_runs;
use crate::types::DataRun;

pub const ATTR_STANDARD_INFO: u32 = 0x10;
pub const ATTR_ATTRIBUTE_LIST: u32 = 0x20;
pub const ATTR_FILE_NAME: u32 = 0x30;
pub const ATTR_DATA: u32 = 0x80;
pub const ATTR_END: u32 = 0xFFFF_FFFF;

pub const MFT_FLAG_IN_USE: u16 = 0x0001;
pub const MFT_FLAG_DIRECTORY: u16 = 0x0002;

/// Convert Windows FILETIME (100-ns intervals since 1601-01-01) to Unix seconds.
pub fn filetime_to_unix_secs(ft: u64) -> Option<i64> {
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let secs = ft / 10_000_000;
    if secs < EPOCH_DIFF_SECS {
        return None;
    }
    Some((secs - EPOCH_DIFF_SECS) as i64)
}

#[derive(Debug, Clone)]
pub struct ParsedFileName {
    pub parent_record: u64,
    pub name: String,
    pub namespace: u8,
    pub created_unix: Option<i64>,
    pub modified_unix: Option<i64>,
    pub real_size: u64,
}

#[derive(Debug, Clone)]
pub struct ParsedDataExtent {
    pub lowest_vcn: u64,
    pub runs: Vec<DataRun>,
    pub real_size: u64,
    pub initialized_size: u64,
    pub is_compressed: bool,
    pub is_encrypted: bool,
    pub compression_unit_clusters: u64,
}

#[derive(Debug, Clone)]
pub enum ParsedData {
    Resident {
        offset_in_record: usize,
        length: usize,
    },
    NonResident(ParsedDataExtent),
}

#[derive(Debug, Clone)]
pub struct ParsedMftRecord {
    pub record_number: u64,
    pub flags: u16,
    pub base_record: u64,
    pub created_unix: Option<i64>,
    pub modified_unix: Option<i64>,
    pub file_name: Option<ParsedFileName>,
    pub unnamed_data: Option<ParsedData>,
    pub fixup_valid: bool,
}

impl ParsedMftRecord {
    pub fn is_in_use(&self) -> bool {
        (self.flags & MFT_FLAG_IN_USE) != 0
    }

    pub fn is_directory(&self) -> bool {
        (self.flags & MFT_FLAG_DIRECTORY) != 0
    }
}

/// Applies the NTFS Update Sequence Array (USA) fixup in-place to a raw MFT record buffer.
/// Returns `true` if all sector update sequence numbers matched cleanly.
pub fn apply_mft_fixup(record: &mut [u8]) -> bool {
    if record.len() < 48 || &record[0..4] != b"FILE" {
        return false;
    }
    let usa_offset = u16::from_le_bytes([record[4], record[5]]) as usize;
    let usa_count = u16::from_le_bytes([record[6], record[7]]) as usize;

    if usa_count < 2 || usa_offset < 42 || usa_offset + usa_count * 2 > record.len() {
        return false;
    }

    let usn0 = record[usa_offset];
    let usn1 = record[usa_offset + 1];
    let mut all_matched = true;

    for i in 1..usa_count {
        let sector_end = i * 512;
        if sector_end > record.len() {
            break;
        }
        let end_off = sector_end - 2;
        if record[end_off] != usn0 || record[end_off + 1] != usn1 {
            all_matched = false;
        }
        let orig0 = record[usa_offset + i * 2];
        let orig1 = record[usa_offset + i * 2 + 1];
        record[end_off] = orig0;
        record[end_off + 1] = orig1;
    }

    all_matched
}

/// Parses a single MFT record (applies fixup on a mutable copy/slice first).
pub fn parse_mft_record(record_index: u64, raw: &mut [u8]) -> Option<ParsedMftRecord> {
    if raw.len() < 48 || &raw[0..4] != b"FILE" {
        return None;
    }

    let fixup_valid = apply_mft_fixup(raw);

    let first_attr_offset = u16::from_le_bytes([raw[0x14], raw[0x15]]) as usize;
    let flags = u16::from_le_bytes([raw[0x16], raw[0x17]]);
    let used_size = u32::from_le_bytes([raw[0x18], raw[0x19], raw[0x1A], raw[0x1B]]) as usize;
    let base_ref = u64::from_le_bytes(raw[0x20..0x28].try_into().ok()?);
    let base_record = base_ref & 0x0000_FFFF_FFFF_FFFF;

    if first_attr_offset < 42 || first_attr_offset >= raw.len() {
        return None;
    }
    let limit = used_size.min(raw.len());

    let mut std_created: Option<i64> = None;
    let mut std_modified: Option<i64> = None;
    let mut best_name: Option<ParsedFileName> = None;
    let mut unnamed_data: Option<ParsedData> = None;

    let mut pos = first_attr_offset;
    let mut guard_iters = 0usize;

    while pos + 8 <= limit && guard_iters < 256 {
        guard_iters += 1;
        let attr_type = u32::from_le_bytes(raw[pos..pos + 4].try_into().ok()?);
        if attr_type == ATTR_END || attr_type == 0 {
            break;
        }
        let attr_len = u32::from_le_bytes(raw[pos + 4..pos + 8].try_into().ok()?) as usize;
        if attr_len < 16 || pos + attr_len > raw.len() {
            break;
        }

        let attr = &raw[pos..pos + attr_len];
        let non_resident = attr[8] != 0;
        let name_len = attr[9] as usize;
        let attr_flags = u16::from_le_bytes([attr[12], attr[13]]);

        match attr_type {
            ATTR_STANDARD_INFO if !non_resident => {
                if attr.len() >= 24 {
                    let val_len =
                        u32::from_le_bytes(attr[16..20].try_into().unwrap()) as usize;
                    let val_off =
                        u16::from_le_bytes(attr[20..22].try_into().unwrap()) as usize;
                    if val_len >= 16 && val_off + val_len <= attr.len() {
                        let v = &attr[val_off..val_off + val_len];
                        let created = u64::from_le_bytes(v[0..8].try_into().unwrap());
                        let modified = u64::from_le_bytes(v[8..16].try_into().unwrap());
                        let mft_changed = if val_len >= 24 {
                            filetime_to_unix_secs(u64::from_le_bytes(v[16..24].try_into().unwrap()))
                        } else {
                            None
                        };
                        std_created = filetime_to_unix_secs(created).or(mft_changed);
                        std_modified = filetime_to_unix_secs(modified).or(mft_changed);
                    }
                }
            }
            ATTR_FILE_NAME if !non_resident => {
                if attr.len() >= 24 {
                    let val_len =
                        u32::from_le_bytes(attr[16..20].try_into().unwrap()) as usize;
                    let val_off =
                        u16::from_le_bytes(attr[20..22].try_into().unwrap()) as usize;
                    if val_len >= 66 && val_off + val_len <= attr.len() {
                        if let Some(parsed_fn) =
                            parse_file_name_attr(&attr[val_off..val_off + val_len])
                        {
                            let replace = match &best_name {
                                None => true,
                                Some(prev) => {
                                    namespace_priority(parsed_fn.namespace)
                                        > namespace_priority(prev.namespace)
                                }
                            };
                            if replace {
                                best_name = Some(parsed_fn);
                            }
                        }
                    }
                }
            }
            ATTR_DATA if name_len == 0 => {
                // Only inspect the default unnamed data stream (ignore :Zone.Identifier, etc.)
                if !non_resident {
                    if attr.len() >= 24 {
                        let val_len =
                            u32::from_le_bytes(attr[16..20].try_into().unwrap()) as usize;
                        let val_off =
                            u16::from_le_bytes(attr[20..22].try_into().unwrap()) as usize;
                        if val_off + val_len <= attr.len() {
                            unnamed_data = Some(ParsedData::Resident {
                                offset_in_record: pos + val_off,
                                length: val_len,
                            });
                        }
                    }
                } else if attr.len() >= 64 {
                    let lowest_vcn = u64::from_le_bytes(attr[16..24].try_into().unwrap());
                    let runs_offset =
                        u16::from_le_bytes(attr[32..34].try_into().unwrap()) as usize;
                    let comp_unit = u16::from_le_bytes(attr[34..36].try_into().unwrap());
                    let real_size = u64::from_le_bytes(attr[48..56].try_into().unwrap());
                    let initialized_size = u64::from_le_bytes(attr[56..64].try_into().unwrap());
                    let is_compressed = (attr_flags & 0x0001) != 0 || comp_unit > 0;
                    let is_encrypted = (attr_flags & 0x4000) != 0;
                    let compression_unit_clusters = if comp_unit > 0 && comp_unit <= 12 {
                        1u64 << comp_unit
                    } else if is_compressed {
                        16
                    } else {
                        0
                    };

                    if runs_offset < attr.len() {
                        let runs = decode_data_runs(&attr[runs_offset..]);
                        let extent = ParsedDataExtent {
                            lowest_vcn,
                            runs,
                            real_size,
                            initialized_size,
                            is_compressed,
                            is_encrypted,
                            compression_unit_clusters,
                        };
                        match &mut unnamed_data {
                            Some(ParsedData::NonResident(existing)) => {
                                existing.runs.extend(extent.runs);
                                existing.is_compressed |= extent.is_compressed;
                                existing.is_encrypted |= extent.is_encrypted;
                                if existing.compression_unit_clusters == 0 {
                                    existing.compression_unit_clusters =
                                        extent.compression_unit_clusters;
                                }
                                if extent.lowest_vcn == 0 {
                                    existing.real_size = extent.real_size;
                                    existing.initialized_size = extent.initialized_size;
                                }
                            }
                            _ => {
                                unnamed_data = Some(ParsedData::NonResident(extent));
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        pos += attr_len;
    }

    let created_unix = std_created.or_else(|| best_name.as_ref().and_then(|n| n.created_unix));
    let modified_unix = std_modified.or_else(|| best_name.as_ref().and_then(|n| n.modified_unix));

    Some(ParsedMftRecord {
        record_number: record_index,
        flags,
        base_record,
        created_unix,
        modified_unix,
        file_name: best_name,
        unnamed_data,
        fixup_valid,
    })
}

fn namespace_priority(ns: u8) -> u8 {
    match ns {
        1 => 4, // Win32
        3 => 3, // Win32 & DOS
        0 => 2, // POSIX
        2 => 1, // DOS 8.3 short name (lowest priority)
        _ => 0,
    }
}

fn parse_file_name_attr(v: &[u8]) -> Option<ParsedFileName> {
    if v.len() < 66 {
        return None;
    }
    let parent_ref = u64::from_le_bytes(v[0..8].try_into().ok()?);
    let parent_record = parent_ref & 0x0000_FFFF_FFFF_FFFF;
    let created = u64::from_le_bytes(v[8..16].try_into().ok()?);
    let modified = u64::from_le_bytes(v[16..24].try_into().ok()?);
    let real_size = u64::from_le_bytes(v[48..56].try_into().ok()?);
    let name_len = v[64] as usize;
    let namespace = v[65];

    if 66 + name_len * 2 > v.len() {
        return None;
    }

    let utf16: Vec<u16> = v[66..66 + name_len * 2]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let name = String::from_utf16_lossy(&utf16);

    Some(ParsedFileName {
        parent_record,
        name,
        namespace,
        created_unix: filetime_to_unix_secs(created),
        modified_unix: filetime_to_unix_secs(modified),
        real_size,
    })
}
