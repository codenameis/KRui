//! Bounded LRU mesh cache for `DrawPrimitive::CanvasBatch` so static `<canvas>` / `<svg>`
//! vector paths avoid CPU `lyon` re-tessellation on subsequent frames and stay ABA-safe via `Weak`.

use crate::tessellate::{GpuVertex, StandaloneCanvasSpec, tessellate_canvas_commands_standalone};
#[cfg(feature = "cpu-fallback")]
use crate::tiny_skia_backend::tiny_skia_canvas::rasterize_canvas_batch_to_decoded;
use krui_scene::GpuResourceLimits;
use krui_style::Affine2;
use krui_style::LayoutRect;
use krui_ui_types::{CanvasCommand, DecodedImage};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

const MAX_CANVAS_CACHE_ENTRIES: usize = 64;
#[cfg(feature = "cpu-fallback")]
const MAX_CLIPPED_RASTER_ENTRIES: usize = 32;
const MAX_CANVAS_CACHE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CanvasMeshKey {
    commands_len: usize,
    q_viewport: [i32; 4],
    q_logical_vp: [i32; 2],
    q_transform: [i32; 6],
    q_surface_scale: i32,
    q_opacity: u16,
    max_verts: usize,
    max_indices: usize,
}

/// Geometry and rendering parameters affecting tessellated `CanvasBatch` vertex output.
#[derive(Clone, Copy, Debug)]
pub struct CanvasTessellateSpec {
    pub viewport: LayoutRect,
    pub surface_scale: f32,
    pub transform: Affine2,
    pub opacity: f32,
    pub logical_vp: (f32, f32),
    pub limits: GpuResourceLimits,
}

struct CachedCanvasEntry {
    key: CanvasMeshKey,
    commands_weak: Weak<[CanvasCommand]>,
    mesh: Arc<(Vec<GpuVertex>, Vec<u32>, bool)>,
    last_used_tick: u64,
}

#[cfg(feature = "cpu-fallback")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ClippedRasterKey {
    commands_len: usize,
    q_size: [i32; 2],
    q_surface_scale: i32,
}

#[cfg(feature = "cpu-fallback")]
struct CachedClippedRaster {
    key: ClippedRasterKey,
    commands_weak: Weak<[CanvasCommand]>,
    image: DecodedImage,
    last_used_tick: u64,
}

/// Bounded LRU cache of `lyon`-tessellated `<canvas>` command buffers.
pub struct CanvasMeshCache {
    entries: Vec<CachedCanvasEntry>,
    entry_buckets: HashMap<CanvasMeshKey, Vec<usize>>,
    #[cfg(feature = "cpu-fallback")]
    clipped_rasters: Vec<CachedClippedRaster>,
    tick: u64,
    hits: u64,
    misses: u64,
}

impl Default for CanvasMeshCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasMeshCache {
    /// Creates an empty bounded `<canvas>` mesh cache.
    pub fn new() -> Self {
        Self {
            entries: Vec::with_capacity(MAX_CANVAS_CACHE_ENTRIES),
            entry_buckets: HashMap::with_capacity(MAX_CANVAS_CACHE_ENTRIES),
            #[cfg(feature = "cpu-fallback")]
            clipped_rasters: Vec::with_capacity(MAX_CLIPPED_RASTER_ENTRIES),
            tick: 0,
            hits: 0,
            misses: 0,
        }
    }

