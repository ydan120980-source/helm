use usage_engine::extended_sources::decode_deepseek;
use usage_engine::zstd_frame::{decompress_bounded, decompress_bounded_into, frame_end};

// Real frame produced by the Node reference runtime (zlib.zstdCompressSync).
const FRAME: [u8; 32] = [
    0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x17, 0xb9, 0x00, 0x00, 0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x20, 0x7a,
    0x73, 0x74, 0x64, 0x20, 0x66, 0x72, 0x61, 0x6d, 0x65, 0x20, 0x70, 0x61, 0x72, 0x69, 0x74, 0x79,
];

#[test]
fn real_frame_boundaries() {
    assert_eq!(frame_end(&FRAME, 0), Ok(Some(32)));
    let two = [FRAME, FRAME].concat();
    assert_eq!(frame_end(&two, 0), Ok(Some(32)));
    assert_eq!(frame_end(&two, 32), Ok(Some(64)));
    assert_eq!(frame_end(&FRAME, 32), Ok(None));
}

#[test]
fn partial_magic_is_incomplete_not_invalid() {
    assert_eq!(frame_end(&FRAME[..1], 0), Ok(None));
    assert_eq!(frame_end(&FRAME[..3], 0), Ok(None));
    assert_eq!(frame_end(&[0x28, 0xb5, 0x00], 0), Err("SOURCE_COMPRESSION_INVALID"));
    assert_eq!(frame_end(&[0x00, 0x00, 0x00, 0x00], 0), Err("SOURCE_COMPRESSION_INVALID"));
}

#[test]
fn truncated_frame_is_incomplete() {
    assert_eq!(frame_end(&FRAME[..4], 0), Ok(None));
    assert_eq!(frame_end(&FRAME[..5], 0), Ok(None));
    assert_eq!(frame_end(&FRAME[..10], 0), Ok(None));
}

#[test]
fn skippable_frames() {
    let mut bytes = vec![0x50, 0x2a, 0x4d, 0x18];
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 7]);
    assert_eq!(frame_end(&bytes, 0), Ok(Some(15)));
    let mut over = bytes.clone();
    over[4..8].copy_from_slice(&100u32.to_le_bytes());
    assert_eq!(frame_end(&over, 0), Ok(None));
    assert_eq!(frame_end(&bytes[..6], 0), Ok(None));
    let mut chained = bytes.clone();
    chained.extend_from_slice(&FRAME);
    assert_eq!(frame_end(&chained, 0), Ok(Some(15)));
    assert_eq!(frame_end(&chained, 15), Ok(Some(47)));
}

#[test]
fn reserved_descriptor_bit_rejected() {
    let mut bytes = FRAME;
    bytes[4] |= 8;
    assert_eq!(frame_end(&bytes, 0), Err("SOURCE_COMPRESSION_INVALID"));
}

#[test]
fn checksum_flag_extends_boundary() {
    let payload = b"checksum parity payload";
    let mut compressor = zstd::bulk::Compressor::new(3).unwrap();
    compressor
        .set_parameter(zstd::zstd_safe::CParameter::ChecksumFlag(true))
        .unwrap();
    let with = compressor.compress(payload).unwrap();
    let plain = zstd::stream::encode_all(&payload[..], 3).unwrap();
    let end_with = frame_end(&with, 0).unwrap().unwrap();
    let end_plain = frame_end(&plain, 0).unwrap().unwrap();
    assert_eq!(end_with, with.len());
    assert_eq!(end_plain, plain.len());
    assert_eq!(end_with, end_plain + 4);
}

#[test]
fn reserved_block_type_rejected() {
    // magic + descriptor(single-segment, no checksum, no dict, 1-byte content size)
    // then a block header with type 3 (reserved).
    let bytes = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x01, 0x07, 0x00, 0x00];
    // header 0x000007: last=1, type=(7>>1)&3=3 -> reserved
    assert_eq!(frame_end(&bytes, 0), Err("SOURCE_COMPRESSION_INVALID"));
}

