//! Multiscale separable box-blur kernels and fixed-point bilinear sampling.

pub(in crate::tiny_skia_backend) fn blur_sub_pixmap_multiscale(
    src: &[u8],
    full_w: usize,
    (sx0, sy0): (usize, usize),
    (sw, sh): (usize, usize),
    radius: usize,
    ds: usize,
) -> (usize, usize, Vec<u8>) {
    if ds == 1 {
        let mut sub = extract_sub_pixmap(src, full_w, (sx0, sy0), (sw, sh));
        let mut scratch = vec![0_u8; sw * sh * 4];
        for _ in 0..2 {
            box_blur_horizontal(&sub, &mut scratch, sw, sh, radius);
            box_blur_vertical(&scratch, &mut sub, sw, sh, radius);
        }
        return (sw, sh, sub);
    }
    let (dw, dh) = (sw.div_ceil(ds), sh.div_ceil(ds));
    let mut small = downsample_box_sub(src, full_w, (sx0, sy0), (sw, sh), (dw, dh), ds);
    let mut scratch = vec![0_u8; dw * dh * 4];
    let r_small = (radius / ds).max(1);
    for _ in 0..2 {
        box_blur_horizontal(&small, &mut scratch, dw, dh, r_small);
        box_blur_vertical(&scratch, &mut small, dw, dh, r_small);
    }
    (dw, dh, small)
}

#[inline]
pub(in crate::tiny_skia_backend) fn sample_blurred_bilinear(
    buf: &[u8],
    bw: usize,
    bh: usize,
    ds: usize,
    lx: usize,
    ly: usize,
) -> [u8; 4] {
    if ds <= 1 {
        let idx = (ly.min(bh - 1) * bw + lx.min(bw - 1)) * 4;
        return [buf[idx], buf[idx + 1], buf[idx + 2], buf[idx + 3]];
    }
    let ds_i = ds as i32;
    let qx = (((lx as i32 * 2 + 1) * 128) / ds_i - 128).clamp(0, ((bw - 1) * 256) as i32);
    let qy = (((ly as i32 * 2 + 1) * 128) / ds_i - 128).clamp(0, ((bh - 1) * 256) as i32);
    let (x0, wx) = ((qx >> 8) as usize, (qx & 255) as u32);
    let (y0, wy) = ((qy >> 8) as usize, (qy & 255) as u32);
    let x1 = if wx == 0 { x0 } else { (x0 + 1).min(bw - 1) };
    let y1 = if wy == 0 { y0 } else { (y0 + 1).min(bh - 1) };
    let (inv_wx, inv_wy) = (256 - wx, 256 - wy);
    let (p00, p10) = ((y0 * bw + x0) * 4, (y0 * bw + x1) * 4);
    let (p01, p11) = ((y1 * bw + x0) * 4, (y1 * bw + x1) * 4);
    [
        bilerp_u8(
            buf[p00],
            buf[p10],
            buf[p01],
            buf[p11],
            (wx, inv_wx),
            (wy, inv_wy),
        ),
        bilerp_u8(
            buf[p00 + 1],
            buf[p10 + 1],
            buf[p01 + 1],
            buf[p11 + 1],
            (wx, inv_wx),
            (wy, inv_wy),
        ),
        bilerp_u8(
            buf[p00 + 2],
            buf[p10 + 2],
            buf[p01 + 2],
            buf[p11 + 2],
            (wx, inv_wx),
            (wy, inv_wy),
        ),
        bilerp_u8(
            buf[p00 + 3],
            buf[p10 + 3],
            buf[p01 + 3],
            buf[p11 + 3],
            (wx, inv_wx),
            (wy, inv_wy),
        ),
    ]
}

#[inline]
fn bilerp_u8(
    c00: u8,
    c10: u8,
    c01: u8,
    c11: u8,
    (wx, inv_wx): (u32, u32),
    (wy, inv_wy): (u32, u32),
) -> u8 {
    let top = c00 as u32 * inv_wx + c10 as u32 * wx;
    let bot = c01 as u32 * inv_wx + c11 as u32 * wx;
    ((top * inv_wy + bot * wy + 32_768) >> 16) as u8
}

fn downsample_box_sub(
    src: &[u8],
    full_w: usize,
    (sx0, sy0): (usize, usize),
    (sw, sh): (usize, usize),
    (dw, dh): (usize, usize),
    ds: usize,
) -> Vec<u8> {
    let mut out = vec![0_u8; dw * dh * 4];
    for dy in 0..dh {
        let y_start = dy * ds;
        let y_end = (y_start + ds).min(sh);
        for dx in 0..dw {
            let x_start = dx * ds;
            let x_end = (x_start + ds).min(sw);
            let mut acc = [0_u32; 4];
            let count = ((y_end - y_start) * (x_end - x_start)).max(1) as u32;
            for yy in y_start..y_end {
                let row_base = ((sy0 + yy) * full_w + sx0) * 4;
                for xx in x_start..x_end {
                    let p = row_base + xx * 4;
                    acc[0] += src[p] as u32;
                    acc[1] += src[p + 1] as u32;
                    acc[2] += src[p + 2] as u32;
                    acc[3] += src[p + 3] as u32;
                }
            }
            let d = (dy * dw + dx) * 4;
            out[d] = ((acc[0] + count / 2) / count) as u8;
            out[d + 1] = ((acc[1] + count / 2) / count) as u8;
            out[d + 2] = ((acc[2] + count / 2) / count) as u8;
            out[d + 3] = ((acc[3] + count / 2) / count) as u8;
        }
    }
    out
}

