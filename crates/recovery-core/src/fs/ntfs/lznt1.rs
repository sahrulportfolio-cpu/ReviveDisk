/// Decompresses an NTFS LZNT1 compressed compression unit (composed of 4096-byte chunks).
/// Returns the decompressed bytes (up to `expected_len`).
pub fn decompress_lznt1(input: &[u8], expected_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(expected_len.min(64 * 1024));
    let mut pos = 0usize;

    while pos + 2 <= input.len() && out.len() < expected_len {
        let header = u16::from_le_bytes([input[pos], input[pos + 1]]);
        pos += 2;
        if header == 0 {
            break;
        }

        let chunk_len = ((header & 0x0FFF) as usize) + 1;
        let is_compressed = (header & 0x8000) != 0;

        if pos + chunk_len > input.len() {
            break;
        }
        let chunk = &input[pos..pos + chunk_len];
        pos += chunk_len;

        if !is_compressed {
            let take = chunk.len().min(expected_len - out.len());
            out.extend_from_slice(&chunk[..take]);
            continue;
        }

        let chunk_out_start = out.len();
        let mut cpos = 0usize;

        while cpos < chunk.len() && out.len() < expected_len {
            let flags = chunk[cpos];
            cpos += 1;

            for bit in 0..8 {
                if cpos >= chunk.len() || out.len() >= expected_len {
                    break;
                }
                if (flags & (1 << bit)) == 0 {
                    // Literal byte
                    out.push(chunk[cpos]);
                    cpos += 1;
                } else {
                    // Back-reference token (2 bytes)
                    if cpos + 2 > chunk.len() {
                        break;
                    }
                    let token = u16::from_le_bytes([chunk[cpos], chunk[cpos + 1]]);
                    cpos += 2;

                    let produced_in_chunk = out.len() - chunk_out_start;
                    if produced_in_chunk == 0 {
                        break;
                    }

                    // Dynamic split of displacement vs length bits per Microsoft MS-XCA / NTFS LZNT1 spec
                    let mut shift = 12u32;
                    let mut mask = 0x0FFFu16;
                    let mut threshold = 0x10usize;
                    while produced_in_chunk > threshold && shift > 4 {
                        shift -= 1;
                        mask >>= 1;
                        threshold <<= 1;
                    }
                    // Actually calculate exact l_mask from produced_in_chunk - 1:
                    let i = produced_in_chunk - 1;
                    let mut l_shift = 12u32;
                    let mut i_tmp = i;
                    while i_tmp >= 0x10 {
                        l_shift = l_shift.saturating_sub(1);
                        i_tmp >>= 1;
                    }
                    let _ = (shift, mask);
                    let l_mask = (1u16 << l_shift) - 1;
                    let length = ((token & l_mask) as usize) + 3;
                    let disp = ((token >> l_shift) as usize) + 1;

                    if disp > produced_in_chunk {
                        break;
                    }
                    for _ in 0..length {
                        if out.len() >= expected_len {
                            break;
                        }
                        let b = out[out.len() - disp];
                        out.push(b);
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompresses_lznt1_literal_and_backref_chunk() {
        // Uncompressed chunk: "ABCD" -> header = (4-1) | 0x3000 = 0x3003 (uncompressed flag bit 15 = 0)
        let raw_chunk = [0x03, 0x30, b'A', b'B', b'C', b'D', 0x00, 0x00];
        assert_eq!(decompress_lznt1(&raw_chunk, 4), b"ABCD");

        // Compressed chunk encoding "AAAAAAAA" (8x 'A'):
        // flags = 0b0000_0010 (bit0=literal 'A', bit1=backref disp=1, len=7)
        // produced_in_chunk = 1 -> i=0 -> l_shift=12, l_mask=0x0FFF
        // token = ((disp - 1) << 12) | (len - 3) = (0 << 12) | 4 = 0x0004
        // payload = [0x02, b'A', 0x04, 0x00] (len = 4) -> header = (4-1) | 0xB000 = 0xB003
        let comp = [0x03, 0xB0, 0x02, b'A', 0x04, 0x00, 0x00, 0x00];
        assert_eq!(decompress_lznt1(&comp, 8), b"AAAAAAAA");
    }
}
