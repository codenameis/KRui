//! Pure CSS `animation` specification and interned animation list storage.

use crate::easing::TransitionCurve;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

const MAX_INTERNED_ANIM_LISTS: usize = 4_096;

/// CSS `animation-fill-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AnimationFillMode {
    #[default]
    None,
    Forwards,
    Backwards,
    Both,
}

/// CSS `animation-direction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AnimationDirection {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

/// Per-node CSS `animation` configuration referencing a compiled `KeyframesDef` by name.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AnimationSpec {
    pub name: String,
    pub duration_ms: u32,
    pub delay_ms: i32,
    pub timing: TransitionCurve,
    /// `None` represents `infinite`; `Some(n)` is finite repetition count.
    pub iterations: Option<f32>,
    pub direction: AnimationDirection,
    pub fill_mode: AnimationFillMode,
    pub paused: bool,
}

impl AnimationSpec {
    /// Returns `true` when this animation targets a non-empty `@keyframes` name with non-zero duration.
    #[inline]
    pub fn is_configured(&self) -> bool {
        !self.name.is_empty() && self.duration_ms > 0
    }

    /// Evaluates normalized keyframe timeline progress `[0.0, 1.0]` at `elapsed_ms`.
    /// Returns `None` when inactive (before start without `backwards`/`both`, or completed without `forwards`/`both`).
    pub fn sample_progress(&self, elapsed_ms: f64, reduced_motion: bool) -> Option<f32> {
        if !self.is_configured() || !elapsed_ms.is_finite() {
            return None;
        }
        if reduced_motion {
            return match (self.iterations, self.fill_mode) {
                (Some(_), AnimationFillMode::Forwards | AnimationFillMode::Both) => Some(1.0),
                _ => None,
            };
        }
        let dur = self.duration_ms as f64;
        let active_ms = elapsed_ms - self.delay_ms as f64;
        if active_ms < 0.0 {
            return matches!(
                self.fill_mode,
                AnimationFillMode::Backwards | AnimationFillMode::Both
            )
            .then_some(directed_t(0.0, 0, self.direction));
        }
        if let Some(iters) = self.iterations {
            if !iters.is_finite() {
                return None;
            }
            if iters <= 0.0 {
                return matches!(
                    self.fill_mode,
                    AnimationFillMode::Forwards | AnimationFillMode::Both
                )
                .then_some(directed_t(0.0, 0, self.direction));
            }
            let total_ms = dur * (iters as f64);
            if total_ms <= 0.0 || active_ms >= total_ms {
                if matches!(
                    self.fill_mode,
                    AnimationFillMode::Forwards | AnimationFillMode::Both
                ) {
                    let last_iter = (iters.ceil().max(1.0) as u64).saturating_sub(1);
                    let frac = iters.fract();
                    let raw = if frac == 0.0 { 1.0 } else { frac };
                    return Some(directed_t(raw, last_iter, self.direction));
                }
                return None;
            }
        }
        let iter_idx = (active_ms / dur).floor() as u64;
        let iter_t = ((active_ms % dur) / dur) as f32;
        Some(directed_t(iter_t, iter_idx, self.direction))
    }
}

/// `Copy` + `const` representation of a CSS `animation` item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticAnimationSpec {
    pub name: &'static str,
    pub duration_ms: u32,
    pub delay_ms: i32,
    pub timing: TransitionCurve,
    pub iterations: Option<f32>,
    pub direction: AnimationDirection,
    pub fill_mode: AnimationFillMode,
    pub paused: bool,
}

impl StaticAnimationSpec {
    /// Converts this static spec into an owned [`AnimationSpec`].
    pub fn to_spec(self) -> AnimationSpec {
        AnimationSpec {
            name: self.name.to_owned(),
            duration_ms: self.duration_ms,
            delay_ms: self.delay_ms,
            timing: self.timing,
            iterations: self.iterations,
            direction: self.direction,
            fill_mode: self.fill_mode,
            paused: self.paused,
        }
    }
}

struct AnimPool {
    entries: Vec<Arc<[AnimationSpec]>>,
    buckets: HashMap<u64, Vec<u32>>,
}

static ANIM_LIST_STORE: OnceLock<RwLock<AnimPool>> = OnceLock::new();

fn anim_store() -> &'static RwLock<AnimPool> {
    ANIM_LIST_STORE.get_or_init(|| {
        RwLock::new(AnimPool {
            entries: Vec::new(),
            buckets: HashMap::new(),
        })
    })
}

fn hash_anim_list(items: &[AnimationSpec]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    items.len().hash(&mut h);
    for a in items {
        a.name.hash(&mut h);
        a.duration_ms.hash(&mut h);
        a.delay_ms.hash(&mut h);
        a.timing.hash_bits(&mut h);
        a.iterations.map(f32::to_bits).hash(&mut h);
        (a.direction as u8).hash(&mut h);
        (a.fill_mode as u8).hash(&mut h);
        a.paused.hash(&mut h);
    }
    h.finish()
}

