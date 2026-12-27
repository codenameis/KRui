//! CSS Grid track sizing and placement (`GridTrack`, `GridTrackList`, `GridLinePair`) for `LayoutStyle`.

use crate::calc_len::{f32_canonical_bits, f32_eq_canonical, BoundedSliceInterner};
use std::hash::{Hash, Hasher};
use std::sync::{OnceLock, RwLock};

/// Maximum number of explicit CSS Grid tracks stored in a [`GridTrackList`].
pub const MAX_GRID_TRACKS: usize = 16;

/// CSS Grid `repeat(...)` auto-placement mode (`auto-fit` vs `auto-fill`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AutoRepeatMode {
    /// Collapse empty repeated tracks (`repeat(auto-fit, ...)`).
    #[default]
    AutoFit,
    /// Preserve empty repeated tracks (`repeat(auto-fill, ...)`).
    AutoFill,
}

/// Minimum bound of a CSS Grid track or `minmax(...)` function.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum GridMinTrack {
    /// Automatic intrinsic minimum (`auto`).
    #[default]
    Auto,
    /// Minimum intrinsic content size (`min-content`).
    MinContent,
    /// Maximum intrinsic content size (`max-content`).
    MaxContent,
    /// Fixed logical pixel minimum (`200px`).
    Px(f32),
    /// Percentage of grid container dimension (`25%`).
    Percent(f32),
}

/// Maximum bound of a CSS Grid track or `minmax(...)` function.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum GridMaxTrack {
    /// Automatic intrinsic maximum (`auto`).
    #[default]
    Auto,
    /// Minimum intrinsic content size (`min-content`).
    MinContent,
    /// Maximum intrinsic content size (`max-content`).
    MaxContent,
    /// Fixed logical pixel maximum (`320px`).
    Px(f32),
    /// Percentage of grid container dimension (`50%`).
    Percent(f32),
    /// Flexible fraction of remaining free space (`1fr`).
    Fr(f32),
}

/// CSS `grid-auto-flow` placement algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    /// Place items by filling each row in turn (`row`).
    #[default]
    Row,
    /// Place items by filling each column in turn (`column`).
    Column,
    /// Fill holes left by larger items while scanning rows (`row dense`).
    RowDense,
    /// Fill holes left by larger items while scanning columns (`column dense`).
    ColumnDense,
}

/// Single grid line placement endpoint (`grid-column-start`, `grid-row-end`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridPlacementAtom {
    /// Automatic grid placement (`auto`).
    #[default]
    Auto,
    /// 1-based explicit grid line index (negative counts from the explicit end).
    Line(i16),
    /// Positive span count (`span 4`).
    Span(u16),
}

/// Start and end grid line placement pair (`grid-column` / `grid-row`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GridLinePair {
    /// Starting grid line placement.
    pub start: GridPlacementAtom,
    /// Ending grid line placement.
    pub end: GridPlacementAtom,
}

impl GridLinePair {
    /// Default automatic placement (`auto / auto`).
    pub const AUTO: Self = Self {
        start: GridPlacementAtom::Auto,
        end: GridPlacementAtom::Auto,
    };
}

/// Single CSS Grid track sizing definition (`grid-template-columns` / `grid-template-rows`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum GridTrack {
    /// Content-sized track (`auto`).
    #[default]
    Auto,
    /// Minimum intrinsic content track (`min-content`).
    MinContent,
    /// Maximum intrinsic content track (`max-content`).
    MaxContent,
    /// Fixed pixel track (`120px`).
    Px(f32),
    /// Percentage of grid container size (`25%`).
    Percent(f32),
    /// Flexible fraction of remaining free space (`1fr`, `2fr`).
    Fr(f32),
    /// Shorthand bounded flexible track (`minmax(200px, 1fr)`).
    MinMaxPxFr {
        /// Minimum track size in logical pixels.
        min_px: f32,
        /// Maximum flexible fraction weight.
        max_fr: f32,
    },
    /// General `minmax(min, max)` track.
    MinMax {
        /// Minimum track sizing bound.
        min: GridMinTrack,
        /// Maximum track sizing bound.
        max: GridMaxTrack,
    },
    /// Responsive `repeat(auto-fit | auto-fill, minmax(min, max))` track generator.
    AutoRepeat {
        /// `auto-fit` vs `auto-fill` repetition strategy.
        mode: AutoRepeatMode,
        /// Minimum track size for each repeated column/row.
        min: GridMinTrack,
        /// Maximum track size for each repeated column/row.
        max: GridMaxTrack,
    },
}

