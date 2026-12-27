//! CSS `clip-path` basic-shape representations (`polygon()`, `path()`, `circle()`, `ellipse()`, `inset()`).

use crate::calc_len::{f32_canonical_bits, f32_eq_canonical, hash_mix, BoundedSliceInterner};
use std::sync::{OnceLock, RwLock};

/// SVG / CSS polygon fill rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClipFillRule {
    /// Non-zero winding rule (CSS/SVG default).
    #[default]
    NonZero,
    /// Even-odd alternating parity rule.
    EvenOdd,
}

/// 1D coordinate resolving in logical pixels or percent of box width/height.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ClipCoord {
    /// Fixed offset in logical pixels.
    pub px: f32,
    /// Normalized box fraction (`0.5` = `50%`).
    pub frac: f32,
}

impl ClipCoord {
    pub const ZERO: Self = Self { px: 0.0, frac: 0.0 };

    #[inline]
    pub const fn px(px: f32) -> Self {
        Self { px, frac: 0.0 }
    }

    #[inline]
    pub const fn frac(frac: f32) -> Self {
        Self { px: 0.0, frac }
    }

    #[inline]
    pub fn resolve(self, extent: f32) -> f32 {
        self.px + extent * self.frac
    }
}

/// CSS `circle()` / `ellipse()` radius length or keyword.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ClipRadius {
    /// Explicit length / percentage against reference dimension.
    Length(ClipCoord),
    /// Distance from shape center to the closest box side.
    #[default]
    ClosestSide,
    /// Distance from shape center to the farthest box side.
    FarthestSide,
}

/// SVG `path()` drawing command inside `clip-path: path(...)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClipPathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

static CLIP_POLYGONS: OnceLock<RwLock<BoundedSliceInterner<ClipCoord>>> = OnceLock::new();
static CLIP_PATH_CMDS: OnceLock<RwLock<BoundedSliceInterner<ClipPathCmd>>> = OnceLock::new();

fn hash_clip_coords(items: &[ClipCoord]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    hash_mix(&mut h, items.len() as u64);
    for c in items {
        hash_mix(&mut h, f32_canonical_bits(c.px) as u64);
        hash_mix(&mut h, f32_canonical_bits(c.frac) as u64);
    }
    h
}

fn eq_clip_coords(a: &[ClipCoord], b: &[ClipCoord]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| f32_eq_canonical(x.px, y.px) && f32_eq_canonical(x.frac, y.frac))
}

fn hash_clip_cmds(items: &[ClipPathCmd]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    hash_mix(&mut h, items.len() as u64);
    for cmd in items {
        match *cmd {
            ClipPathCmd::MoveTo(x, y) => {
                hash_mix(&mut h, 1);
                hash_mix(&mut h, f32_canonical_bits(x) as u64);
                hash_mix(&mut h, f32_canonical_bits(y) as u64);
            }
            ClipPathCmd::LineTo(x, y) => {
                hash_mix(&mut h, 2);
                hash_mix(&mut h, f32_canonical_bits(x) as u64);
                hash_mix(&mut h, f32_canonical_bits(y) as u64);
            }
            ClipPathCmd::QuadTo(x1, y1, x, y) => {
                hash_mix(&mut h, 3);
                for v in [x1, y1, x, y] {
                    hash_mix(&mut h, f32_canonical_bits(v) as u64);
                }
            }
            ClipPathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                hash_mix(&mut h, 4);
                for v in [x1, y1, x2, y2, x, y] {
                    hash_mix(&mut h, f32_canonical_bits(v) as u64);
                }
            }
            ClipPathCmd::Close => hash_mix(&mut h, 5),
        }
    }
    h
}

fn eq_clip_cmd(a: ClipPathCmd, b: ClipPathCmd) -> bool {
    match (a, b) {
        (ClipPathCmd::MoveTo(ax, ay), ClipPathCmd::MoveTo(bx, by))
        | (ClipPathCmd::LineTo(ax, ay), ClipPathCmd::LineTo(bx, by)) => {
            f32_eq_canonical(ax, bx) && f32_eq_canonical(ay, by)
        }
        (ClipPathCmd::QuadTo(a1, a2, a3, a4), ClipPathCmd::QuadTo(b1, b2, b3, b4)) => {
            f32_eq_canonical(a1, b1)
                && f32_eq_canonical(a2, b2)
                && f32_eq_canonical(a3, b3)
                && f32_eq_canonical(a4, b4)
        }
        (
            ClipPathCmd::CubicTo(a1, a2, a3, a4, a5, a6),
            ClipPathCmd::CubicTo(b1, b2, b3, b4, b5, b6),
        ) => {
            f32_eq_canonical(a1, b1)
                && f32_eq_canonical(a2, b2)
                && f32_eq_canonical(a3, b3)
                && f32_eq_canonical(a4, b4)
                && f32_eq_canonical(a5, b5)
                && f32_eq_canonical(a6, b6)
        }
        (ClipPathCmd::Close, ClipPathCmd::Close) => true,
        _ => false,
    }
}

