//! Shared multi-stop gradient slices and CSS `conic-gradient(...)` style types.

use crate::calc_len::{BoundedSliceInterner, f32_canonical_bits, f32_eq_canonical, hash_mix};
use crate::color::Color;
use std::sync::{OnceLock, RwLock};

/// Axis coordinate for a CSS `radial-gradient` or `background-position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RadialCoord {
    /// Percentage of the box dimension (`0.0..=100.0`).
    Percent(f32),
    /// Fixed offset in logical pixels from the box origin.
    Px(f32),
    /// Latched at `pointerdown` (`--krui-pointer-x/y/xp/yp`).
    PointerLatched {
        /// Fallback percentage (`0.0..=100.0`) before any pointer press.
        fallback_pct: f32,
    },
    /// Live pointer hover coordinate (`--krui-hover-x/y`).
    PointerHover {
        /// Fallback percentage (`0.0..=100.0`) while unhovered.
        fallback_pct: f32,
    },
}

impl Default for RadialCoord {
    fn default() -> Self {
        Self::Percent(50.0)
    }
}

impl RadialCoord {
    /// Center coordinate (`50%`).
    pub const CENTER: Self = Self::Percent(50.0);

    /// Resolves this coordinate to logical pixels relative to `extent` (`width` or `height`).
    #[inline]
    pub fn resolve_px(self, extent: f32, latched: Option<f32>, hover: Option<f32>) -> f32 {
        match self {
            Self::Percent(p) => extent * (p * 0.01),
            Self::Px(px) => px,
            Self::PointerLatched { fallback_pct } => {
                latched.unwrap_or(extent * (fallback_pct * 0.01))
            }
            Self::PointerHover { fallback_pct } => hover.unwrap_or(extent * (fallback_pct * 0.01)),
        }
    }

    /// Returns `true` when this coordinate reads a pointerdown-latched variable.
    #[inline]
    pub const fn uses_latched_pointer(self) -> bool {
        matches!(self, Self::PointerLatched { .. })
    }

    /// Returns `true` when this coordinate reads a live hover pointer variable.
    #[inline]
    pub const fn uses_hover_pointer(self) -> bool {
        matches!(self, Self::PointerHover { .. })
    }
}

/// Single color stop inside a multi-stop or conic gradient.
#[derive(Clone, Copy, Debug)]
pub struct GradientStop {
    /// Stop color in 8-bit sRGB.
    pub color: Color,
    /// Normalized stop position (`0.0..=1.0`) when `!is_px`, or raw logical pixels when `is_px`.
    pub position: f32,
    /// `true` when `position` stores an unresolved pixel length to normalize against box span.
    pub is_px: bool,
}

impl PartialEq for GradientStop {
    fn eq(&self, other: &Self) -> bool {
        self.color == other.color
            && self.is_px == other.is_px
            && f32_eq_canonical(self.position, other.position)
    }
}
impl Eq for GradientStop {}

static GRADIENT_STOPS: OnceLock<RwLock<BoundedSliceInterner<GradientStop>>> = OnceLock::new();
static EPHEMERAL_GRADIENT_STOPS: OnceLock<RwLock<BoundedSliceInterner<GradientStop>>> =
    OnceLock::new();
const MAX_EPHEMERAL_GRADIENT_STOPS: usize = 1_024;

fn stops_store() -> &'static RwLock<BoundedSliceInterner<GradientStop>> {
    GRADIENT_STOPS.get_or_init(|| RwLock::new(BoundedSliceInterner::default()))
}

fn ephemeral_stops_store() -> &'static RwLock<BoundedSliceInterner<GradientStop>> {
    EPHEMERAL_GRADIENT_STOPS.get_or_init(|| {
        RwLock::new(BoundedSliceInterner::with_max_slots(
            MAX_EPHEMERAL_GRADIENT_STOPS,
        ))
    })
}

fn hash_stops(stops: &[GradientStop]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    hash_mix(&mut h, stops.len() as u64);
    for s in stops {
        let packed = u32::from_le_bytes([s.color.r, s.color.g, s.color.b, s.color.a]);
        hash_mix(&mut h, packed as u64);
        hash_mix(&mut h, f32_canonical_bits(s.position) as u64);
        hash_mix(&mut h, u64::from(s.is_px));
    }
    h
}

fn intern_gradient_stops(stops: Vec<GradientStop>) -> Option<u32> {
    let key_hash = hash_stops(&stops);
    let mut write = stops_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    write.intern_evicting_with(stops, key_hash, |a, b| a == b)
}

