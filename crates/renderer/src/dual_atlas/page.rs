#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageResidency {
    Unused,
    CpuStaging,
    GpuResident,
    GpuNeedsClear { clear_rows: u32 },
}

pub(super) struct PendingGlyphTile {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) pixels: Vec<u8>,
}

pub(super) struct AtlasLayerPage {
    pub(super) pixels: Vec<u8>,
    pub(super) pending_tiles: Vec<PendingGlyphTile>,
    dim: u32,
    bytes_per_px: u32,
    reserve_white_corner: bool,
    residency: PageResidency,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    dirty_min_y: u32,
    dirty_max_y: u32,
    uploaded_rows: u32,
    pub(super) last_used_epoch: u64,
}

impl AtlasLayerPage {
    pub(super) fn new(dim: u32, bytes_per_px: u32, reserve_white_corner: bool) -> Self {
        Self {
            pixels: Vec::new(),
            pending_tiles: Vec::new(),
            dim,
            bytes_per_px,
            reserve_white_corner,
            residency: PageResidency::Unused,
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
        !matches!(self.residency, PageResidency::Unused)
    }

    pub(super) fn cpu_bytes(&self) -> usize {
        self.pixels.len()
            + self
                .pending_tiles
                .iter()
                .map(|tile| tile.pixels.len())
                .sum::<usize>()
    }

    pub(super) fn ensure_allocated(&mut self) {
        if !matches!(self.residency, PageResidency::Unused) {
            return;
        }
        let len = (self.dim * self.dim * self.bytes_per_px) as usize;
        let mut pixels = vec![0_u8; len];
        if self.reserve_white_corner {
            fill_white_4x4(&mut pixels, self.dim, self.bytes_per_px);
            if self.cursor_x == 0 && self.cursor_y == 0 {
                self.cursor_x = 6;
                self.row_height = 6;
            }
            self.dirty_min_y = 0;
            self.dirty_max_y = self.dirty_max_y.max(6);
        }
        self.pixels = pixels;
        self.residency = PageResidency::CpuStaging;
    }

    pub(super) fn pack_glyph_pixels(
        &mut self,
        (gx, gy): (u32, u32),
        (w, h): (u32, u32),
        is_color: bool,
        raw_bytes: &[u8],
    ) {
        match self.residency {
            PageResidency::Unused | PageResidency::CpuStaging => {
                self.ensure_allocated();
                if is_color {
                    blit_premultiplied_rgba(
                        &mut self.pixels,
                        self.dim,
                        (gx, gy),
                        (w, h),
                        raw_bytes,
                    );
                } else {
                    blit_mask_r8(&mut self.pixels, self.dim, (gx, gy), (w, h), raw_bytes);
                }
            }
            PageResidency::GpuResident | PageResidency::GpuNeedsClear { .. } => {
                self.pending_tiles.push(PendingGlyphTile {
                    x: gx,
                    y: gy,
                    w,
                    h,
                    pixels: build_tile_pixels(w, h, is_color, raw_bytes),
                });
            }
        }
    }

    pub(super) fn reset(&mut self, epoch: u64) {
        self.pending_tiles.clear();
        match self.residency {
            PageResidency::Unused => {}
            PageResidency::CpuStaging => {
                if !self.pixels.is_empty() {
                    let rows = self.dirty_max_y.max(self.uploaded_rows).min(self.dim);
                    let clear_bytes = (rows * self.dim * self.bytes_per_px) as usize;
                    self.pixels[..clear_bytes].fill(0);
                    if self.reserve_white_corner {
                        fill_white_4x4(&mut self.pixels, self.dim, self.bytes_per_px);
                    }
                }
            }
            PageResidency::GpuResident | PageResidency::GpuNeedsClear { .. } => {
                let prev_clear = match self.residency {
                    PageResidency::GpuNeedsClear { clear_rows } => clear_rows,
                    _ => 0,
                };
                let clear_rows = prev_clear
                    .max(self.dirty_max_y)
                    .max(self.uploaded_rows)
                    .min(self.dim);
                self.residency = PageResidency::GpuNeedsClear { clear_rows };
            }
        }
        if self.reserve_white_corner {
            self.cursor_x = 6;
            self.cursor_y = 0;
            self.row_height = 6;
            self.dirty_min_y = 0;
            self.dirty_max_y = match self.residency {
                PageResidency::CpuStaging => 6,
                _ => 0,
            };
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

    /// Marks a page dirty for GPU re-upload; returns `true` when GPU-only pixels were discarded
    /// and the caller must drop cached glyph slots belonging to this layer.
    pub(super) fn mark_all_resident_dirty(&mut self, epoch: u64) -> bool {
        match self.residency {
            PageResidency::Unused => false,
            PageResidency::CpuStaging if !self.pixels.is_empty() => {
                let extent = self
                    .dirty_max_y
                    .max(self.uploaded_rows)
                    .max(u32::from(self.reserve_white_corner) * 6)
                    .min(self.dim);
                if extent > 0 {
                    self.dirty_min_y = 0;
                    self.dirty_max_y = extent;
                }
                self.uploaded_rows = 0;
                false
            }
            PageResidency::CpuStaging
            | PageResidency::GpuResident
            | PageResidency::GpuNeedsClear { .. } => {
                self.pending_tiles.clear();
                self.pixels.clear();
                self.residency = PageResidency::Unused;
                self.cursor_x = 0;
                self.cursor_y = 0;
                self.row_height = 0;
                self.dirty_min_y = 0;
                self.dirty_max_y = 0;
                self.uploaded_rows = 0;
                self.last_used_epoch = epoch;
                if self.reserve_white_corner {
                    self.ensure_allocated();
                }
                true
            }
        }
    }

    pub(super) fn try_allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let mut next_x = self.cursor_x;
        let mut next_y = self.cursor_y;
        let mut next_row_h = self.row_height;
        if next_x + w + 2 > self.dim {
            next_x = 0;
            next_y = next_y + next_row_h + 2;
            next_row_h = 0;
        }
        if next_y + h + 2 > self.dim {
            return None;
        }
        self.cursor_x = next_x + w + 2;
        self.cursor_y = next_y;
        self.row_height = next_row_h.max(h);
        let bottom = (next_y + h + 2).min(self.dim);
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

fn fill_white_4x4(pixels: &mut [u8], dim: u32, bpp: u32) {
    for y in 0..4 {
        let start = (y * dim * bpp) as usize;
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

pub(super) fn blit_mask_r8(
    dst: &mut [u8],
    dim: u32,
    (gx, gy): (u32, u32),
    (w, h): (u32, u32),
    src: &[u8],
) {
    for row in 0..h {
        let src_off = (row * w) as usize;
        let dst_off = ((gy + row) * dim + gx) as usize;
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
    dim: u32,
    (gx, gy): (u32, u32),
    (w, h): (u32, u32),
    src: &[u8],
) {
    for row in 0..h {
        for col in 0..w {
            let s_idx = ((row * w + col) * 4) as usize;
            let Some(px) = src.get(s_idx..s_idx + 4) else {
                break;
            };
            let a = px[3] as u16;
            let d_idx = (((gy + row) * dim + gx + col) * 4) as usize;
            dst[d_idx] = ((px[0] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 1] = ((px[1] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 2] = ((px[2] as u16 * a + 127) / 255) as u8;
            dst[d_idx + 3] = px[3];
        }
    }
}

fn build_tile_pixels(w: u32, h: u32, is_color: bool, src: &[u8]) -> Vec<u8> {
    let bpp = if is_color { 4 } else { 1 };
    let mut out = vec![0_u8; (w * h * bpp) as usize];
    if is_color {
        for idx in 0..(w * h) as usize {
            let off = idx * 4;
            let Some(px) = src.get(off..off + 4) else {
                break;
            };
            let a = px[3] as u16;
            out[off] = ((px[0] as u16 * a + 127) / 255) as u8;
            out[off + 1] = ((px[1] as u16 * a + 127) / 255) as u8;
            out[off + 2] = ((px[2] as u16 * a + 127) / 255) as u8;
            out[off + 3] = px[3];
        }
    } else {
        let copy_len = out.len().min(src.len());
        out[..copy_len].copy_from_slice(&src[..copy_len]);
    }
    out
}

fn write_texture_rect(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    origin: wgpu::Origin3d,
    (w, h, row_bytes): (u32, u32, u32),
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

fn flush_pending_tiles(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    layer: u32,
    page: &mut AtlasLayerPage,
) {
    let bpp = page.bytes_per_px;
    let mut tiles = std::mem::take(&mut page.pending_tiles);
    let mut idx = 0_usize;
    while idx < tiles.len() {
        let start = &tiles[idx];
        let (rx, ry, rh) = (start.x, start.y, start.h);
        let mut rw = start.w;
        let mut end = idx + 1;
        while end < tiles.len() {
            let next = &tiles[end];
            if next.y == ry && next.h == rh && next.x == rx.saturating_add(rw) {
                rw = rw.saturating_add(next.w);
                end += 1;
            } else {
                break;
            }
        }
        if end == idx + 1 {
            let tile = &tiles[idx];
            write_texture_rect(
                queue,
                tex,
                wgpu::Origin3d {
                    x: tile.x,
                    y: tile.y,
                    z: layer,
                },
                (tile.w, tile.h, tile.w * bpp),
                &tile.pixels,
            );
        } else {
            let row_bytes = rw * bpp;
            let mut merged = vec![0_u8; (row_bytes * rh) as usize];
            let mut x_off = 0_u32;
            for tile in &tiles[idx..end] {
                let t_stride = (tile.w * bpp) as usize;
                for row in 0..rh as usize {
                    let dst_off = row * row_bytes as usize + (x_off * bpp) as usize;
                    let src_off = row * t_stride;
                    merged[dst_off..dst_off + t_stride]
                        .copy_from_slice(&tile.pixels[src_off..src_off + t_stride]);
                }
                x_off += tile.w;
            }
            write_texture_rect(
                queue,
                tex,
                wgpu::Origin3d {
                    x: rx,
                    y: ry,
                    z: layer,
                },
                (rw, rh, row_bytes),
                &merged,
            );
        }
        page.uploaded_rows = page.uploaded_rows.max((ry + rh + 1).min(page.dim));
        idx = end;
    }
    tiles.clear();
    page.pending_tiles = tiles;
    page.dirty_min_y = 0;
    page.dirty_max_y = 0;
}

pub(super) fn upload_layer_rows(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    layer: u32,
    page: &mut AtlasLayerPage,
) {
    let dim = page.dim;
    match page.residency {
        PageResidency::Unused => {}
        PageResidency::CpuStaging => {
            if !page.pixels.is_empty() && page.dirty_max_y > page.dirty_min_y {
                let y0 = page.dirty_min_y.min(dim - 1);
                let y1 = page.dirty_max_y.clamp(y0 + 1, dim);
                let rows = y1 - y0;
                let row_bytes = dim * page.bytes_per_px;
                let start = (y0 * row_bytes) as usize;
                let end = (y1 * row_bytes) as usize;
                write_texture_rect(
                    queue,
                    tex,
                    wgpu::Origin3d {
                        x: 0,
                        y: y0,
                        z: layer,
                    },
                    (dim, rows, row_bytes),
                    &page.pixels[start..end],
                );
                page.uploaded_rows = page.uploaded_rows.max(y1);
            }
            page.dirty_min_y = 0;
            page.dirty_max_y = 0;
            page.pixels = Vec::new();
            page.residency = PageResidency::GpuResident;
        }
        PageResidency::GpuNeedsClear { clear_rows } => {
            let rows = clear_rows
                .max(u32::from(page.reserve_white_corner) * 6)
                .min(dim);
            if rows > 0 {
                let row_bytes = dim * page.bytes_per_px;
                let mut zeros = vec![0_u8; (rows * row_bytes) as usize];
                if page.reserve_white_corner {
                    fill_white_4x4(&mut zeros, dim, page.bytes_per_px);
                }
                write_texture_rect(
                    queue,
                    tex,
                    wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    (dim, rows, row_bytes),
                    &zeros,
                );
            }
            page.uploaded_rows = u32::from(page.reserve_white_corner) * 6;
            page.residency = PageResidency::GpuResident;
            flush_pending_tiles(queue, tex, layer, page);
        }
        PageResidency::GpuResident => {
            flush_pending_tiles(queue, tex, layer, page);
        }
    }
}

#[cfg(test)]
impl AtlasLayerPage {
    pub(super) fn simulate_gpu_resident_for_test(&mut self) {
        self.pixels.clear();
        self.residency = PageResidency::GpuResident;
    }

    pub(super) fn is_cpu_staging_with_pixels(&self) -> bool {
        matches!(self.residency, PageResidency::CpuStaging) && !self.pixels.is_empty()
    }
}