#[test]
fn decompress_bounded_enforces_exact_limits_clears_dirty_out_and_blocks_bombs() {
    // 1. Empty slice is invalid.
    assert_eq!(decompress_bounded(b"", 1024), Err("SOURCE_COMPRESSION_INVALID"));

    // 2. Valid compressed empty payload with max_bytes = 0 succeeds; non-empty fails with TOO_LARGE.
    let empty_frame = zstd::stream::encode_all(&b""[..], 1).unwrap();
    assert_eq!(decompress_bounded(&empty_frame, 0), Ok(Vec::new()));
    let one_byte_frame = zstd::stream::encode_all(&b"a"[..], 1).unwrap();
    assert_eq!(decompress_bounded(&one_byte_frame, 0), Err("ZSTD_PAYLOAD_TOO_LARGE"));

    // 3. Corrupted frame, truncated frame, and valid frame + trailing garbage leave `out` empty.
    let mut out = b"stale-bytes".to_vec();
    assert_eq!(
        decompress_bounded_into(b"not-zstd", 1024, &mut out),
        Err("SOURCE_COMPRESSION_INVALID")
    );
    assert!(out.is_empty(), "out must be cleared on invalid frame");

    out.extend_from_slice(b"stale-bytes");
    assert_eq!(
        decompress_bounded_into(&FRAME[..10], 1024, &mut out),
        Err("SOURCE_COMPRESSION_INVALID")
    );
    assert!(out.is_empty(), "out must be cleared on truncated frame");

    let mut trailing = FRAME.to_vec();
    trailing.extend_from_slice(b"trailing-garbage");
    assert_eq!(
        decompress_bounded_into(&trailing, 1024, &mut out),
        Err("SOURCE_COMPRESSION_INVALID")
    );
    assert!(out.is_empty(), "out must be cleared on valid frame + trailing garbage");

    // 4. Multi-frame concatenated payload within limit succeeds and crossing limit rejects cleanly.
    let part1 = zstd::stream::encode_all(&b"hello "[..], 1).unwrap();
    let part2 = zstd::stream::encode_all(&b"world!"[..], 1).unwrap();
    let multi = [part1, part2].concat();
    assert_eq!(decompress_bounded(&multi, 12), Ok(b"hello world!".to_vec()));
    assert_eq!(
        decompress_bounded_into(&multi, 11, &mut out),
        Err("ZSTD_PAYLOAD_TOO_LARGE")
    );
    assert!(out.is_empty(), "out must be cleared on multi-frame oversize");

    // 5. Exact boundary: len == max_bytes must NOT double capacity to 2 * max_bytes; len == max_bytes + 1 rejected.
    let limit = 128 * 1024;
    let exact_payload: Vec<u8> = (0..limit).map(|i| (i % 251) as u8).collect();
    let exact_compressed = zstd::stream::encode_all(exact_payload.as_slice(), 1).unwrap();
    let mut exact_out = Vec::new();
    decompress_bounded_into(&exact_compressed, limit, &mut exact_out).unwrap();
    assert_eq!(exact_out, exact_payload);
    assert!(
        exact_out.capacity() <= limit,
        "exact max_bytes payload must not overshoot capacity past limit (got {} > {})",
        exact_out.capacity(),
        limit
    );

    let mut over_payload = exact_payload;
    over_payload.push(0x42);
    let over_compressed = zstd::stream::encode_all(over_payload.as_slice(), 1).unwrap();
    let mut over_out = Vec::new();
    assert_eq!(
        decompress_bounded_into(&over_compressed, limit, &mut over_out),
        Err("ZSTD_PAYLOAD_TOO_LARGE")
    );
    assert!(over_out.is_empty());
    assert!(
        over_out.capacity() <= limit,
        "max_bytes + 1 payload must not overshoot capacity past limit (got {} > {})",
        over_out.capacity(),
        limit
    );

    // 6. High-compression-ratio bomb (16 MiB zeros compressed to < 2 KiB) rejected with bounded capacity.
    let zeros = vec![0u8; 16 * 1024 * 1024];
    let bomb = zstd::stream::encode_all(zeros.as_slice(), 3).unwrap();
    assert!(bomb.len() < 4096, "16 MiB zero bomb should compress tightly");
    let bomb_limit = 64 * 1024;
    let mut bomb_out = Vec::new();
    assert_eq!(
        decompress_bounded_into(&bomb, bomb_limit, &mut bomb_out),
        Err("ZSTD_PAYLOAD_TOO_LARGE")
    );
    assert!(bomb_out.is_empty());
    assert!(
        bomb_out.capacity() <= bomb_limit,
        "bomb must keep buffer capacity bounded <= {} (got {})",
        bomb_limit,
        bomb_out.capacity()
    );
}

#[test]
fn decode_deepseek_streams_multi_frame_and_reports_truncated_tail() {
    let f1 = zstd::stream::encode_all(&b"{\"line\":1}\n"[..], 1).unwrap();
    let f2 = zstd::stream::encode_all(&b"{\"line\":2}\n"[..], 1).unwrap();
    let mut combined = [f1.as_slice(), f2.as_slice()].concat();
    let mut incomplete = false;
    let text = decode_deepseek(&combined, true, &mut || incomplete = true).unwrap();
    assert!(!incomplete);
    assert_eq!(text, "{\"line\":1}\n{\"line\":2}\n");

    // Append truncated third frame header: preserves decoded prefix and signals incomplete.
    combined.extend_from_slice(&FRAME[..6]);
    let text2 = decode_deepseek(&combined, true, &mut || incomplete = true).unwrap();
    assert!(incomplete);
    assert_eq!(text2, "{\"line\":1}\n{\"line\":2}\n");

    // Corrupt magic fails cleanly.
    let err = decode_deepseek(b"not-zstd", true, &mut || {}).unwrap_err();
    assert_eq!(err, "SOURCE_COMPRESSION_INVALID");
}