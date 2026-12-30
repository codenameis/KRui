//! Zero-allocation premultiplied RGBA8 -> RGB565 little-endian conversion with optional 4x4 Bayer
//! ordered dithering for 16-bit SPI TFT kiosk panels (`hx8357d` / `krui-kms`).

use krui_ui_types::DamageRect;

const BAYER_4X4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[inline(always)]
fn pack_rgb565_px(r: u8, g: u8, b: u8, d16: u16, dither: bool) -> [u8; 2] {
    let (r5, g6, b5) = if dither {
        let rb = (u16::from(r).saturating_add(d16 >> 1)).min(255) >> 3;
        let gb = (u16::from(g).saturating_add(d16 >> 2)).min(255) >> 2;
        let bb = (u16::from(b).saturating_add(d16 >> 1)).min(255) >> 3;
        (rb, gb, bb)
    } else {
        (u16::from(r) >> 3, u16::from(g) >> 2, u16::from(b) >> 3)
    };
    let px: u16 = (r5 << 11) | (g6 << 5) | b5;
    px.to_le_bytes()
}

fn encode_rgb565_row(
    src_row: &[u8],
    dst_row: &mut [u8],
    x_origin: usize,
    row_bayer: &[u8; 4],
    dither: bool,
) {
    let phase = x_origin & 3;
    let (src_chunks, src_rem) = src_row.as_chunks::<16>();
    let (dst_chunks, dst_rem) = dst_row.as_chunks_mut::<8>();
    if dither {
        let b0 = u16::from(row_bayer[phase]);
        let b1 = u16::from(row_bayer[(phase + 1) & 3]);
        let b2 = u16::from(row_bayer[(phase + 2) & 3]);
        let b3 = u16::from(row_bayer[(phase + 3) & 3]);
        for (src, out) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
            let p0 = pack_rgb565_px(src[0], src[1], src[2], b0, true);
            let p1 = pack_rgb565_px(src[4], src[5], src[6], b1, true);
            let p2 = pack_rgb565_px(src[8], src[9], src[10], b2, true);
            let p3 = pack_rgb565_px(src[12], src[13], src[14], b3, true);
            *out = [p0[0], p0[1], p1[0], p1[1], p2[0], p2[1], p3[0], p3[1]];
        }
        let rem_base = src_chunks.len() * 4;
        for (i, (&[r, g, b, _], out)) in src_rem
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_rem.as_chunks_mut::<2>().0.iter_mut())
            .enumerate()
        {
            let d16 = u16::from(row_bayer[(x_origin + rem_base + i) & 3]);
            *out = pack_rgb565_px(r, g, b, d16, true);
        }
    } else {
        for (src, out) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
            let p0 = pack_rgb565_px(src[0], src[1], src[2], 0, false);
            let p1 = pack_rgb565_px(src[4], src[5], src[6], 0, false);
            let p2 = pack_rgb565_px(src[8], src[9], src[10], 0, false);
            let p3 = pack_rgb565_px(src[12], src[13], src[14], 0, false);
            *out = [p0[0], p0[1], p1[0], p1[1], p2[0], p2[1], p3[0], p3[1]];
        }
        for (&[r, g, b, _], out) in src_rem
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_rem.as_chunks_mut::<2>().0.iter_mut())
        {
            *out = pack_rgb565_px(r, g, b, 0, false);
        }
    }
}

