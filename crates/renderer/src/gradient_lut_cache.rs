//! Unified 256x64 premultiplied RGBA8 gradient LUT atlas (`t_aux`, single `BindGroup`).

use crate::gpu_context::GpuContext;
use krui_style::{GradientStopsRef, rasterize_lut_rgba8};
use std::collections::HashMap;
use std::sync::Arc;

const LUT_WIDTH: u32 = 256;
const MAX_LUT_ROWS_PER_PAGE: usize = 64;
const MAX_LUT_PAGES: usize = 16;

#[derive(Clone, Copy)]
struct LutSlot {
    key: u64,
    last_tick: u64,
    last_used_epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LutAllocOutcome {
    Hit { page: usize, row: u32 },
    ReuseRow { page: usize, row: u32 },
    NewPage { page: usize, row: u32 },
    CapReached,
}

/// Pure epoch-guarded slot allocator that never overwrites a row referenced in the current frame.
#[derive(Default)]
struct LutSlotAllocator {
    pages: Vec<Vec<LutSlot>>,
    index_by_key: HashMap<u64, (usize, u32)>,
    tick: u64,
    frame_epoch: u64,
}

impl LutSlotAllocator {
    fn begin_frame(&mut self) {
        self.frame_epoch = self.frame_epoch.wrapping_add(1);
    }

    fn ensure_first_page(&mut self) {
        if self.pages.is_empty() {
            self.pages.push(Vec::with_capacity(MAX_LUT_ROWS_PER_PAGE));
        }
    }

    fn find_evictable_slot(&self) -> Option<(usize, usize)> {
        self.pages
            .iter()
            .enumerate()
            .flat_map(|(p, slots)| {
                slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.last_used_epoch != self.frame_epoch)
                    .map(move |(r, s)| (p, s.last_tick, r))
            })
            .min_by_key(|&(p, tick, _)| (p, tick))
            .map(|(p, _, r)| (p, r))
    }

    fn allocate(&mut self, key: u64) -> LutAllocOutcome {
        self.ensure_first_page();
        self.tick = self.tick.wrapping_add(1);
        let epoch = self.frame_epoch;
        if let Some(&(page, row)) = self.index_by_key.get(&key)
            && let Some(slot) = self
                .pages
                .get_mut(page)
                .and_then(|p| p.get_mut(row as usize))
        {
            slot.last_tick = self.tick;
            slot.last_used_epoch = epoch;
            return LutAllocOutcome::Hit { page, row };
        }
        if let Some(slots) = self.pages.first_mut()
            && slots.len() < MAX_LUT_ROWS_PER_PAGE
        {
            let row = slots.len() as u32;
            slots.push(LutSlot {
                key,
                last_tick: self.tick,
                last_used_epoch: epoch,
            });
            self.index_by_key.insert(key, (0, row));
            return LutAllocOutcome::ReuseRow { page: 0, row };
        }
        if let Some((page, row_idx)) = self.find_evictable_slot()
            && let Some(slot) = self.pages.get_mut(page).and_then(|p| p.get_mut(row_idx))
        {
            let old_key = slot.key;
            self.index_by_key.remove(&old_key);
            *slot = LutSlot {
                key,
                last_tick: self.tick,
                last_used_epoch: epoch,
            };
            let row = row_idx as u32;
            self.index_by_key.insert(key, (page, row));
            return LutAllocOutcome::ReuseRow { page, row };
        }
        if let Some((page, slots)) = self
            .pages
            .iter_mut()
            .enumerate()
            .skip(1)
            .find(|(_, s)| s.len() < MAX_LUT_ROWS_PER_PAGE)
        {
            let row = slots.len() as u32;
            slots.push(LutSlot {
                key,
                last_tick: self.tick,
                last_used_epoch: epoch,
            });
            self.index_by_key.insert(key, (page, row));
            return LutAllocOutcome::ReuseRow { page, row };
        }
        if self.pages.len() >= MAX_LUT_PAGES {
            return LutAllocOutcome::CapReached;
        }
        let page = self.pages.len();
        let mut slots = Vec::with_capacity(MAX_LUT_ROWS_PER_PAGE);
        slots.push(LutSlot {
            key,
            last_tick: self.tick,
            last_used_epoch: epoch,
        });
        self.pages.push(slots);
        self.index_by_key.insert(key, (page, 0));
        LutAllocOutcome::NewPage { page, row: 0 }
    }

    fn pop_unused_overflow_pages(&mut self) -> Vec<usize> {
        let mut removed_indices = Vec::new();
        let mut idx = self.pages.len();
        while idx > 1 {
            idx -= 1;
            let unused = self.pages[idx]
                .iter()
                .all(|s| s.last_used_epoch != self.frame_epoch);
            if !unused {
                continue;
            }
            let removed = self.pages.swap_remove(idx);
            for slot in removed {
                self.index_by_key.remove(&slot.key);
            }
            if idx < self.pages.len() {
                for (row, slot) in self.pages[idx].iter().enumerate() {
                    self.index_by_key.insert(slot.key, (idx, row as u32));
                }
            }
            removed_indices.push(idx);
        }
        removed_indices
    }
}

/// Paged epoch-safe LRU atlas storing 64 normalized gradient ramps per 256x64 texture (64 KiB).
#[derive(Default)]
pub(crate) struct GradientLutCache {
    alloc: LutSlotAllocator,
    gpu_pages: Vec<(wgpu::Texture, Arc<wgpu::BindGroup>)>,
    deferred_destroy: Vec<(wgpu::Texture, Arc<wgpu::BindGroup>)>,
}

