//! W3C CSS Easing Functions Level 1 & Level 2 (`ease*`, `cubic-bezier()`, `steps()`, `linear()`).

mod sample;

pub use sample::{lerp_f32, solve_cubic_bezier};
use sample::{normalize_linear_stops, sample_linear_stops, sample_steps};
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

const MAX_INTERNED_LINEAR_CURVES: usize = 4_096;

struct LinearStopPool {
    entries: Vec<Arc<[LinearStop]>>,
    buckets: HashMap<u64, Vec<u32>>,
}

static LINEAR_STOP_REGISTRY: OnceLock<RwLock<LinearStopPool>> = OnceLock::new();

fn linear_registry() -> &'static RwLock<LinearStopPool> {
    LINEAR_STOP_REGISTRY.get_or_init(|| {
        RwLock::new(LinearStopPool {
            entries: Vec::new(),
            buckets: HashMap::new(),
        })
    })
}

#[inline]
fn canon_f32(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

#[inline]
fn canon_f32_bits(v: f32) -> u32 {
    canon_f32(v).to_bits()
}

fn hash_linear_stops(stops: &[LinearStop]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    stops.len().hash(&mut h);
    for st in stops {
        canon_f32_bits(st.t).hash(&mut h);
        canon_f32_bits(st.y).hash(&mut h);
    }
    h.finish()
}

fn stops_bit_eq(a: &[LinearStop], b: &[LinearStop]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            canon_f32_bits(x.t) == canon_f32_bits(y.t) && canon_f32_bits(x.y) == canon_f32_bits(y.y)
        })
}

/// Step-position keyword for CSS `steps(<integer>, <step-position>?)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepPosition {
    /// Step occurs at interval start (`start` / `jump-start`).
    JumpStart,
    /// Step occurs at interval end (`end` / `jump-end`, default).
    JumpEnd,
    /// Neither endpoint steps; `n - 1` jumps (`jump-none`, requires `count >= 2`).
    JumpNone,
    /// Both endpoints step; `n + 1` jumps (`jump-both`).
    JumpBoth,
}

/// Single normalized `(input_progress, output_progress)` stop in a CSS `linear()` curve.
#[derive(Clone, Copy, Debug)]
pub struct LinearStop {
    /// Input progress value (normally `0.0..=1.0`, explicit percentages may lie outside).
    pub t: f32,
    /// Output progress value (arbitrary finite `f32`).
    pub y: f32,
}

impl PartialEq for LinearStop {
    fn eq(&self, other: &Self) -> bool {
        canon_f32_bits(self.t) == canon_f32_bits(other.t)
            && canon_f32_bits(self.y) == canon_f32_bits(other.y)
    }
}
impl Eq for LinearStop {}

/// Copyable reference to CSS `linear(...)` piecewise linear stops.
#[derive(Clone, Copy)]
pub enum LinearCurveRef {
    /// Compile-time static slice reference.
    Static(&'static [LinearStop]),
    /// Runtime-interned stop slice stored in a process-wide registry without leaking.
    Interned(u32),
}

impl LinearCurveRef {
    /// Wraps a compile-time static slice of stops into a `LinearCurveRef`.
    #[inline]
    pub const fn static_stops(stops: &'static [LinearStop]) -> Self {
        Self::Static(stops)
    }

    /// Interns a normalized stop list in the runtime registry (deduplicated by float bit patterns).
    pub fn intern(mut stops: Vec<LinearStop>) -> Self {
        if stops.is_empty() {
            return Self::Static(&[]);
        }
        for st in &mut stops {
            st.t = canon_f32(st.t);
            st.y = canon_f32(st.y);
        }
        let hash = hash_linear_stops(&stops);
        if let Ok(read) = linear_registry().read() {
            if let Some(bucket) = read.buckets.get(&hash) {
                for &idx in bucket {
                    if read
                        .entries
                        .get(idx as usize)
                        .is_some_and(|e| stops_bit_eq(e.as_ref(), &stops))
                    {
                        return Self::Interned(idx);
                    }
                }
            }
        }
        let mut reg = linear_registry().write().unwrap_or_else(|e| e.into_inner());
        if let Some(bucket) = reg.buckets.get(&hash) {
            for &idx in bucket {
                if reg
                    .entries
                    .get(idx as usize)
                    .is_some_and(|e| stops_bit_eq(e.as_ref(), &stops))
                {
                    return Self::Interned(idx);
                }
            }
        }
        if reg.entries.len() >= MAX_INTERNED_LINEAR_CURVES {
            return Self::Static(&[]);
        }
        let Ok(idx) = u32::try_from(reg.entries.len()) else {
            return Self::Static(&[]);
        };
        reg.entries.push(Arc::from(stops));
        reg.buckets.entry(hash).or_default().push(idx);
        Self::Interned(idx)
    }