fn norm_f32(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn canonicalize_track(track: GridTrack) -> GridTrack {
    match track {
        GridTrack::Px(v) => GridTrack::Px(norm_f32(v)),
        GridTrack::Percent(v) => GridTrack::Percent(norm_f32(v)),
        GridTrack::Fr(v) => GridTrack::Fr(norm_f32(v)),
        GridTrack::MinMaxPxFr { min_px, max_fr } => GridTrack::MinMaxPxFr {
            min_px: norm_f32(min_px),
            max_fr: norm_f32(max_fr),
        },
        GridTrack::MinMax { min, max } => GridTrack::MinMax {
            min: match min {
                GridMinTrack::Px(v) => GridMinTrack::Px(norm_f32(v)),
                GridMinTrack::Percent(v) => GridMinTrack::Percent(norm_f32(v)),
                other => other,
            },
            max: match max {
                GridMaxTrack::Px(v) => GridMaxTrack::Px(norm_f32(v)),
                GridMaxTrack::Percent(v) => GridMaxTrack::Percent(norm_f32(v)),
                GridMaxTrack::Fr(v) => GridMaxTrack::Fr(norm_f32(v)),
                other => other,
            },
        },
        GridTrack::AutoRepeat { mode, min, max } => GridTrack::AutoRepeat {
            mode,
            min: match min {
                GridMinTrack::Px(v) => GridMinTrack::Px(norm_f32(v)),
                GridMinTrack::Percent(v) => GridMinTrack::Percent(norm_f32(v)),
                other => other,
            },
            max: match max {
                GridMaxTrack::Px(v) => GridMaxTrack::Px(norm_f32(v)),
                GridMaxTrack::Percent(v) => GridMaxTrack::Percent(norm_f32(v)),
                GridMaxTrack::Fr(v) => GridMaxTrack::Fr(norm_f32(v)),
                other => other,
            },
        },
        other => other,
    }
}

fn hash_tracks(tracks: &[GridTrack]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tracks.len().hash(&mut h);
    for t in tracks {
        match *t {
            GridTrack::Auto => 0_u8.hash(&mut h),
            GridTrack::MinContent => 1_u8.hash(&mut h),
            GridTrack::MaxContent => 2_u8.hash(&mut h),
            GridTrack::Px(v) => {
                3_u8.hash(&mut h);
                f32_canonical_bits(v).hash(&mut h);
            }
            GridTrack::Percent(v) => {
                4_u8.hash(&mut h);
                f32_canonical_bits(v).hash(&mut h);
            }
            GridTrack::Fr(v) => {
                5_u8.hash(&mut h);
                f32_canonical_bits(v).hash(&mut h);
            }
            GridTrack::MinMaxPxFr { min_px, max_fr } => {
                6_u8.hash(&mut h);
                f32_canonical_bits(min_px).hash(&mut h);
                f32_canonical_bits(max_fr).hash(&mut h);
            }
            GridTrack::MinMax { min, max } => {
                7_u8.hash(&mut h);
                hash_min_max(&mut h, min, max);
            }
            GridTrack::AutoRepeat { mode, min, max } => {
                8_u8.hash(&mut h);
                (mode == AutoRepeatMode::AutoFill).hash(&mut h);
                hash_min_max(&mut h, min, max);
            }
        }
    }
    h.finish()
}

fn hash_min_max(h: &mut impl Hasher, min: GridMinTrack, max: GridMaxTrack) {
    match min {
        GridMinTrack::Auto => 0_u8.hash(h),
        GridMinTrack::MinContent => 1_u8.hash(h),
        GridMinTrack::MaxContent => 2_u8.hash(h),
        GridMinTrack::Px(v) => {
            3_u8.hash(h);
            f32_canonical_bits(v).hash(h);
        }
        GridMinTrack::Percent(v) => {
            4_u8.hash(h);
            f32_canonical_bits(v).hash(h);
        }
    }
    match max {
        GridMaxTrack::Auto => 0_u8.hash(h),
        GridMaxTrack::MinContent => 1_u8.hash(h),
        GridMaxTrack::MaxContent => 2_u8.hash(h),
        GridMaxTrack::Px(v) => {
            3_u8.hash(h);
            f32_canonical_bits(v).hash(h);
        }
        GridMaxTrack::Percent(v) => {
            4_u8.hash(h);
            f32_canonical_bits(v).hash(h);
        }
        GridMaxTrack::Fr(v) => {
            5_u8.hash(h);
            f32_canonical_bits(v).hash(h);
        }
    }
}

fn eq_min_track(a: GridMinTrack, b: GridMinTrack) -> bool {
    match (a, b) {
        (GridMinTrack::Auto, GridMinTrack::Auto)
        | (GridMinTrack::MinContent, GridMinTrack::MinContent)
        | (GridMinTrack::MaxContent, GridMinTrack::MaxContent) => true,
        (GridMinTrack::Px(x), GridMinTrack::Px(y))
        | (GridMinTrack::Percent(x), GridMinTrack::Percent(y)) => f32_eq_canonical(x, y),
        _ => false,
    }
}

fn eq_max_track(a: GridMaxTrack, b: GridMaxTrack) -> bool {
    match (a, b) {
        (GridMaxTrack::Auto, GridMaxTrack::Auto)
        | (GridMaxTrack::MinContent, GridMaxTrack::MinContent)
        | (GridMaxTrack::MaxContent, GridMaxTrack::MaxContent) => true,
        (GridMaxTrack::Px(x), GridMaxTrack::Px(y))
        | (GridMaxTrack::Percent(x), GridMaxTrack::Percent(y))
        | (GridMaxTrack::Fr(x), GridMaxTrack::Fr(y)) => f32_eq_canonical(x, y),
        _ => false,
    }
}

fn eq_tracks(a: &[GridTrack], b: &[GridTrack]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(&x, &y)| match (x, y) {
            (GridTrack::Auto, GridTrack::Auto)
            | (GridTrack::MinContent, GridTrack::MinContent)
            | (GridTrack::MaxContent, GridTrack::MaxContent) => true,
            (GridTrack::Px(l), GridTrack::Px(r))
            | (GridTrack::Percent(l), GridTrack::Percent(r))
            | (GridTrack::Fr(l), GridTrack::Fr(r)) => f32_eq_canonical(l, r),
            (
                GridTrack::MinMaxPxFr {
                    min_px: l0,
                    max_fr: l1,
                },
                GridTrack::MinMaxPxFr {
                    min_px: r0,
                    max_fr: r1,
                },
            ) => f32_eq_canonical(l0, r0) && f32_eq_canonical(l1, r1),
            (GridTrack::MinMax { min: l0, max: l1 }, GridTrack::MinMax { min: r0, max: r1 }) => {
                eq_min_track(l0, r0) && eq_max_track(l1, r1)
            }
            (
                GridTrack::AutoRepeat {
                    mode: lm,
                    min: l0,
                    max: l1,
                },
                GridTrack::AutoRepeat {
                    mode: rm,
                    min: r0,
                    max: r1,
                },
            ) => lm == rm && eq_min_track(l0, r0) && eq_max_track(l1, r1),
            _ => false,
        })
}