fn intern_anim_list_into(
    pool: &mut AnimPool,
    items: Vec<AnimationSpec>,
    cap: usize,
) -> Option<u32> {
    let hash = hash_anim_list(&items);
    if let Some(bucket) = pool.buckets.get(&hash) {
        for &idx in bucket {
            if pool
                .entries
                .get(idx as usize)
                .is_some_and(|e| e.as_ref() == items.as_slice())
            {
                return Some(idx);
            }
        }
    }
    if pool.entries.len() >= cap {
        return None;
    }
    let idx = u32::try_from(pool.entries.len()).ok()?;
    pool.entries.push(Arc::from(items));
    pool.buckets.entry(hash).or_default().push(idx);
    Some(idx)
}

fn intern_anim_list(items: Vec<AnimationSpec>) -> Option<u32> {
    let hash = hash_anim_list(&items);
    if let Ok(read) = anim_store().read() {
        if let Some(bucket) = read.buckets.get(&hash) {
            for &idx in bucket {
                if read
                    .entries
                    .get(idx as usize)
                    .is_some_and(|e| e.as_ref() == items.as_slice())
                {
                    return Some(idx);
                }
            }
        }
    }
    let mut write = anim_store()
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    intern_anim_list_into(&mut write, items, MAX_INTERNED_ANIM_LISTS)
}

/// `Copy` + `const`-constructible list of CSS `animation` declarations stored on styles.
#[derive(Clone, Copy, Debug, Default)]
pub enum AnimationListRef {
    #[default]
    Empty,
    Static(&'static [StaticAnimationSpec]),
    Interned(u32),
}

impl AnimationListRef {
    /// Creates a `const` animation list from a static slice.
    pub const fn static_ref(items: &'static [StaticAnimationSpec]) -> Self {
        if items.is_empty() {
            Self::Empty
        } else {
            Self::Static(items)
        }
    }

    /// Interns a dynamic CSS `animation` list.
    pub fn from_vec(items: Vec<AnimationSpec>) -> Self {
        if items.is_empty() {
            Self::Empty
        } else {
            intern_anim_list(items).map_or(Self::Empty, Self::Interned)
        }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Materializes owned [`AnimationSpec`] items into a temporary `Vec`.
    pub fn to_vec(self) -> Vec<AnimationSpec> {
        match self {
            Self::Empty => Vec::new(),
            Self::Static(items) => items
                .iter()
                .copied()
                .map(StaticAnimationSpec::to_spec)
                .collect(),
            Self::Interned(idx) => {
                let arc = anim_store()
                    .read()
                    .ok()
                    .and_then(|v| v.entries.get(idx as usize).cloned());
                arc.map(|a| a.to_vec()).unwrap_or_default()
            }
        }
    }
}

impl PartialEq for AnimationListRef {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Static(a), Self::Static(b)) => a == b,
            (Self::Interned(a), Self::Interned(b)) if a == b => true,
            _ => self.to_vec() == other.to_vec(),
        }
    }
}

fn directed_t(t: f32, iter_idx: u64, dir: AnimationDirection) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match dir {
        AnimationDirection::Normal => t,
        AnimationDirection::Reverse => 1.0 - t,
        AnimationDirection::Alternate => {
            if iter_idx.is_multiple_of(2) {
                t
            } else {
                1.0 - t
            }
        }
        AnimationDirection::AlternateReverse => {
            if iter_idx.is_multiple_of(2) {
                1.0 - t
            } else {
                t
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_spec(name: &str) -> AnimationSpec {
        AnimationSpec {
            name: name.to_string(),
            duration_ms: 250,
            ..AnimationSpec::default()
        }
    }

    #[test]
    fn anim_pool_deduplicates_and_enforces_cap() {
        let mut pool = AnimPool {
            entries: Vec::new(),
            buckets: HashMap::new(),
        };
        let a = intern_anim_list_into(&mut pool, vec![sample_spec("fade")], 2);
        let b = intern_anim_list_into(&mut pool, vec![sample_spec("fade")], 2);
        assert_eq!(a, Some(0));
        assert_eq!(b, Some(0));
        assert_eq!(pool.entries.len(), 1);

        let c = intern_anim_list_into(&mut pool, vec![sample_spec("slide")], 2);
        let d = intern_anim_list_into(&mut pool, vec![sample_spec("overflow")], 2);
        assert_eq!(c, Some(1));
        assert_eq!(d, None);
        assert_eq!(pool.entries.len(), 2);

        let r1 = AnimationListRef::from_vec(vec![sample_spec("dedup-check")]);
        let r2 = AnimationListRef::from_vec(vec![sample_spec("dedup-check")]);
        assert_eq!(r1, r2);
        assert!(matches!(r1, AnimationListRef::Interned(_)));
        assert_eq!(r1.to_vec().len(), 1);
    }
}
