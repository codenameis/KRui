//! Lossless RGBA8 Run-Length Encoding (`"KRFR"`) for streaming `krui-renderer` framebuffers.

/// 4-byte wire header magic identifying a compressed `KRFR` RGBA8 frame.
pub const FRAME_RLE_MAGIC: [u8; 4] = *b"KRFR";

/// Byte offset after `[magic: 4B][seq: 4B]` where frame dimensions and RLE payload start.
pub const KRFR_PAYLOAD_OFFSET: usize = 8;

/// Maximum uncompressed RGBA8 frame size accepted by [`decode_rle_rgba_frame`] (`128 MiB`).
const MAX_DECODED_FRAME_BYTES: usize = 128 * 1024 * 1024;

/// Encodes `width x height` tightly packed RGBA8 pixels into `"KRFR"` RLE binary format:
/// `[magic: "KRFR"][seq: u32 LE][width: u16 LE][height: u16 LE][runs: (count_minus_1: u8, r, g, b, a)...]`.
#[must_use]
pub fn encode_rle_rgba_frame(seq: u32, width: u16, height: u16, rgba: &[u8]) -> Vec<u8> {
    let pixel_count = usize::from(width).saturating_mul(usize::from(height));
    let expected_bytes = pixel_count.saturating_mul(4);
    let mut out = Vec::with_capacity(12 + (expected_bytes / 4).min(16_384));
    out.extend_from_slice(&FRAME_RLE_MAGIC);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    let Some(slice) = rgba.get(..expected_bytes).filter(|_| pixel_count > 0) else {
        out[8..12].copy_from_slice(&[0, 0, 0, 0]);
        return out;
    };
    let (pixels, _) = slice.as_chunks::<4>();
    let Some((&first, rest)) = pixels.split_first() else {
        return out;
    };
    let mut current = first;
    let mut run = 1_usize;
    for &px in rest {
        if px == current && run < 256 {
            run += 1;
        } else {
            out.push(u8::try_from(run - 1).unwrap_or(u8::MAX));
            out.extend_from_slice(&current);
            current = px;
            run = 1;
        }
    }
    out.push(u8::try_from(run - 1).unwrap_or(u8::MAX));
    out.extend_from_slice(&current);
    out
}

/// Decodes a `"KRFR"` RLE binary frame back into `(seq, width, height, rgba8)`.
pub fn decode_rle_rgba_frame(packet: &[u8]) -> Result<(u32, u16, u16, Vec<u8>), String> {
    let Some(header) = packet.get(..12) else {
        return Err("KRFR packet shorter than 12-byte header".to_string());
    };
    if header.get(..4) != Some(&FRAME_RLE_MAGIC[..]) {
        return Err("KRFR magic mismatch".to_string());
    }
    let seq = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let width = u16::from_le_bytes([header[8], header[9]]);
    let height = u16::from_le_bytes([header[10], header[11]]);
    let expected = usize::from(width)
        .saturating_mul(usize::from(height))
        .saturating_mul(4);
    if expected > MAX_DECODED_FRAME_BYTES {
        return Err("KRFR decoded frame exceeds 128 MiB cap".to_string());
    }
    let payload = packet.get(12..).unwrap_or(&[]);
    if !payload.len().is_multiple_of(5) {
        return Err("KRFR payload length is not a multiple of 5-byte RLE runs".to_string());
    }
    let mut out = Vec::with_capacity(expected);
    let (runs, _) = payload.as_chunks::<5>();
    'runs: for run_slice in runs {
        let count = usize::from(run_slice[0]) + 1;
        let px = [run_slice[1], run_slice[2], run_slice[3], run_slice[4]];
        for _ in 0..count {
            if out.len() >= expected {
                break 'runs;
            }
            out.extend_from_slice(&px);
        }
    }
    if out.len() != expected {
        return Err(format!(
            "KRFR pixel payload truncated: got {} bytes, expected {expected}",
            out.len()
        ));
    }
    Ok((seq, width, height, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle_round_trips_solid_and_mixed_pixels() {
        let mut rgba = Vec::new();
        for _ in 0..300 {
            rgba.extend_from_slice(&[10, 20, 30, 255]);
        }
        rgba.extend_from_slice(&[200, 100, 50, 128]);
        rgba.extend_from_slice(&[200, 100, 50, 128]);
        rgba.extend_from_slice(&[1, 2, 3, 4]);
        let encoded = encode_rle_rgba_frame(7, 303, 1, &rgba);
        assert!(encoded.len() < rgba.len());
        let (seq, w, h, decoded) = decode_rle_rgba_frame(&encoded).expect("decode krfr");
        assert_eq!((seq, w, h), (7, 303, 1));
        assert_eq!(decoded, rgba);
    }
}