static GRID_TRACK_INTERNER: OnceLock<RwLock<BoundedSliceInterner<GridTrack>>> = OnceLock::new();

fn grid_interner() -> &'static RwLock<BoundedSliceInterner<GridTrack>> {
    GRID_TRACK_INTERNER.get_or_init(|| RwLock::new(BoundedSliceInterner::default()))
}

fn intern_track_slice(slice: &[GridTrack]) -> u32 {
    if slice.is_empty() {
        return 0;
    }
    let capped: Vec<GridTrack> = slice
        .iter()
        .take(MAX_GRID_TRACKS)
        .copied()
        .map(canonicalize_track)
        .collect();
    let key_hash = hash_tracks(&capped);
    let mut write = grid_interner()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    write
        .intern_evicting_with(capped, key_hash, eq_tracks)
        .unwrap_or(0)
}

/// Compact 4-byte `Copy` handle to up to [`MAX_GRID_TRACKS`] CSS Grid track definitions.
#[derive(Clone, Copy, Debug)]
pub struct GridTrackList(u32);

impl Default for GridTrackList {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl PartialEq for GridTrackList {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        if self.0 == other.0 {
            return true;
        }
        if (self.0 == 0) != (other.0 == 0) {
            return false;
        }
        self.with_tracks(|a| other.with_tracks(|b| eq_tracks(a, b)))
    }
}
impl Eq for GridTrackList {}