fn eq_clip_cmds(a: &[ClipPathCmd], b: &[ClipPathCmd]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(&x, &y)| eq_clip_cmd(x, y))
}

/// Interned `Copy` handle storing `[x0, y0, x1, y1, ...]` vertices for `polygon(...)`.
/// `0` is permanently reserved as the empty sentinel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipPolygonRef(u32);

impl ClipPolygonRef {
    /// Empty sentinel handle.
    pub const EMPTY: Self = Self(0);

    /// Interns `(x, y)` coordinate pairs into `ClipPolygonRef`.
    pub fn from_pairs(pairs: &[(ClipCoord, ClipCoord)]) -> Self {
        if pairs.is_empty() {
            return Self::EMPTY;
        }
        let mut flat = Vec::with_capacity(pairs.len() * 2);
        for &(x, y) in pairs {
            flat.push(x);
            flat.push(y);
        }
        let key_hash = hash_clip_coords(&flat);
        let store = CLIP_POLYGONS.get_or_init(|| RwLock::new(BoundedSliceInterner::default()));
        let mut write = store.write().unwrap_or_else(|p| p.into_inner());
        Self(
            write
                .intern_evicting_with(flat, key_hash, eq_clip_coords)
                .unwrap_or(0),
        )
    }

    /// Passes `(x, y)` slice in flat `ClipCoord` pairs to `f`.
    pub fn with_coords<R>(self, f: impl FnOnce(&[ClipCoord]) -> R) -> R {
        if self.0 == 0 {
            return f(&[]);
        }
        let arc = CLIP_POLYGONS
            .get()
            .and_then(|s| s.read().ok())
            .and_then(|v| v.get(self.0));
        match arc {
            Some(a) => f(&a),
            None => f(&[]),
        }
    }
}

/// Interned `Copy` handle storing normalized SVG `path(...)` commands.
/// `0` is permanently reserved as the empty sentinel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipPathCmdsRef(u32);

impl ClipPathCmdsRef {
    /// Empty sentinel handle.
    pub const EMPTY: Self = Self(0);

    /// Interns a slice of normalized [`ClipPathCmd`]s.
    pub fn from_cmds(cmds: &[ClipPathCmd]) -> Self {
        if cmds.is_empty() {
            return Self::EMPTY;
        }
        let owned = cmds.to_vec();
        let key_hash = hash_clip_cmds(&owned);
        let store = CLIP_PATH_CMDS.get_or_init(|| RwLock::new(BoundedSliceInterner::default()));
        let mut write = store.write().unwrap_or_else(|p| p.into_inner());
        Self(
            write
                .intern_evicting_with(owned, key_hash, eq_clip_cmds)
                .unwrap_or(0),
        )
    }

    /// Passes underlying [`ClipPathCmd`] slice to `f`.
    pub fn with_cmds<R>(self, f: impl FnOnce(&[ClipPathCmd]) -> R) -> R {
        if self.0 == 0 {
            return f(&[]);
        }
        let arc = CLIP_PATH_CMDS
            .get()
            .and_then(|s| s.read().ok())
            .and_then(|v| v.get(self.0));
        match arc {
            Some(a) => f(&a),
            None => f(&[]),
        }
    }
}

/// Compact `Copy` CSS `clip-path` geometry stored on `PaintStyle`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClipShape {
    Polygon {
        fill_rule: ClipFillRule,
        points: ClipPolygonRef,
    },
    Path {
        fill_rule: ClipFillRule,
        cmds: ClipPathCmdsRef,
    },
    Circle {
        cx: ClipCoord,
        cy: ClipCoord,
        radius: ClipRadius,
    },
    Ellipse {
        cx: ClipCoord,
        cy: ClipCoord,
        rx: ClipRadius,
        ry: ClipRadius,
    },
    Inset {
        top: ClipCoord,
        right: ClipCoord,
        bottom: ClipCoord,
        left: ClipCoord,
        radii: [f32; 4],
    },
}