impl Drop for GradientLutCache {
    fn drop(&mut self) {
        for (tex, _) in self.gpu_pages.drain(..) {
            tex.destroy();
        }
        for (tex, _) in self.deferred_destroy.drain(..) {
            tex.destroy();
        }
    }
}

impl GradientLutCache {
    /// Advances the frame epoch and frees retired overflow pages whose bind groups are unreferenced.
    pub(crate) fn begin_frame(&mut self) {
        self.alloc.begin_frame();
        self.sweep_deferred_destroy();
    }

    /// Retires any non-primary overflow atlas pages unused in the latest frame epoch.
    pub(crate) fn trim_idle(&mut self) -> usize {
        let removed = self.alloc.pop_unused_overflow_pages();
        for &idx in &removed {
            if idx < self.gpu_pages.len() {
                self.deferred_destroy.push(self.gpu_pages.swap_remove(idx));
            }
        }
        self.sweep_deferred_destroy();
        removed.len()
    }

    fn sweep_deferred_destroy(&mut self) {
        let mut idx = 0;
        while idx < self.deferred_destroy.len() {
            if Arc::strong_count(&self.deferred_destroy[idx].1) == 1 {
                let (tex, _) = self.deferred_destroy.swap_remove(idx);
                tex.destroy();
            } else {
                idx += 1;
            }
        }
    }

    /// Returns `(shared_aux_bg, v_coord)` for `(stops, max_pos)`, spilling to an overflow page
    /// instead of overwriting any row already referenced in the current unsubmitted frame.
    pub(crate) fn get_or_upload(
        &mut self,
        ctx: &GpuContext,
        stops: GradientStopsRef,
        max_pos: f32,
    ) -> Option<(Arc<wgpu::BindGroup>, f32)> {
        let span = if max_pos.is_finite() {
            max_pos.clamp(1e-4, 1.0)
        } else {
            1.0
        };
        let key = stops.cache_key().wrapping_mul(0x0100_0000_01b3) ^ (span.to_bits() as u64);
        if self.gpu_pages.is_empty() {
            self.alloc.ensure_first_page();
            self.gpu_pages.push(create_lut_atlas(ctx));
        }
        match self.alloc.allocate(key) {
            LutAllocOutcome::Hit { page, row } => {
                let bg = self.gpu_pages[page].1.clone();
                Some((bg, row_v_coord(row)))
            }
            LutAllocOutcome::ReuseRow { page, row } => {
                let rgba = stops.with_stops(|s| rasterize_lut_rgba8(s, LUT_WIDTH as usize, span));
                let (tex, bg) = &self.gpu_pages[page];
                upload_lut_row(ctx, tex, row, &rgba);
                Some((Arc::clone(bg), row_v_coord(row)))
            }
            LutAllocOutcome::NewPage { page, row } => {
                self.gpu_pages.push(create_lut_atlas(ctx));
                let rgba = stops.with_stops(|s| rasterize_lut_rgba8(s, LUT_WIDTH as usize, span));
                let (tex, bg) = &self.gpu_pages[page];
                upload_lut_row(ctx, tex, row, &rgba);
                Some((Arc::clone(bg), row_v_coord(row)))
            }
            LutAllocOutcome::CapReached => None,
        }
    }
}

#[inline]
fn row_v_coord(row: u32) -> f32 {
    (row as f32 + 0.5) / MAX_LUT_ROWS_PER_PAGE as f32
}

fn create_lut_atlas(ctx: &GpuContext) -> (wgpu::Texture, Arc<wgpu::BindGroup>) {
    let tex = ctx.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui Unified Gradient LUT Atlas 256x64"),
        size: wgpu::Extent3d {
            width: LUT_WIDTH,
            height: MAX_LUT_ROWS_PER_PAGE as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bg = Arc::new(ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("KRui Unified Gradient LUT BindGroup"),
        layout: &ctx.aux_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    }));
    (tex, bg)
}

fn upload_lut_row(ctx: &GpuContext, tex: &wgpu::Texture, row: u32, rgba: &[u8]) {
    ctx.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 0, y: row, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(LUT_WIDTH * 4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: LUT_WIDTH,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocator_spills_to_overflow_page_instead_of_overwriting_live_epoch_rows() {
        let mut alloc = LutSlotAllocator::default();
        alloc.begin_frame();
        for k in 0..MAX_LUT_ROWS_PER_PAGE as u64 {
            assert_eq!(
                alloc.allocate(k),
                LutAllocOutcome::ReuseRow {
                    page: 0,
                    row: k as u32
                }
            );
        }
        assert_eq!(
            alloc.allocate(64),
            LutAllocOutcome::NewPage { page: 1, row: 0 }
        );
        assert_eq!(alloc.allocate(0), LutAllocOutcome::Hit { page: 0, row: 0 });

        alloc.begin_frame();
        assert_eq!(alloc.allocate(0), LutAllocOutcome::Hit { page: 0, row: 0 });
        assert_eq!(
            alloc.allocate(65),
            LutAllocOutcome::ReuseRow { page: 0, row: 1 }
        );
        assert_eq!(alloc.pop_unused_overflow_pages(), vec![1]);
        assert_eq!(alloc.pages.len(), 1);
        assert_eq!(alloc.allocate(0), LutAllocOutcome::Hit { page: 0, row: 0 });
    }
}
