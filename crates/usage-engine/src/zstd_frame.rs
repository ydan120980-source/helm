use std::io::{self, Read, Seek, SeekFrom};

const INVALID: &str = "SOURCE_COMPRESSION_INVALID";
const TOO_LARGE: &str = "ZSTD_PAYLOAD_TOO_LARGE";
const INITIAL_HINT_CAP: usize = 256 * 1024;
const STREAM_CHUNK_BYTES: usize = 32 * 1024;
pub const DEFAULT_ZSTD_WINDOW_LOG_MAX: u32 = 27;

/// Streaming zstd decompression bounded to `max_bytes` reusing a caller-owned `DCtx` and output
/// buffer without allocating a 128 KiB `BufReader` or doubling capacity past `max_bytes`.
///
/// NOTE: `zstd::bulk::decompress(bytes, max_bytes)` without the `experimental` feature always
/// calls `Vec::with_capacity(max_bytes)` up front and never shrinks it — loading 500+ rows with
/// a 64 MiB cap commits 32+ GiB of virtual memory and crashes Windows (`STATUS_COMMITMENT_LIMIT`).
pub fn decompress_bounded_with_dctx(
    bytes: &[u8],
    max_bytes: usize,
    dctx: &mut zstd::zstd_safe::DCtx<'static>,
    out: &mut Vec<u8>,
) -> Result<(), &'static str> {
    out.clear();
    if bytes.is_empty() {
        return Err(INVALID);
    }
    dctx.reset(zstd::zstd_safe::ResetDirective::SessionAndParameters)
        .map_err(|_| INVALID)?;
    let mut decoder = zstd::stream::read::Decoder::with_context(bytes, dctx);
    decoder
        .window_log_max(DEFAULT_ZSTD_WINDOW_LOG_MAX)
        .map_err(|_| INVALID)?;
    let hint = bytes
        .len()
        .saturating_mul(4)
        .min(max_bytes)
        .min(INITIAL_HINT_CAP);
    if out.capacity() < hint {
        out.reserve_exact(hint - out.len());
    }
    let mut chunk = [0u8; STREAM_CHUNK_BYTES];
    loop {
        match decoder.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let next_len = match out.len().checked_add(n) {
                    Some(v) if v <= max_bytes => v,
                    _ => {
                        out.clear();
                        return Err(TOO_LARGE);
                    }
                };
                if next_len > out.capacity() {
                    let target_cap = out
                        .capacity()
                        .saturating_mul(2)
                        .max(next_len)
                        .min(max_bytes);
                    out.reserve_exact(target_cap - out.len());
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                out.clear();
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

/// Streaming zstd decompression bounded to `max_bytes` into a caller-supplied output buffer.
pub fn decompress_bounded_into(
    bytes: &[u8],
    max_bytes: usize,
    out: &mut Vec<u8>,
) -> Result<(), &'static str> {
    let mut dctx = zstd::zstd_safe::DCtx::create();
    decompress_bounded_with_dctx(bytes, max_bytes, &mut dctx, out)
}

/// Allocates a tightly-sized `Vec<u8>` via bounded streaming zstd decompression.
pub fn decompress_bounded(bytes: &[u8], max_bytes: usize) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    decompress_bounded_into(bytes, max_bytes, &mut out)?;
    if out.capacity() > out.len().saturating_mul(2).max(4096) {
        out.shrink_to_fit();
    }
    Ok(out)
}

