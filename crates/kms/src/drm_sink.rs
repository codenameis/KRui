//! DRM dumb-buffer pixel encoding (`RGB565` Bayer dither vs `XRGB8888`) and sink traits.

use krui_renderer::{
    convert_packed_rgba8_to_rgb565_le_dithered, convert_rgba8_to_rgb565_le_dithered,
};
use krui_ui_types::DamageRect;
use std::sync::{Arc, Mutex};

/// Pixel format backed by the DRM dumb buffer or `hx8357d` kernel conversion path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrmPixelFormat {
    /// Native 16-bit RGB565 little-endian (`convert_rgba8_to_rgb565_le_dithered`, lowest SPI bandwidth).
    Rgb565,
    /// 32-bit XRGB8888 (`drm_fb_xrgb8888_to_rgb565` kernel conversion fallback).
    Xrgb8888,
}

/// Metadata + encoded byte length recorded for a single submitted `DIRTYFB` commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrmFrameCommit {
    /// Clamped damaged region presented in this commit.
    pub rect: DamageRect,
    /// Active buffer pixel format.
    pub format: DrmPixelFormat,
    /// Byte length encoded for the damaged rectangle.
    pub payload_bytes: usize,
}

/// Platform sink receiving encoded damaged scanlines for DRM DumbBuffer + `DIRTYFB` presentation.
pub trait DrmPresentSink {
    /// Presents a single `rect` slice of encoded pixel bytes (`Rgb565` LE or `Xrgb8888` LE).
    fn commit_damage(
        &mut self,
        rect: DamageRect,
        format: DrmPixelFormat,
        encoded_rect_bytes: &[u8],
    ) -> Result<(), String>;
}

/// Encodes only `rect` out of a full-frame `rgba8` (`fb_w * fb_h * 4`) buffer in `format` into `out`.
pub fn encode_damage_rect(
    rgba8: &[u8],
    fb_w: u32,
    fb_h: u32,
    rect: DamageRect,
    format: DrmPixelFormat,
    out: &mut Vec<u8>,
) -> usize {
    if rect.width == 0 || rect.height == 0 || fb_w == 0 || fb_h == 0 {
        out.clear();
        return 0;
    }
    let Some(fb_bytes) = (fb_w as usize)
        .checked_mul(fb_h as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        out.clear();
        return 0;
    };
    if rgba8.len() < fb_bytes {
        out.clear();
        return 0;
    }
    let x0 = rect.x.min(fb_w);
    let y0 = rect.y.min(fb_h);
    let w = rect.width.min(fb_w.saturating_sub(x0));
    let h = rect.height.min(fb_h.saturating_sub(y0));
    if w == 0 || h == 0 {
        out.clear();
        return 0;
    }
    let bpp = match format {
        DrmPixelFormat::Rgb565 => 2_usize,
        DrmPixelFormat::Xrgb8888 => 4_usize,
    };
    let Some(needed) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(bpp))
    else {
        out.clear();
        return 0;
    };
    out.resize(needed, 0);
    match format {
        DrmPixelFormat::Rgb565 => convert_rgba8_to_rgb565_le_dithered(
            rgba8,
            fb_w,
            fb_h,
            DamageRect::new(x0, y0, w, h),
            true,
            out,
        ),
        DrmPixelFormat::Xrgb8888 => {
            encode_rect_xrgb8888(rgba8, fb_w, DamageRect::new(x0, y0, w, h), out)
        }
    }
}

/// Encodes tightly packed tile RGBA8 pixels (`rect.width * rect.height * 4`) in `format` into `out`.
pub fn encode_packed_damage_rect(
    tile_rgba8: &[u8],
    rect: DamageRect,
    format: DrmPixelFormat,
    out: &mut Vec<u8>,
) -> usize {
    if rect.is_empty() {
        out.clear();
        return 0;
    }
    let Some(px_count) = (rect.width as usize).checked_mul(rect.height as usize) else {
        out.clear();
        return 0;
    };
    let Some(src_bytes) = px_count.checked_mul(4) else {
        out.clear();
        return 0;
    };
    if tile_rgba8.len() < src_bytes {
        out.clear();
        return 0;
    }
    let bpp = match format {
        DrmPixelFormat::Rgb565 => 2_usize,
        DrmPixelFormat::Xrgb8888 => 4_usize,
    };
    let Some(needed) = px_count.checked_mul(bpp) else {
        out.clear();
        return 0;
    };
    out.resize(needed, 0);
    match format {
        DrmPixelFormat::Rgb565 => {
            convert_packed_rgba8_to_rgb565_le_dithered(tile_rgba8, rect, true, out)
        }
        DrmPixelFormat::Xrgb8888 => encode_xrgb8888_slice(&tile_rgba8[..src_bytes], out),
    }
}