fn extract_sub_pixmap(
    src: &[u8],
    full_w: usize,
    (sx0, sy0): (usize, usize),
    (sw, sh): (usize, usize),
) -> Vec<u8> {
    let mut out = vec![0_u8; sw * sh * 4];
    for row in 0..sh {
        let s_off = ((sy0 + row) * full_w + sx0) * 4;
        let d_off = row * sw * 4;
        out[d_off..d_off + sw * 4].copy_from_slice(&src[s_off..s_off + sw * 4]);
    }
    out
}

fn box_blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let kernel = (2 * r + 1) as u64;
    let inv = ((1_u64 << 24) + (kernel / 2)) / kernel;
    for y in 0..h {
        let row_off = y * w * 4;
        let mut acc = [0_u32; 4];
        for k in 0..=2 * r {
            let cx = k.saturating_sub(r).min(w - 1);
            let p = row_off + cx * 4;
            for c in 0..4 {
                acc[c] += u32::from(src[p + c]);
            }
        }
        for x in 0..w {
            let out_p = row_off + x * 4;
            for c in 0..4 {
                dst[out_p + c] = ((u64::from(acc[c]) * inv + (1 << 23)) >> 24).min(255) as u8;
            }
            let rem_x = x.saturating_sub(r);
            let add_x = (x + r + 1).min(w - 1);
            for c in 0..4 {
                acc[c] = acc[c] + u32::from(src[row_off + add_x * 4 + c])
                    - u32::from(src[row_off + rem_x * 4 + c]);
            }
        }
    }
}

fn box_blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let kernel = (2 * r + 1) as u64;
    let inv = ((1_u64 << 24) + (kernel / 2)) / kernel;
    let row_len = w * 4;
    let mut row_acc = vec![0_u32; row_len];
    for k in 0..=2 * r {
        let cy = k.saturating_sub(r).min(h - 1);
        let s_row = &src[cy * row_len..(cy + 1) * row_len];
        for (a, &v) in row_acc.iter_mut().zip(s_row.iter()) {
            *a += u32::from(v);
        }
    }
    for y in 0..h {
        let d_row = &mut dst[y * row_len..(y + 1) * row_len];
        for (out, &a) in d_row.iter_mut().zip(row_acc.iter()) {
            *out = ((u64::from(a) * inv + (1 << 23)) >> 24).min(255) as u8;
        }
        let rem_y = y.saturating_sub(r);
        let add_y = (y + r + 1).min(h - 1);
        let r_row = &src[rem_y * row_len..(rem_y + 1) * row_len];
        let a_row = &src[add_y * row_len..(add_y + 1) * row_len];
        for ((acc, &add_v), &rem_v) in row_acc.iter_mut().zip(a_row.iter()).zip(r_row.iter()) {
            *acc = *acc + u32::from(add_v) - u32::from(rem_v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_major_vertical_and_recip_horizontal_blur_match_exact() {
        let (w, h, r) = (19_usize, 13_usize, 3_usize);
        let src: Vec<u8> = (0..(w * h * 4)).map(|i| ((i * 37) % 256) as u8).collect();
        let mut dst_h = vec![0_u8; src.len()];
        let mut dst_v = vec![0_u8; src.len()];
        box_blur_horizontal(&src, &mut dst_h, w, h, r);
        box_blur_vertical(&src, &mut dst_v, w, h, r);
        let k = (2 * r + 1) as u32;
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum_h = 0_u32;
                    let mut sum_v = 0_u32;
                    for d in -(r as isize)..=(r as isize) {
                        let sx = (x as isize + d).clamp(0, w as isize - 1) as usize;
                        let sy = (y as isize + d).clamp(0, h as isize - 1) as usize;
                        sum_h += u32::from(src[(y * w + sx) * 4 + c]);
                        sum_v += u32::from(src[(sy * w + x) * 4 + c]);
                    }
                    let eh = ((sum_h + k / 2) / k) as u8;
                    let ev = ((sum_v + k / 2) / k) as u8;
                    assert!(dst_h[(y * w + x) * 4 + c].abs_diff(eh) <= 1);
                    assert!(dst_v[(y * w + x) * 4 + c].abs_diff(ev) <= 1);
                }
            }
        }
    }
}
