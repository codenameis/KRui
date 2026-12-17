use super::DUAL_ATLAS_SIZE;

pub(super) struct AtlasLayerPage {
    pub(super) pixels: Vec<u8>,
    bytes_per_px: u32,
    reserve_white_corner: bool,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    dirty_min_y: u32,
    dirty_max_y: u32,
    uploaded_rows: u32,
    pub(super) last_used_epoch: u64,
}

impl AtlasLayerPage {
    pub(super) fn new(bytes_per_px: u32, reserve_white_corner: bool) -> Self {
        Self {
            pixels: Vec::new(),
            bytes_per_px,
            reserve_white_corner,
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            dirty_min_y: 0,
            dirty_max_y: 0,
            uploaded_rows: 0,
            last_used_epoch: 0,
        }
    }

    pub(super) fn is_allocated(&self) -> bool {
        !self.pixels.is_empty()
    }

    pub(super) fn ensure_allocated(&mut self) {
        if !self.pixels.is_empty() {
            return;
        }
        let len = (DUAL_ATLAS_SIZE * DUAL_ATLAS_SIZE * self.bytes_per_px) as usize;
        let mut pixels = vec![0_u8; len];
        if self.reserve_white_corner {
            fill_white_4x4(&mut pixels, self.bytes_per_px);
            self.cursor_x = 6;
            self.cursor_y = 0;
            self.row_height = 6;
            self.dirty_min_y = 0;
            self.dirty_max_y = 6;
        }
        self.pixels = pixels;
    }

    pub(super) fn reset(&mut self, epoch: u64) {
        if !self.pixels.is_empty() {
            let rows = self
                .dirty_max_y
                .max(self.uploaded_rows)
                .min(DUAL_ATLAS_SIZE);
            let clear_bytes = (rows * DUAL_ATLAS_SIZE * self.bytes_per_px) as usize;
            self.pixels[..clear_bytes].fill(0);
            if self.reserve_white_corner {
                fill_white_4x4(&mut self.pixels, self.bytes_per_px);
            }
        }
        if self.reserve_white_corner {
            self.cursor_x = 6;
            self.cursor_y = 0;
            self.row_height = 6;
            self.dirty_min_y = 0;
            self.dirty_max_y = u32::from(self.is_allocated()) * 6;
        } else {
            self.cursor_x = 0;
            self.cursor_y = 0;
            self.row_height = 0;
            self.dirty_min_y = 0;
            self.dirty_max_y = 0;
        }
        self.uploaded_rows = 0;
        self.last_used_epoch = epoch;
    }

    pub(super) fn mark_all_resident_dirty(&mut self) {
        if !self.is_allocated() {
            return;
        }
        let extent = self
            .dirty_max_y
            .max(self.uploaded_rows)
            .max(u32::from(self.reserve_white_corner) * 6)
            .min(DUAL_ATLAS_SIZE);
        if extent > 0 {
            self.dirty_min_y = 0;
            self.dirty_max_y = extent;
        }
        self.uploaded_rows = 0;
    }

    pub(super) fn try_allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let mut next_x = self.cursor_x;
        let mut next_y = self.cursor_y;
        let mut next_row_h = self.row_height;
        if next_x + w + 2 > DUAL_ATLAS_SIZE {
            next_x = 0;
            next_y = next_y + next_row_h + 2;
            next_row_h = 0;
        }
        if next_y + h + 2 > DUAL_ATLAS_SIZE {
            return None;
        }
        self.cursor_x = next_x + w + 2;
        self.cursor_y = next_y;
        self.row_height = next_row_h.max(h);
        let bottom = (next_y + h + 2).min(DUAL_ATLAS_SIZE);
        if self.dirty_max_y <= self.dirty_min_y {
            self.dirty_min_y = next_y;
            self.dirty_max_y = bottom;
        } else {
            self.dirty_min_y = self.dirty_min_y.min(next_y);
            self.dirty_max_y = self.dirty_max_y.max(bottom);
        }
        Some((next_x + 1, next_y + 1))
    }
}

fn fill_white_4x4(pixels: &mut [u8], bpp: u32) {
    for y in 0..4 {
        let start = (y * DUAL_ATLAS_SIZE * bpp) as usize;
        let len = (4 * bpp) as usize;
        pixels[start..start + len].fill(255);
    }
}

pub(super) fn fnv1a_glyph_hash(w: u32, h: u32, is_color: bool, data: &[u8]) -> u64 {
    let mut hash: u64 = if is_color {
        0xcbf2_9ce4_8422_2325 ^ 0x9e37_79b9
    } else {
        0xcbf2_9ce4_8422_2325
    };
    for &b in w.to_le_bytes().iter().chain(h.to_le_bytes().iter()) {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    for &b in data {
        hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(super) fn blit_mask_r8(dst: &mut [u8], gx: u32, gy: u32, w: u32, h: u32, src: &[u8]) {
    for row in 0..h {
        let src_off = (row * w) as usize;
        let dst_off = ((gy + row) * DUAL_ATLAS_SIZE + gx) as usize;
        let copy_len = (src_off + w as usize)
            .min(src.len())
            .saturating_sub(src_off);
        if copy_len > 0 {
            dst[dst_off..dst_off + copy_len].copy_from_slice(&src[src_off..src_off + copy_len]);
        }
    }
}

pub(super) fn blit_premultiplied_rgba(
    dst: &mut [u8],
    gx: u32,
    gy: u32,
    w: u32,
    h: u32,
    src: &[u8],
) {
    for row in 0..h {
        for col in 0..w {
            let s_idx = ((row * w + col) * 4) as usize;
            let Some(px) = src.get(s_idx..s_idx + 4) else {
                break;
            };
            let a = px[3] as u16;
            let d_idx = (((gy + row) * DUAL_ATLAS_SIZE + gx + col) * 4) as usize;
            dst[d_idx] = ((px[0] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 1] = ((px[1] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 2] = ((px[2] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 3] = px[3];
        }
    }
}

pub(super) fn upload_layer_rows(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    layer: u32,
    page: &mut AtlasLayerPage,
) {
    if page.pixels.is_empty() || page.dirty_max_y <= page.dirty_min_y {
        return;
    }
    let y0 = page.dirty_min_y.min(DUAL_ATLAS_SIZE - 1);
    let y1 = page.dirty_max_y.clamp(y0 + 1, DUAL_ATLAS_SIZE);
    let rows = y1 - y0;
    let row_bytes = DUAL_ATLAS_SIZE * page.bytes_per_px;
    let start = (y0 * row_bytes) as usize;
    let end = (y1 * row_bytes) as usize;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: y0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        &page.pixels[start..end],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes),
            rows_per_image: Some(rows),
        },
        wgpu::Extent3d {
            width: DUAL_ATLAS_SIZE,
            height: rows,
            depth_or_array_layers: 1,
        },
    );
    page.uploaded_rows = page.uploaded_rows.max(y1);
    page.dirty_min_y = 0;
    page.dirty_max_y = 0;
}