fn encode_xrgb8888_slice(src_row: &[u8], dst_row: &mut [u8]) -> usize {
    let px_count = (src_row.len() / 4).min(dst_row.len() / 4);
    let src = &src_row[..px_count * 4];
    let dst = &mut dst_row[..px_count * 4];
    let (src_chunks, src_rem) = src.as_chunks::<16>();
    let (dst_chunks, dst_rem) = dst.as_chunks_mut::<16>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        // DRM XRGB8888 little-endian byte order: [B, G, R, X]
        *d = [
            s[2], s[1], s[0], 0xFF, s[6], s[5], s[4], 0xFF, s[10], s[9], s[8], 0xFF, s[14], s[13],
            s[12], 0xFF,
        ];
    }
    for (s, d) in src_rem
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst_rem.as_chunks_mut::<4>().0.iter_mut())
    {
        *d = [s[2], s[1], s[0], 0xFF];
    }
    px_count * 4
}

fn encode_rect_xrgb8888(rgba8: &[u8], fb_w: u32, rect: DamageRect, out: &mut [u8]) -> usize {
    let mut written = 0_usize;
    let fb_w_usize = fb_w as usize;
    let row_bytes = rect.width as usize * 4;
    for row in 0..rect.height {
        let Some(src_row_px) = (rect.y as usize)
            .checked_add(row as usize)
            .and_then(|y| y.checked_mul(fb_w_usize))
            .and_then(|off| off.checked_add(rect.x as usize))
        else {
            break;
        };
        let s = src_row_px.saturating_mul(4);
        if s + row_bytes > rgba8.len() || written + row_bytes > out.len() {
            break;
        }
        written += encode_xrgb8888_slice(
            &rgba8[s..s + row_bytes],
            &mut out[written..written + row_bytes],
        );
    }
    written
}

/// Thread-safe mock DRM sink recording every `DIRTYFB` commit for automated verification.
#[derive(Clone, Default)]
pub struct MockDrmSink {
    log: Arc<Mutex<Vec<DrmFrameCommit>>>,
}

impl MockDrmSink {
    /// Creates an empty shareable mock sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a clone of the shared commit log handle.
    pub fn log_handle(&self) -> Arc<Mutex<Vec<DrmFrameCommit>>> {
        Arc::clone(&self.log)
    }

    /// Returns a snapshot of recorded commits so far.
    pub fn commits_snapshot(&self) -> Vec<DrmFrameCommit> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl DrmPresentSink for MockDrmSink {
    fn commit_damage(
        &mut self,
        rect: DamageRect,
        format: DrmPixelFormat,
        encoded_rect_bytes: &[u8],
    ) -> Result<(), String> {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(DrmFrameCommit {
                rect,
                format,
                payload_bytes: encoded_rect_bytes.len(),
            });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_damage_rect_produces_expected_rgb565_and_xrgb8888_sizes() {
        let rgba = vec![128_u8; 40 * 20 * 4];
        let mut buf = Vec::new();
        let rect = DamageRect::new(5, 4, 10, 6);
        let n565 = encode_damage_rect(&rgba, 40, 20, rect, DrmPixelFormat::Rgb565, &mut buf);
        assert_eq!(n565, 10 * 6 * 2);
        let n8888 = encode_damage_rect(&rgba, 40, 20, rect, DrmPixelFormat::Xrgb8888, &mut buf);
        assert_eq!(n8888, 10 * 6 * 4);
    }

    #[test]
    fn encode_damage_rect_clamps_huge_rect_before_allocation() {
        let rgba = vec![99_u8; 16 * 16 * 4];
        let mut buf = Vec::new();
        let huge = DamageRect::new(0, 0, u32::MAX, u32::MAX);
        let n = encode_damage_rect(&rgba, 16, 16, huge, DrmPixelFormat::Xrgb8888, &mut buf);
        assert_eq!(n, 16 * 16 * 4);
        assert_eq!(buf.len(), 16 * 16 * 4);
    }
}