    /// Drops all cached tessellated meshes and clipped raster snapshots.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.entry_buckets.clear();
        #[cfg(feature = "cpu-fallback")]
        self.clipped_rasters.clear();
    }

    /// Evicts cached entries whose owning `Arc<[CanvasCommand]>` has already been dropped.
    pub fn prune_dead_weak(&mut self) -> usize {
        let mut pruned = 0_usize;
        let mut idx = 0_usize;
        while idx < self.entries.len() {
            if self.entries[idx].commands_weak.strong_count() == 0 {
                self.remove_entry_at(idx);
                pruned += 1;
            } else {
                idx += 1;
            }
        }
        if self.entries.capacity() > MAX_CANVAS_CACHE_ENTRIES
            && self.entries.len().saturating_mul(4) < self.entries.capacity()
        {
            self.entries
                .shrink_to(self.entries.len().saturating_mul(2).max(16));
        }
        if self.entry_buckets.capacity() > MAX_CANVAS_CACHE_ENTRIES
            && self.entry_buckets.len().saturating_mul(4) < self.entry_buckets.capacity()
        {
            self.entry_buckets
                .shrink_to(self.entry_buckets.len().saturating_mul(2).max(16));
        }
        #[cfg(feature = "cpu-fallback")]
        {
            let before = self.clipped_rasters.len();
            self.clipped_rasters
                .retain(|e| e.commands_weak.strong_count() > 0);
            pruned += before.saturating_sub(self.clipped_rasters.len());
            if self.clipped_rasters.capacity() > MAX_CLIPPED_RASTER_ENTRIES
                && self.clipped_rasters.len().saturating_mul(4) < self.clipped_rasters.capacity()
            {
                self.clipped_rasters
                    .shrink_to(self.clipped_rasters.len().saturating_mul(2).max(8));
            }
        }
        pruned
    }

    /// Rasterizes and caches a `<canvas>` batch using `PushClip` into a `DecodedImage` for `wgpu` compositing.
    #[cfg(feature = "cpu-fallback")]
    pub fn get_or_rasterize_clipped(
        &mut self,
        commands: &Arc<[CanvasCommand]>,
        viewport: LayoutRect,
        surface_scale: f32,
    ) -> Option<DecodedImage> {
        self.tick = self.tick.wrapping_add(1);
        let key = ClippedRasterKey {
            commands_len: commands.len(),
            q_size: [
                quantize_f32(viewport.width, 16.0),
                quantize_f32(viewport.height, 16.0),
            ],
            q_surface_scale: quantize_f32(surface_scale, 64.0),
        };
        let probe_weak = Arc::downgrade(commands);
        if let Some(entry) = self.clipped_rasters.iter_mut().find(|e| {
            e.key == key
                && e.commands_weak.strong_count() > 0
                && Weak::ptr_eq(&e.commands_weak, &probe_weak)
        }) {
            entry.last_used_tick = self.tick;
            self.hits += 1;
            return Some(entry.image.clone());
        }
        self.misses += 1;
        let image = rasterize_canvas_batch_to_decoded(viewport, surface_scale, commands)?;
        let entry_bytes = image.rgba8.len();
        let mut total_bytes: usize = self
            .clipped_rasters
            .iter()
            .map(|e| e.image.rgba8.len())
            .sum();
        while !self.clipped_rasters.is_empty()
            && (self.clipped_rasters.len() >= MAX_CLIPPED_RASTER_ENTRIES
                || total_bytes.saturating_add(entry_bytes) > MAX_CANVAS_CACHE_BYTES)
        {
            let dead = self
                .clipped_rasters
                .iter()
                .position(|e| e.commands_weak.strong_count() == 0);
            let victim = dead.or_else(|| {
                self.clipped_rasters
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, e)| e.last_used_tick)
                    .map(|(i, _)| i)
            });
            let Some(idx) = victim else {
                break;
            };
            let removed = self.clipped_rasters.swap_remove(idx);
            total_bytes = total_bytes.saturating_sub(removed.image.rgba8.len());
        }
        if entry_bytes <= MAX_CANVAS_CACHE_BYTES {
            self.clipped_rasters.push(CachedClippedRaster {
                key,
                commands_weak: probe_weak,
                image: image.clone(),
                last_used_tick: self.tick,
            });
        }
        Some(image)
    }

    /// Returns `None` when built without `cpu-fallback` (`tiny-skia`).
    #[cfg(not(feature = "cpu-fallback"))]
    pub fn get_or_rasterize_clipped(
        &mut self,
        commands: &Arc<[CanvasCommand]>,
        viewport: LayoutRect,
        surface_scale: f32,
    ) -> Option<DecodedImage> {
        let _ = (commands, viewport, surface_scale);
        None
    }

    /// Returns `(cache_hits, cache_misses)` for telemetry and deterministic cache-hit tests.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    /// Looks up or tessellates `commands` for `spec` (ancestor clip is applied via GPU scissor).
    pub fn get_or_tessellate(
        &mut self,
        commands: &Arc<[CanvasCommand]>,
        spec: CanvasTessellateSpec,
    ) -> Arc<(Vec<GpuVertex>, Vec<u32>, bool)> {
        self.tick = self.tick.wrapping_add(1);
        let key = build_canvas_key(commands.len(), spec);
        let probe_weak = Arc::downgrade(commands);
        if let Some(bucket) = self.entry_buckets.get(&key) {
            for &idx in bucket {
                let entry = &mut self.entries[idx];
                if entry.commands_weak.strong_count() > 0
                    && Weak::ptr_eq(&entry.commands_weak, &probe_weak)
                {
                    entry.last_used_tick = self.tick;
                    self.hits += 1;
                    return entry.mesh.clone();
                }
            }
        }

        self.misses += 1;
        let tess = tessellate_canvas_commands_standalone(
            commands,
            StandaloneCanvasSpec {
                viewport: spec.viewport,
                transform: spec.transform,
                opacity: spec.opacity,
                surface_scale: spec.surface_scale,
                logical_vp: spec.logical_vp,
            },
            spec.limits,
        );
        let arc_mesh = Arc::new(tess);
        self.insert_evicting_lru(key, probe_weak, arc_mesh.clone());
        arc_mesh
    }

    fn insert_evicting_lru(
        &mut self,
        key: CanvasMeshKey,
        commands_weak: Weak<[CanvasCommand]>,
        mesh: Arc<(Vec<GpuVertex>, Vec<u32>, bool)>,
    ) {
        let mesh_bytes = |m: &(Vec<GpuVertex>, Vec<u32>, bool)| -> usize {
            m.0.len()
                .saturating_mul(std::mem::size_of::<GpuVertex>())
                .saturating_add(m.1.len().saturating_mul(std::mem::size_of::<u32>()))
        };
        let entry_bytes = mesh_bytes(&mesh);
        let mut total_bytes: usize = self.entries.iter().map(|e| mesh_bytes(&e.mesh)).sum();
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_CANVAS_CACHE_ENTRIES
                || total_bytes.saturating_add(entry_bytes) > MAX_CANVAS_CACHE_BYTES)
        {
            let dead = self
                .entries
                .iter()
                .position(|e| e.commands_weak.strong_count() == 0);
            let victim = dead.or_else(|| {
                self.entries
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, e)| e.last_used_tick)
                    .map(|(i, _)| i)
            });
            let Some(victim_idx) = victim else {
                break;
            };
            let removed = self.remove_entry_at(victim_idx);
            total_bytes = total_bytes.saturating_sub(mesh_bytes(&removed.mesh));
        }
        if entry_bytes <= MAX_CANVAS_CACHE_BYTES {
            let new_idx = self.entries.len();
            self.entries.push(CachedCanvasEntry {
                key,
                commands_weak,
                mesh,
                last_used_tick: self.tick,
            });
            self.entry_buckets.entry(key).or_default().push(new_idx);
        }
    }

    fn remove_entry_at(&mut self, victim_idx: usize) -> CachedCanvasEntry {
        let removed = self.entries.swap_remove(victim_idx);
        self.remove_bucket_idx(removed.key, victim_idx);
        if victim_idx < self.entries.len() {
            let moved_key = self.entries[victim_idx].key;
            let last_idx = self.entries.len();
            if let Some(bucket) = self.entry_buckets.get_mut(&moved_key) {
                for slot in bucket.iter_mut() {
                    if *slot == last_idx {
                        *slot = victim_idx;
                        break;
                    }
                }
            }
        }
        removed
    }

    fn remove_bucket_idx(&mut self, key: CanvasMeshKey, idx: usize) {
        if let Some(bucket) = self.entry_buckets.get_mut(&key) {
            if let Some(pos) = bucket.iter().position(|&v| v == idx) {
                bucket.swap_remove(pos);
            }
            if bucket.is_empty() {
                self.entry_buckets.remove(&key);
            }
        }
    }
}