fn intern_ephemeral_stops(stops: Vec<GradientStop>) -> Option<u32> {
    let key_hash = hash_stops(&stops);
    let mut write = ephemeral_stops_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    write.intern_evicting_with(stops, key_hash, |a, b| a == b)
}

/// `Copy` + `const`-constructible handle to ordered multi-stop gradient colors.
#[derive(Clone, Copy, Debug, Default)]
pub enum GradientStopsRef {
    #[default]
    Empty,
    Static(&'static [GradientStop]),
    Interned(u32),
    Ephemeral(u32),
}

impl GradientStopsRef {
    /// Creates a compile-time static stop slice reference.
    pub const fn static_ref(stops: &'static [GradientStop]) -> Self {
        if stops.is_empty() {
            Self::Empty
        } else {
            Self::Static(stops)
        }
    }

    /// Interns a dynamic slice of gradient stops into a `Copy` handle.
    pub fn from_stops(stops: &[GradientStop]) -> Self {
        if stops.is_empty() {
            Self::Empty
        } else {
            intern_gradient_stops(stops.to_vec()).map_or(Self::Empty, Self::Interned)
        }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Passes the underlying [`GradientStop`] slice to `f`.
    pub fn with_stops<R>(self, f: impl FnOnce(&[GradientStop]) -> R) -> R {
        match self {
            Self::Empty => f(&[]),
            Self::Static(s) => f(s),
            Self::Interned(idx) => {
                let arc = stops_store().read().ok().and_then(|s| s.get(idx));
                match arc {
                    Some(a) => f(&a),
                    None => f(&[]),
                }
            }
            Self::Ephemeral(idx) => {
                let arc = ephemeral_stops_store().read().ok().and_then(|s| s.get(idx));
                match arc {
                    Some(a) => f(&a),
                    None => f(&[]),
                }
            }
        }
    }

    /// Resolves any pixel-unit stops against `span_px` (zero-alloc no-op when all stops are normalized).
    pub fn resolve_for_span(self, span_px: f32) -> (Self, Option<[f32; 3]>) {
        if self.is_empty() {
            return (self, None);
        }
        let denom = if span_px.is_finite() {
            span_px.max(1.0)
        } else {
            1.0
        };
        let (has_px, resolved_vec) = self.with_stops(|stops| {
            if !stops.iter().any(|s| s.is_px) {
                return (false, Vec::new());
            }
            let norm: Vec<GradientStop> = stops
                .iter()
                .map(|s| GradientStop {
                    color: s.color,
                    position: if s.is_px {
                        (s.position / denom).clamp(0.0, 1.0)
                    } else {
                        s.position.clamp(0.0, 1.0)
                    },
                    is_px: false,
                })
                .collect();
            (true, norm)
        });
        if !has_px {
            return (self, None);
        }
        let first = resolved_vec.first().map_or(0.0, |s| s.position);
        let last = resolved_vec.last().map_or(1.0, |s| s.position);
        let mid = if resolved_vec.len() == 3 {
            resolved_vec[1].position
        } else if resolved_vec.len() > 3 && resolved_vec.len() % 2 == 1 {
            resolved_vec[resolved_vec.len() / 2].position
        } else {
            0.5
        };
        (
            intern_ephemeral_stops(resolved_vec).map_or(Self::Empty, Self::Ephemeral),
            Some([first, mid, last]),
        )
    }

    /// Resolves any pixel-unit stops against `span_px` into a caller-owned buffer without interning.
    pub fn resolve_stops_for_span(
        self,
        span_px: f32,
        out: &mut Vec<GradientStop>,
    ) -> Option<[f32; 3]> {
        out.clear();
        if self.is_empty() {
            return None;
        }
        let denom = if span_px.is_finite() {
            span_px.max(1.0)
        } else {
            1.0
        };
        let has_px = self.with_stops(|stops| {
            if !stops.iter().any(|s| s.is_px) {
                return false;
            }
            out.reserve(stops.len());
            for s in stops {
                out.push(GradientStop {
                    color: s.color,
                    position: if s.is_px {
                        (s.position / denom).clamp(0.0, 1.0)
                    } else {
                        s.position.clamp(0.0, 1.0)
                    },
                    is_px: false,
                });
            }
            true
        });
        if !has_px {
            return None;
        }
        let first = out.first().map_or(0.0, |s| s.position);
        let last = out.last().map_or(1.0, |s| s.position);
        let mid = if out.len() == 3 {
            out[1].position
        } else if out.len() > 3 && out.len() % 2 == 1 {
            out[out.len() / 2].position
        } else {
            0.5
        };
        Some([first, mid, last])
    }

    /// Returns a fast deterministic 64-bit content hash for GPU LUT caching.
    pub fn cache_key(self) -> u64 {
        self.with_stops(hash_stops)
    }
}

impl PartialEq for GradientStopsRef {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Static(a), Self::Static(b)) => a == b,
            (Self::Interned(a), Self::Interned(b)) if a == b => true,
            _ => self.with_stops(|a| other.with_stops(|b| a == b)),
        }
    }
}
impl Eq for GradientStopsRef {}