    /// Passes the resolved stop slice to `f` without heap allocation or nested locking.
    pub fn with_stops<R>(self, f: impl FnOnce(&[LinearStop]) -> R) -> R {
        match self {
            Self::Static(s) => f(s),
            Self::Interned(id) => {
                let arc = linear_registry()
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .entries
                    .get(id as usize)
                    .cloned();
                match arc {
                    Some(slice) => f(&slice),
                    None => f(&[]),
                }
            }
        }
    }
}

impl PartialEq for LinearCurveRef {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Static(a), Self::Static(b)) => stops_bit_eq(a, b),
            (Self::Interned(a), Self::Interned(b)) if a == b => true,
            (Self::Interned(a), Self::Interned(b)) => {
                let reg = linear_registry().read().unwrap_or_else(|e| e.into_inner());
                let sa = reg.entries.get(a as usize).map_or(&[][..], |arc| &arc[..]);
                let sb = reg.entries.get(b as usize).map_or(&[][..], |arc| &arc[..]);
                stops_bit_eq(sa, sb)
            }
            (Self::Static(s), Self::Interned(id)) | (Self::Interned(id), Self::Static(s)) => {
                let reg = linear_registry().read().unwrap_or_else(|e| e.into_inner());
                let sb = reg.entries.get(id as usize).map_or(&[][..], |arc| &arc[..]);
                stops_bit_eq(s, sb)
            }
        }
    }
}
impl Eq for LinearCurveRef {}

impl fmt::Debug for LinearCurveRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.with_stops(|stops| f.debug_tuple("LinearStops").field(&stops).finish())
    }
}

/// W3C CSS easing / timing function (`transition-timing-function`, `animation-timing-function`).
#[derive(Clone, Copy, Debug, Default)]
pub enum TransitionCurve {
    /// CSS `linear` (`(0,0) -> (1,1)`).
    Linear,
    /// CSS `ease` (`0.25, 0.1, 0.25, 1.0`, W3C default).
    #[default]
    Ease,
    /// CSS `ease-in` (`0.42, 0.0, 1.0, 1.0`).
    EaseIn,
    /// CSS `ease-out` (`0.0, 0.0, 0.58, 1.0`).
    EaseOut,
    /// CSS `ease-in-out` (`0.42, 0.0, 0.58, 1.0`).
    EaseInOut,
    /// Arbitrary CSS `cubic-bezier(x1, y1, x2, y2)`.
    CubicBezier { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// Discrete CSS `steps(count, pos)` / `step-start` / `step-end`.
    Steps { count: u16, pos: StepPosition },
    /// W3C CSS Easing L2 piecewise `linear(...)` curve.
    LinearStops(LinearCurveRef),
}

impl PartialEq for TransitionCurve {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Linear, Self::Linear)
            | (Self::Ease, Self::Ease)
            | (Self::EaseIn, Self::EaseIn)
            | (Self::EaseOut, Self::EaseOut)
            | (Self::EaseInOut, Self::EaseInOut) => true,
            (
                Self::CubicBezier {
                    x1: ax1,
                    y1: ay1,
                    x2: ax2,
                    y2: ay2,
                },
                Self::CubicBezier {
                    x1: bx1,
                    y1: by1,
                    x2: bx2,
                    y2: by2,
                },
            ) => {
                canon_f32_bits(ax1) == canon_f32_bits(bx1)
                    && canon_f32_bits(ay1) == canon_f32_bits(by1)
                    && canon_f32_bits(ax2) == canon_f32_bits(bx2)
                    && canon_f32_bits(ay2) == canon_f32_bits(by2)
            }
            (Self::Steps { count: ac, pos: ap }, Self::Steps { count: bc, pos: bp }) => {
                ac == bc && ap == bp
            }
            (Self::LinearStops(a), Self::LinearStops(b)) => a == b,
            _ => false,
        }
    }
}
impl Eq for TransitionCurve {}

impl TransitionCurve {
    /// Writes a deterministic bit-level hash (including float `.to_bits()`) for intern-pool dedup.
    pub fn hash_bits(self, state: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        match self {
            Self::Linear => 0_u8.hash(state),
            Self::Ease => 1_u8.hash(state),
            Self::EaseIn => 2_u8.hash(state),
            Self::EaseOut => 3_u8.hash(state),
            Self::EaseInOut => 4_u8.hash(state),
            Self::CubicBezier { x1, y1, x2, y2 } => {
                5_u8.hash(state);
                canon_f32_bits(x1).hash(state);
                canon_f32_bits(y1).hash(state);
                canon_f32_bits(x2).hash(state);
                canon_f32_bits(y2).hash(state);
            }
            Self::Steps { count, pos } => {
                6_u8.hash(state);
                count.hash(state);
                let p = match pos {
                    StepPosition::JumpStart => 0_u8,
                    StepPosition::JumpEnd => 1_u8,
                    StepPosition::JumpNone => 2_u8,
                    StepPosition::JumpBoth => 3_u8,
                };
                p.hash(state);
            }
            Self::LinearStops(curve_ref) => {
                7_u8.hash(state);
                curve_ref.with_stops(|stops| {
                    stops.len().hash(state);
                    for st in stops {
                        canon_f32_bits(st.t).hash(state);
                        canon_f32_bits(st.y).hash(state);
                    }
                });
            }
        }
    }