fn quantize_f32(v: f32, scale: f32) -> i32 {
    if v.is_finite() {
        (v * scale).round() as i32
    } else {
        0
    }
}

fn build_canvas_key(commands_len: usize, spec: CanvasTessellateSpec) -> CanvasMeshKey {
    let lim = spec.limits.normalized();
    CanvasMeshKey {
        commands_len,
        q_viewport: [
            quantize_f32(spec.viewport.x, 16.0),
            quantize_f32(spec.viewport.y, 16.0),
            quantize_f32(spec.viewport.width, 16.0),
            quantize_f32(spec.viewport.height, 16.0),
        ],
        q_logical_vp: [
            quantize_f32(spec.logical_vp.0, 16.0),
            quantize_f32(spec.logical_vp.1, 16.0),
        ],
        q_transform: [
            quantize_f32(spec.transform.a, 1024.0),
            quantize_f32(spec.transform.b, 1024.0),
            quantize_f32(spec.transform.c, 1024.0),
            quantize_f32(spec.transform.d, 1024.0),
            quantize_f32(spec.transform.tx, 16.0),
            quantize_f32(spec.transform.ty, 16.0),
        ],
        q_surface_scale: quantize_f32(spec.surface_scale, 64.0),
        q_opacity: if spec.opacity.is_finite() {
            (spec.opacity.clamp(0.0, 1.0) * 1000.0).round() as u16
        } else {
            u16::MAX
        },
        max_verts: lim.max_vertices_per_frame,
        max_indices: lim.max_indices_per_frame,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::Color;

    #[test]
    fn prune_dead_weak_removes_dropped_commands_and_keeps_live_buckets_valid() {
        let mut cache = CanvasMeshCache::new();
        let spec = CanvasTessellateSpec {
            viewport: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 64.0,
            },
            surface_scale: 1.0,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            logical_vp: (64.0, 64.0),
            limits: GpuResourceLimits::default(),
        };
        let rect_cmd = CanvasCommand::FillRect {
            x: 0.0,
            y: 0.0,
            w: 16.0,
            h: 16.0,
            color: Color::WHITE,
            radius: 0.0,
        };
        let dead = Arc::<[CanvasCommand]>::from([rect_cmd.clone()]);
        let live = Arc::<[CanvasCommand]>::from([rect_cmd]);
        drop(cache.get_or_tessellate(&dead, spec));
        drop(cache.get_or_tessellate(&live, spec));
        assert_eq!(cache.entries.len(), 2);
        drop(dead);
        let pruned = cache.prune_dead_weak();
        assert_eq!(pruned, 1);
        assert_eq!(cache.entries.len(), 1);
        let (hits_before, misses_before) = cache.stats();
        drop(cache.get_or_tessellate(&live, spec));
        assert_eq!(cache.stats(), (hits_before + 1, misses_before));
    }
}