impl GridTrackList {
    /// Empty track list (`0` explicit tracks).
    pub const EMPTY: Self = Self(0);

    /// Builds a [`GridTrackList`] from up to [`MAX_GRID_TRACKS`] tracks (clamping excess tracks to 16).
    pub fn from_slice(slice: &[GridTrack]) -> Self {
        Self(intern_track_slice(slice))
    }

    /// Builds `count` (`0..=16`) identical tracks of `track`.
    pub fn repeat_track(count: u8, track: GridTrack) -> Self {
        let clamped = (count as usize).min(MAX_GRID_TRACKS);
        if clamped == 0 {
            return Self::EMPTY;
        }
        let tracks = [track; MAX_GRID_TRACKS];
        Self::from_slice(&tracks[..clamped])
    }

    /// Builds `repeat(count, <fr_value>fr)` up to [`MAX_GRID_TRACKS`] tracks.
    pub fn repeat_fr(count: u8, fr_value: f32) -> Self {
        Self::repeat_track(count, GridTrack::Fr(fr_value))
    }

    /// Passes the active slice of [`GridTrack`] definitions to `f` without leaking memory.
    #[inline]
    pub fn with_tracks<R>(self, f: impl FnOnce(&[GridTrack]) -> R) -> R {
        if self.0 == 0 {
            return f(&[]);
        }
        let arc = grid_interner()
            .read()
            .ok()
            .and_then(|read| read.get(self.0));
        match arc {
            Some(a) => f(&a),
            None => f(&[]),
        }
    }

    /// Number of active tracks (`0..=16`).
    #[inline]
    pub fn len(&self) -> usize {
        self.with_tracks(<[GridTrack]>::len)
    }

    /// Returns `true` when no explicit grid tracks are configured.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayoutStyle;

    #[test]
    fn grid_track_list_is_four_bytes_and_shrinks_layout_style() {
        assert_eq!(std::mem::size_of::<GridTrackList>(), 4);
        assert!(
            std::mem::size_of::<LayoutStyle>() <= 420,
            "LayoutStyle size should stay <= 420B after GridTrackList interning, got {}",
            std::mem::size_of::<LayoutStyle>()
        );
        let a = GridTrackList::from_slice(&[GridTrack::Fr(1.0), GridTrack::Px(-0.0)]);
        let b = GridTrackList::from_slice(&[GridTrack::Fr(1.0), GridTrack::Px(0.0)]);
        assert_eq!(a, b);
        assert_eq!(a.0, b.0);
        GridTrackList::EMPTY.with_tracks(|t| assert_eq!(t, &[]));
        assert!(GridTrackList::EMPTY.is_empty());
    }
}
