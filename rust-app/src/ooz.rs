use std::cmp;
use std::sync::atomic::{AtomicUsize, Ordering};

extern "C" {
    fn ooz_decompress(src: *const u8, src_len: usize, dst: *mut u8, dst_len: usize) -> i32;
}

/// Decompresses a single Oodle Kraken block into an exact-sized vector.
/// Allocates 64 bytes of trailing scratch headroom as required by `kraken_core`.
pub fn decompress_block(src: &[u8], want: usize) -> Result<Vec<u8>, String> {
    if want == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0u8; want + 64];
    let n = unsafe { ooz_decompress(src.as_ptr(), src.len(), buf.as_mut_ptr(), want) };
    if n != want as i32 {
        return Err(format!("block decompress failed: got {}, want {}", n, want));
    }
    buf.truncate(want);
    Ok(buf)
}

#[inline]
fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn le_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

/// Decompresses a PoE 2 `.bundle.bin` container into raw uncompressed bytes.
pub fn decompress_bundle(raw: &[u8]) -> Result<Vec<u8>, String> {
    decompress_bundle_internal(raw, true)
}

fn decompress_bundle_internal(raw: &[u8], allow_parallel: bool) -> Result<Vec<u8>, String> {
    if raw.len() < 60 {
        return Err("bundle header too short".to_string());
    }
    let hp = le_u32(raw, 8) as usize;
    let uns = le_u64(raw, 20) as usize;
    let cnt = le_u32(raw, 36) as usize;
    let gran = le_u32(raw, 40) as usize;
    let sizes_off = 60usize;
    let sizes_end = sizes_off
        .checked_add(cnt.saturating_mul(4))
        .ok_or("bundle block count overflow")?;
    let payload_off = cmp::max(sizes_end, 12usize.saturating_add(hp));
    if raw.len() < payload_off {
        return Err("bundle truncated before compressed blocks".to_string());
    }
    if cnt == 0 {
        return Ok(Vec::new());
    }

    let mut slices = Vec::with_capacity(cnt);
    let mut pos = payload_off;
    for i in 0..cnt {
        let cs = le_u32(raw, sizes_off + i * 4) as usize;
        let end = pos.checked_add(cs).ok_or("bundle block offset overflow")?;
        if end > raw.len() {
            return Err(format!("block {} extends past bundle end", i));
        }
        let want = if i + 1 < cnt {
            gran
        } else {
            uns.saturating_sub(gran * (cnt - 1))
        };
        slices.push((&raw[pos..end], want));
        pos = end;
    }

    if !allow_parallel || cnt < 6 {
        let mut out = Vec::with_capacity(uns);
        for (i, (src, want)) in slices.iter().enumerate() {
            let mut blk = vec![0u8; want + 64];
            let n = unsafe { ooz_decompress(src.as_ptr(), src.len(), blk.as_mut_ptr(), *want) };
            if n != *want as i32 {
                return Err(format!("block {} failed: got {} want {}", i, n, want));
            }
            out.extend_from_slice(&blk[..*want]);
        }
        return Ok(out);
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4)
        .min(cnt);
    let next_idx = AtomicUsize::new(0);
    let results: Vec<Result<Vec<u8>, String>> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        let slices_ref = &slices;
        let next_ref = &next_idx;
        for _ in 0..workers {
            handles.push(s.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let i = next_ref.fetch_add(1, Ordering::Relaxed);
                    if i >= slices_ref.len() {
                        break;
                    }
                    let (src, want) = slices_ref[i];
                    let res = decompress_block(src, want)
                        .map_err(|e| format!("block {} failed: {}", i, e));
                    local.push((i, res));
                }
                local
            }));
        }
        let mut ordered: Vec<Option<Result<Vec<u8>, String>>> = vec![None; cnt];
        for h in handles {
            for (i, res) in h.join().unwrap_or_default() {
                ordered[i] = Some(res);
            }
        }
        ordered
            .into_iter()
            .enumerate()
            .map(|(i, opt)| opt.unwrap_or_else(|| Err(format!("missing block {}", i))))
            .collect()
    });

    let mut out = Vec::with_capacity(uns);
    for blk in results {
        out.extend_from_slice(&blk?);
    }
    Ok(out)
}

/// Packs uncompressed bytes as an uncompressed Oodle raw bundle (`0xCC 0x06` blocks),
/// matching `patch_tw.raw_bundle` byte-for-byte.
pub fn build_raw_bundle(data: &[u8], gran: usize) -> Vec<u8> {
    let chunk_iter: Vec<&[u8]> = if data.is_empty() {
        vec![&[] as &[u8]]
    } else {
        data.chunks(gran).collect()
    };
    let cnt = chunk_iter.len();
    let total_payload: usize = chunk_iter.iter().map(|b| 2 + b.len()).sum();
    let head_len = 48 + 4 * cnt;
    let mut out = Vec::with_capacity(12 + head_len + total_payload);

    // 12-byte outer bundle header
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(total_payload as u32).to_le_bytes());
    out.extend_from_slice(&(head_len as u32).to_le_bytes());

    // 48-byte inner header (<IIQQII4I)
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(data.len() as u64).to_le_bytes());
    out.extend_from_slice(&(total_payload as u64).to_le_bytes());
    out.extend_from_slice(&(cnt as u32).to_le_bytes());
    out.extend_from_slice(&(gran as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);

    for blk in &chunk_iter {
        out.extend_from_slice(&((2 + blk.len()) as u32).to_le_bytes());
    }
    for blk in chunk_iter {
        out.push(0xcc);
        out.push(0x06);
        out.extend_from_slice(blk);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_bundle_roundtrip_single_and_multi_block() {
        let sample = vec![0x41u8; 300_000];
        let packed = build_raw_bundle(&sample, 262_144);
        let unpacked = decompress_bundle(&packed).unwrap();
        assert_eq!(unpacked, sample);
    }

    #[test]
    fn raw_bundle_parallel_blocks_roundtrip() {
        let mut sample = vec![0u8; 1_900_000];
        for (i, b) in sample.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let packed = build_raw_bundle(&sample, 262_144);
        let unpacked = decompress_bundle(&packed).unwrap();
        assert_eq!(unpacked, sample);
    }
}