/// Converts tightly packed tile RGBA8 pixels (`region.width * region.height * 4`) into
/// little-endian RGB565 while preserving screen-space Bayer dither phase `(region.x, region.y)`.
pub fn convert_packed_rgba8_to_rgb565_le_dithered(
    tile_rgba_pm: &[u8],
    region: DamageRect,
    enable_bayer_dither: bool,
    out_rgb565_le: &mut [u8],
) -> usize {
    if region.is_empty() {
        return 0;
    }
    let Some(px_count) = (region.width as usize).checked_mul(region.height as usize) else {
        return 0;
    };
    let Some(src_bytes) = px_count.checked_mul(4) else {
        return 0;
    };
    let Some(dst_bytes) = px_count.checked_mul(2) else {
        return 0;
    };
    if tile_rgba_pm.len() < src_bytes || out_rgb565_le.len() < dst_bytes {
        return 0;
    }
    let src_row_bytes = region.width as usize * 4;
    let dst_row_bytes = region.width as usize * 2;
    for row in 0..region.height {
        let y = region.y.saturating_add(row) as usize;
        let row_bayer = &BAYER_4X4[y & 3];
        let s = row as usize * src_row_bytes;
        let d = row as usize * dst_row_bytes;
        encode_rgb565_row(
            &tile_rgba_pm[s..s + src_row_bytes],
            &mut out_rgb565_le[d..d + dst_row_bytes],
            region.x as usize,
            row_bayer,
            enable_bayer_dither,
        );
    }
    dst_bytes
}

/// Converts `region` inside a premultiplied RGBA8 framebuffer into little-endian RGB565 bytes in
/// `out_rgb565_le` (`region.width * region.height * 2` bytes minimum). Zero heap allocations.
pub fn convert_rgba8_to_rgb565_le_dithered(
    rgba_pm: &[u8],
    fb_width: u32,
    fb_height: u32,
    region: DamageRect,
    enable_bayer_dither: bool,
    out_rgb565_le: &mut [u8],
) -> usize {
    let rect = region.clamp_to(fb_width, fb_height);
    if rect.is_empty() {
        return 0;
    }
    let Some(px_count) = (rect.width as usize).checked_mul(rect.height as usize) else {
        return 0;
    };
    let Some(required_bytes) = px_count.checked_mul(2) else {
        return 0;
    };
    if out_rgb565_le.len() < required_bytes {
        return 0;
    }
    let Some(fb_stride) = (fb_width as usize).checked_mul(4) else {
        return 0;
    };
    let Some(fb_bytes) = fb_stride.checked_mul(fb_height as usize) else {
        return 0;
    };
    if rgba_pm.len() < fb_bytes {
        return 0;
    }
    let src_row_bytes = rect.width as usize * 4;
    let dst_row_bytes = rect.width as usize * 2;
    for row in 0..rect.height {
        let y = (rect.y + row) as usize;
        let row_bayer = &BAYER_4X4[y & 3];
        let s = y * fb_stride + rect.x as usize * 4;
        let d = row as usize * dst_row_bytes;
        encode_rgb565_row(
            &rgba_pm[s..s + src_row_bytes],
            &mut out_rgb565_le[d..d + dst_row_bytes],
            rect.x as usize,
            row_bayer,
            enable_bayer_dither,
        );
    }
    required_bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb565_preserves_solid_primaries_and_reduces_gradient_banding_with_dither() {
        let fb = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255,
        ];
        let mut out = [0_u8; 8];
        let n = convert_rgba8_to_rgb565_le_dithered(
            &fb,
            4,
            1,
            DamageRect::new(0, 0, 4, 1),
            true,
            &mut out,
        );
        assert_eq!(n, 8);
        assert_eq!(u16::from_le_bytes([out[0], out[1]]), 0x0000);
        assert_eq!(u16::from_le_bytes([out[2], out[3]]), 0xFFFF);
        assert_eq!(u16::from_le_bytes([out[4], out[5]]), 0xF800);
        assert_eq!(u16::from_le_bytes([out[6], out[7]]), 0x07E0);

        let mut grad = Vec::with_capacity(64 * 4);
        for x in 0..64_u8 {
            let v = 120 + (x / 16);
            grad.extend_from_slice(&[v, v, v, 255]);
        }
        let mut out_dither = vec![0_u8; 128];
        convert_rgba8_to_rgb565_le_dithered(
            &grad,
            64,
            1,
            DamageRect::new(0, 0, 64, 1),
            true,
            &mut out_dither,
        );
        let unique: std::collections::HashSet<u16> = out_dither
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        assert!(unique.len() >= 2);
    }
}