/// Evaluates normalized stop offset `t` (`0.0..=1.0`) in premultiplied RGBA `[0..1; 4]`.
pub fn sample_premul_rgba(stops: &[GradientStop], t: f32) -> [f32; 4] {
    if stops.is_empty() {
        return [0.0; 4];
    }
    let tc = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !stops[0].position.is_finite() || tc <= stops[0].position {
        return to_premul_f32(stops[0].color);
    }
    let last = stops[stops.len() - 1];
    if !last.position.is_finite() || tc >= last.position {
        return to_premul_f32(last.color);
    }
    for win in stops.windows(2) {
        let (a, b) = (win[0], win[1]);
        if !a.position.is_finite() || !b.position.is_finite() {
            return to_premul_f32(a.color);
        }
        if tc <= b.position {
            let span = (b.position - a.position).max(1e-5);
            let f = ((tc - a.position) / span).clamp(0.0, 1.0);
            let pa = to_premul_f32(a.color);
            let pb = to_premul_f32(b.color);
            return [
                pa[0] + (pb[0] - pa[0]) * f,
                pa[1] + (pb[1] - pa[1]) * f,
                pa[2] + (pb[2] - pa[2]) * f,
                pa[3] + (pb[3] - pa[3]) * f,
            ];
        }
    }
    to_premul_f32(last.color)
}

#[inline]
fn to_premul_f32(c: Color) -> [f32; 4] {
    let a = c.a as f32 / 255.0;
    [
        (c.r as f32 / 255.0) * a,
        (c.g as f32 / 255.0) * a,
        (c.b as f32 / 255.0) * a,
        a,
    ]
}

/// Rasterizes `stops` across `[0.0..=max_pos]` into a premultiplied `width x 1` RGBA8 LUT.
pub fn rasterize_lut_rgba8(stops: &[GradientStop], width: usize, max_pos: f32) -> Vec<u8> {
    let w = width.max(2);
    let span = if max_pos.is_finite() {
        max_pos.clamp(1e-4, 1.0)
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(w * 4);
    for i in 0..w {
        let t = (i as f32 / (w - 1) as f32) * span;
        let pm = sample_premul_rgba(stops, t);
        for ch in pm {
            out.push((ch.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

/// CSS `conic-gradient(...)` specification with pointer-bound center coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConicGradient {
    /// Starting angle in degrees clockwise from 12 o'clock (`from <angle>`).
    pub from_angle_deg: f32,
    /// Horizontal center coordinate.
    pub center_x: RadialCoord,
    /// Vertical center coordinate.
    pub center_y: RadialCoord,
    /// Ordered stop list (`position` normalized in `0.0..=1.0`).
    pub stops: GradientStopsRef,
    /// `true` for `repeating-conic-gradient(...)`.
    pub repeating: bool,
}

impl Default for ConicGradient {
    fn default() -> Self {
        Self {
            from_angle_deg: 0.0,
            center_x: RadialCoord::CENTER,
            center_y: RadialCoord::CENTER,
            stops: GradientStopsRef::Empty,
            repeating: false,
        }
    }
}

impl ConicGradient {
    /// Returns `true` when either center coordinate reads `--krui-pointer-*`.
    #[inline]
    pub const fn uses_latched_pointer(&self) -> bool {
        self.center_x.uses_latched_pointer() || self.center_y.uses_latched_pointer()
    }

    /// Returns `true` when either center coordinate reads `--krui-hover-*`.
    #[inline]
    pub const fn uses_hover_pointer(&self) -> bool {
        self.center_x.uses_hover_pointer() || self.center_y.uses_hover_pointer()
    }
}