    /// Constructs a `TransitionCurve::LinearStops` from compile-time static stops.
    #[inline]
    pub const fn linear_static(stops: &'static [LinearStop]) -> Self {
        Self::LinearStops(LinearCurveRef::static_stops(stops))
    }

    /// Invokes `f` with the stops slice when `self` is `LinearStops`.
    pub fn with_linear_stops<R>(self, f: impl FnOnce(&[LinearStop]) -> R) -> Option<R> {
        match self {
            Self::LinearStops(r) => Some(r.with_stops(f)),
            _ => None,
        }
    }

    /// Parses a standard CSS easing function (`linear`, `ease*`, `cubic-bezier(...)`, `steps(...)`, `linear(...)`).
    pub fn parse_css(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "linear" => Some(Self::Linear),
            "ease" => Some(Self::Ease),
            "ease-in" => Some(Self::EaseIn),
            "ease-out" => Some(Self::EaseOut),
            "ease-in-out" => Some(Self::EaseInOut),
            "step-start" => Some(Self::Steps {
                count: 1,
                pos: StepPosition::JumpStart,
            }),
            "step-end" => Some(Self::Steps {
                count: 1,
                pos: StepPosition::JumpEnd,
            }),
            _ if lower.starts_with("cubic-bezier(") && lower.ends_with(')') => {
                parse_cubic_bezier(&lower["cubic-bezier(".len()..lower.len() - 1])
            }
            _ if lower.starts_with("steps(") && lower.ends_with(')') => {
                parse_steps_fn(&lower["steps(".len()..lower.len() - 1])
            }
            _ if lower.starts_with("linear(") && lower.ends_with(')') => {
                parse_linear_fn(&lower["linear(".len()..lower.len() - 1])
            }
            _ => None,
        }
    }

    /// Samples this easing curve at progress `t` (with default forward `before = false`).
    #[inline]
    pub fn sample(self, t: f32) -> f32 {
        self.sample_with_before(t, false)
    }

    /// Samples this easing curve at progress `t` using W3C `before` flag semantics.
    #[inline]
    pub fn sample_with_before(self, t: f32, before: bool) -> f32 {
        match self {
            Self::Linear => {
                if t.is_nan() || t == f32::NEG_INFINITY {
                    0.0
                } else if t == f32::INFINITY {
                    1.0
                } else {
                    t
                }
            }
            Self::Ease => solve_cubic_bezier(0.25, 0.1, 0.25, 1.0, t),
            Self::EaseIn => solve_cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
            Self::EaseOut => solve_cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
            Self::EaseInOut => solve_cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
            Self::CubicBezier { x1, y1, x2, y2 } => solve_cubic_bezier(x1, y1, x2, y2, t),
            Self::Steps { count, pos } => sample_steps(count, pos, t, before),
            Self::LinearStops(stops) => {
                stops.with_stops(|slice| sample_linear_stops(slice, t, before))
            }
        }
    }
}

fn parse_cubic_bezier(inner: &str) -> Option<TransitionCurve> {
    let nums: Vec<f32> = inner
        .split(',')
        .map(|s| s.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<Vec<_>>>()?;
    if nums.len() != 4 || !(0.0..=1.0).contains(&nums[0]) || !(0.0..=1.0).contains(&nums[2]) {
        return None;
    }
    Some(TransitionCurve::CubicBezier {
        x1: nums[0],
        y1: nums[1],
        x2: nums[2],
        y2: nums[3],
    })
}

fn parse_steps_fn(inner: &str) -> Option<TransitionCurve> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let count = parts[0].parse::<u16>().ok().filter(|&n| n >= 1)?;
    let pos = match parts.get(1).copied() {
        None | Some("end" | "jump-end") => StepPosition::JumpEnd,
        Some("start" | "jump-start") => StepPosition::JumpStart,
        Some("jump-none") if count >= 2 => StepPosition::JumpNone,
        Some("jump-both") => StepPosition::JumpBoth,
        _ => return None,
    };
    Some(TransitionCurve::Steps { count, pos })
}

fn parse_linear_fn(inner: &str) -> Option<TransitionCurve> {
    let mut raw_points: Vec<(f32, Option<f32>)> = Vec::new();
    for seg in inner.split(',') {
        let tokens: Vec<&str> = seg.split_whitespace().collect();
        if tokens.is_empty() || tokens.len() > 3 {
            return None;
        }
        let y = tokens[0].parse::<f32>().ok().filter(|v| v.is_finite())?;
        if tokens.len() == 1 {
            raw_points.push((y, None));
        } else {
            for pct_tok in &tokens[1..] {
                let pct = pct_tok.strip_suffix('%')?.parse::<f32>().ok()?;
                if !pct.is_finite() {
                    return None;
                }
                raw_points.push((y, Some(pct / 100.0)));
            }
        }
    }
    if raw_points.len() < 2 {
        return None;
    }
    let stops = normalize_linear_stops(&mut raw_points);
    Some(TransitionCurve::LinearStops(LinearCurveRef::intern(stops)))
}