pub fn frame_end(bytes: &[u8], start: usize) -> Result<Option<usize>, &'static str> {
    let magic = [0x28u8, 0xb5, 0x2f, 0xfd];
    let remaining = bytes.len() - start;
    if remaining < 4 {
        if bytes[start..] != magic[..remaining] {
            return Err(INVALID);
        }
        return Ok(None);
    }
    let code = u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap());
    if (0x184d2a50..=0x184d2a5f).contains(&code) {
        if remaining < 8 {
            return Ok(None);
        }
        let end = start
            + 8
            + u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap()) as usize;
        return Ok(if end <= bytes.len() { Some(end) } else { None });
    }
    if code != 0xfd2fb528 {
        return Err(INVALID);
    }
    if remaining < 5 {
        return Ok(None);
    }
    let descriptor = bytes[start + 4];
    let single = descriptor & 32 != 0;
    if descriptor & 8 != 0 {
        return Err(INVALID);
    }
    let content_bytes = [if single { 1 } else { 0 }, 2, 4, 8][(descriptor >> 6) as usize];
    let mut offset = start
        + 5
        + if single { 0 } else { 1 }
        + [0, 1, 2, 4][(descriptor & 3) as usize]
        + content_bytes;
    if offset > bytes.len() {
        return Ok(None);
    }
    loop {
        if offset + 3 > bytes.len() {
            return Ok(None);
        }
        let header = bytes[offset] as u32
            | (bytes[offset + 1] as u32) << 8
            | (bytes[offset + 2] as u32) << 16;
        let kind = (header >> 1) & 3;
        if kind == 3 {
            return Err(INVALID);
        }
        offset += 3 + if kind == 1 { 1 } else { (header >> 3) as usize };
        if offset > bytes.len() {
            return Ok(None);
        }
        if header & 1 != 0 {
            break;
        }
    }
    if descriptor & 4 != 0 {
        offset += 4;
    }
    Ok(if offset <= bytes.len() {
        Some(offset)
    } else {
        None
    })
}

pub(crate) fn complete_frames(reader: &mut (impl Read + Seek), length: u64) -> io::Result<u64> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, INVALID);
    let magic = [0x28u8, 0xb5, 0x2f, 0xfd];
    let mut frame = 0;
    while frame < length {
        reader.seek(SeekFrom::Start(frame))?;
        let remaining = length - frame;
        let mut head = [0; 4];
        if remaining < 4 {
            let count = remaining as usize;
            reader.read_exact(&mut head[..count])?;
            if head[..count] != magic[..count] {
                return Err(invalid());
            }
            return Ok(frame);
        }
        reader.read_exact(&mut head)?;
        let code = u32::from_le_bytes(head);
        if (0x184d2a50..=0x184d2a5f).contains(&code) {
            if remaining < 8 {
                return Ok(frame);
            }
            reader.read_exact(&mut head)?;
            let end = frame + 8 + u64::from(u32::from_le_bytes(head));
            if end > length {
                return Ok(frame);
            }
            frame = end;
            continue;
        }
        if head != magic {
            return Err(invalid());
        }
        if remaining < 5 {
            return Ok(frame);
        }
        let mut descriptor = [0];
        reader.read_exact(&mut descriptor)?;
        let descriptor = descriptor[0];
        if descriptor & 8 != 0 {
            return Err(invalid());
        }
        let single = descriptor & 32 != 0;
        let content_bytes = [u64::from(single), 2, 4, 8][(descriptor >> 6) as usize];
        let mut offset = frame
            + 5
            + u64::from(!single)
            + [0, 1, 2, 4][(descriptor & 3) as usize]
            + content_bytes;
        loop {
            if offset + 3 > length {
                return Ok(frame);
            }
            reader.seek(SeekFrom::Start(offset))?;
            let mut bytes = [0; 4];
            reader.read_exact(&mut bytes[..3])?;
            let header = u32::from_le_bytes(bytes);
            let kind = (header >> 1) & 3;
            if kind == 3 {
                return Err(invalid());
            }
            offset += 3 + if kind == 1 { 1 } else { u64::from(header >> 3) };
            if offset > length {
                return Ok(frame);
            }
            if header & 1 != 0 {
                break;
            }
        }
        if descriptor & 4 != 0 {
            offset += 4;
        }
        if offset > length {
            return Ok(frame);
        }
        frame = offset;
    }
    Ok(frame)
}
