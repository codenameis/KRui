//! CSS Grid track sizing and placement (`GridTrack`, `GridTrackList`, `GridLinePair`) for `LayoutStyle`.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{OnceLock, RwLock};

/// Maximum number of explicit CSS Grid tracks stored in a [`GridTrackList`].
pub const MAX_GRID_TRACKS: usize = 16;

const HAS_NAN_FLAG: u32 = 1 << 31;
const INDEX_MASK: u32 = !HAS_NAN_FLAG;

/// CSS Grid `repeat(...)` auto-placement mode (`auto-fit` vs `auto-fill`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum AutoRepeatMode {
    /// Collapse empty repeated tracks (`repeat(auto-fit, ...)`).
    #[default]
    AutoFit,
    /// Preserve empty repeated tracks (`repeat(auto-fill, ...)`).
    AutoFill,
}

/// Minimum bound of a CSS Grid track or `minmax(...)` function.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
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

fn track_has_nan(track: &GridTrack) -> bool {
    match track {
        GridTrack::Px(v) | GridTrack::Percent(v) | GridTrack::Fr(v) => v.is_nan(),
        GridTrack::MinMaxPxFr { min_px, max_fr } => min_px.is_nan() || max_fr.is_nan(),
        GridTrack::MinMax { min, max } | GridTrack::AutoRepeat { min, max, .. } => {
            let m_nan = matches!(min, GridMinTrack::Px(v) | GridMinTrack::Percent(v) if v.is_nan());
            let x_nan = matches!(
                max,
                GridMaxTrack::Px(v) | GridMaxTrack::Percent(v) | GridMaxTrack::Fr(v) if v.is_nan()
            );
            m_nan || x_nan
        }
        _ => false,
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
                v.to_bits().hash(&mut h);
            }
            GridTrack::Percent(v) => {
                4_u8.hash(&mut h);
                v.to_bits().hash(&mut h);
            }
            GridTrack::Fr(v) => {
                5_u8.hash(&mut h);
                v.to_bits().hash(&mut h);
            }
            GridTrack::MinMaxPxFr { min_px, max_fr } => {
                6_u8.hash(&mut h);
                min_px.to_bits().hash(&mut h);
                max_fr.to_bits().hash(&mut h);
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
            v.to_bits().hash(h);
        }
        GridMinTrack::Percent(v) => {
            4_u8.hash(h);
            v.to_bits().hash(h);
        }
    }
    match max {
        GridMaxTrack::Auto => 0_u8.hash(h),
        GridMaxTrack::MinContent => 1_u8.hash(h),
        GridMaxTrack::MaxContent => 2_u8.hash(h),
        GridMaxTrack::Px(v) => {
            3_u8.hash(h);
            v.to_bits().hash(h);
        }
        GridMaxTrack::Percent(v) => {
            4_u8.hash(h);
            v.to_bits().hash(h);
        }
        GridMaxTrack::Fr(v) => {
            5_u8.hash(h);
            v.to_bits().hash(h);
        }
    }
}

#[derive(Default)]
struct GridTrackInterner {
    slices: Vec<&'static [GridTrack]>,
    buckets: HashMap<u64, Vec<u32>>,
}

static GRID_TRACK_INTERNER: OnceLock<RwLock<GridTrackInterner>> = OnceLock::new();

fn grid_interner() -> &'static RwLock<GridTrackInterner> {
    GRID_TRACK_INTERNER.get_or_init(|| RwLock::new(GridTrackInterner::default()))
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
    let has_nan = capped.iter().any(track_has_nan);
    let key_hash = hash_tracks(&capped);

    if !has_nan {
        if let Ok(read) = grid_interner().read() {
            if let Some(indices) = read.buckets.get(&key_hash) {
                if let Some(&id) = indices
                    .iter()
                    .find(|&&id| read.slices[(id - 1) as usize] == capped.as_slice())
                {
                    return id;
                }
            }
        }
    }

    let mut write = grid_interner()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if !has_nan {
        if let Some(indices) = write.buckets.get(&key_hash) {
            if let Some(&id) = indices
                .iter()
                .find(|&&id| write.slices[(id - 1) as usize] == capped.as_slice())
            {
                return id;
            }
        }
    }
    let next_slot = (write.slices.len() + 1) as u32;
    let leaked: &'static [GridTrack] = Box::leak(capped.into_boxed_slice());
    write.slices.push(leaked);
    if has_nan {
        next_slot | HAS_NAN_FLAG
    } else {
        write.buckets.entry(key_hash).or_default().push(next_slot);
        next_slot
    }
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
        if ((self.0 | other.0) & HAS_NAN_FLAG) == 0 && self.0 == other.0 {
            return true;
        }
        if (self.0 == 0) != (other.0 == 0) {
            return false;
        }
        self.as_slice() == other.as_slice()
    }
}

#[cfg(feature = "preview")]
impl serde::Serialize for GridTrackList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_slice().serialize(serializer)
    }
}

#[cfg(feature = "preview")]
impl<'de> serde::Deserialize<'de> for GridTrackList {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let tracks = Vec::<GridTrack>::deserialize(deserializer)?;
        Ok(Self::from_slice(&tracks))
    }
}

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

    /// Returns the active slice of [`GridTrack`] definitions.
    #[inline]
    pub fn as_slice(&self) -> &[GridTrack] {
        let idx = self.0 & INDEX_MASK;
        if idx == 0 {
            return &[];
        }
        let slot = (idx - 1) as usize;
        grid_interner()
            .read()
            .ok()
            .and_then(|read| read.slices.get(slot).copied())
            .unwrap_or(&[])
    }

    /// Number of active tracks (`0..=16`).
    #[inline]
    pub fn len(&self) -> usize {
        if self.0 == 0 {
            0
        } else {
            self.as_slice().len()
        }
    }

    /// Returns `true` when no explicit grid tracks are configured.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        (self.0 & INDEX_MASK) == 0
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
        assert_eq!(GridTrackList::EMPTY.as_slice(), &[]);
        assert!(GridTrackList::EMPTY.is_empty());
    }
}
