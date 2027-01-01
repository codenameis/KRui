//! Axis domains, linear/log/percent coordinate projections, and clean 1-2-5 tick formatting.

use crate::ids::ScaleKind;

/// Closed numeric interval `[min, max]` along an axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Domain {
    min: f64,
    max: f64,
}

impl Default for Domain {
    fn default() -> Self {
        Self { min: 0.0, max: 1.0 }
    }
}

impl Domain {
    /// Lower bound.
    #[inline]
    pub const fn min(self) -> f64 {
        self.min
    }

    /// Upper bound.
    #[inline]
    pub const fn max(self) -> f64 {
        self.max
    }

    /// Constructs a domain ensuring finite, non-degenerate bounds (`max > min`).
    pub fn normalized(min: f64, max: f64) -> Self {
        if !min.is_finite() || !max.is_finite() {
            return Self::default();
        }
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        if (hi - lo).abs() <= 1e-12 {
            let pad = lo.abs().max(1.0) * 0.05;
            let nlo = lo - pad;
            let nhi = hi + pad;
            Self {
                min: if nlo.is_finite() { nlo } else { f64::MIN },
                max: if nhi.is_finite() { nhi } else { f64::MAX },
            }
        } else {
            Self { min: lo, max: hi }
        }
    }

    /// Domain width `max - min` (saturates to `f64::MAX` on extreme finite bounds).
    pub fn span(self) -> f64 {
        let diff = self.max - self.min;
        if diff.is_finite() {
            diff.max(1e-12)
        } else {
            f64::MAX
        }
    }

    /// Adds symmetrical fractional padding (`pad_frac = 0.06` adds 6% top and bottom).
    pub fn padded(self, pad_frac: f64) -> Self {
        if !pad_frac.is_finite() {
            return self;
        }
        let pad = self.span() * pad_frac.max(0.0);
        let lo = self.min - pad;
        let hi = self.max + pad;
        if lo.is_finite() && hi.is_finite() {
            Self { min: lo, max: hi }
        } else {
            self
        }
    }
}

/// Output pixel span `[start, end]` inside the chart plot rect.
/// Note: Y axes pass `(bottom, top)` so larger values project upward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelRange {
    /// Pixel coordinate mapped to `domain.min`.
    pub start: f32,
    /// Pixel coordinate mapped to `domain.max`.
    pub end: f32,
}

impl PixelRange {
    /// Signed pixel span `end - start`.
    pub fn span(self) -> f32 {
        self.end - self.start
    }
}

/// Closed axis scale projection supporting Linear, Log10, and Anchor-Percent modes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    /// Linear mapping across `domain`.
    Linear(Domain),
    /// Logarithmic base-10 mapping (values clamped `>= 1e-9`).
    Log(Domain),
    /// Percentage return mapping relative to `anchor` (`(v / anchor - 1.0) * 100.0`).
    Percent {
        /// Domain expressed in percent units.
        domain: Domain,
        /// Non-zero anchor value representing `0%`.
        anchor: f64,
    },
}

impl Scale {
    /// Constructs a [`Scale`] from `kind` and `domain` (using `domain.min` fallback if percent anchor = 1.0).
    pub fn from_kind(kind: ScaleKind, domain: Domain, anchor: f64) -> Self {
        let norm = Domain::normalized(domain.min, domain.max);
        match kind {
            ScaleKind::Linear => Self::Linear(norm),
            ScaleKind::Log => Self::Log(Domain::normalized(norm.min.max(1e-6), norm.max.max(1e-5))),
            ScaleKind::Percent => Self::Percent {
                domain: norm,
                anchor: if anchor.abs() > 1e-12 && anchor.is_finite() {
                    anchor
                } else {
                    1.0
                },
            },
        }
    }

    /// Projects a domain/raw value to a logical pixel position inside `range`.
    pub fn to_px(self, raw_value: f64, range: PixelRange) -> f32 {
        if !raw_value.is_finite() {
            return f32::NAN;
        }
        let t = match self {
            Self::Linear(d) => {
                let diff = d.max - d.min;
                if diff.is_finite() {
                    (raw_value - d.min) / diff.max(1e-12)
                } else {
                    (raw_value * 0.5 - d.min * 0.5) / (d.max * 0.5 - d.min * 0.5).max(1e-12)
                }
            }
            Self::Log(d) => {
                let min_pos = d.min.max(1e-9);
                let lo = min_pos.log10();
                let hi = d.max.max(min_pos * 1.000_001).log10();
                let v = raw_value.max(1e-9).log10();
                (v - lo) / (hi - lo).max(1e-9)
            }
            Self::Percent { domain, anchor } => {
                if !anchor.is_finite() || anchor.abs() <= 1e-12 {
                    return f32::NAN;
                }
                let pct = (raw_value / anchor - 1.0) * 100.0;
                (pct - domain.min) / domain.span()
            }
        };
        range.start + (t as f32) * range.span()
    }

    /// Inverts a logical pixel coordinate back into a data-space value.
    pub fn from_px(self, px: f32, range: PixelRange) -> f64 {
        if !px.is_finite() {
            return f64::NAN;
        }
        let span_px = range.span();
        let t = if span_px.abs() <= 1e-5 {
            0.0
        } else {
            ((px - range.start) / span_px) as f64
        };
        match self {
            Self::Linear(d) => d.min + t * d.span(),
            Self::Log(d) => {
                let min_pos = d.min.max(1e-9);
                let lo = min_pos.log10();
                let hi = d.max.max(min_pos * 1.000_001).log10();
                10.0_f64.powf(lo + t * (hi - lo))
            }
            Self::Percent { domain, anchor } => {
                if !anchor.is_finite() || anchor.abs() <= 1e-12 {
                    return f64::NAN;
                }
                let pct = domain.min + t * domain.span();
                anchor * (1.0 + pct / 100.0)
            }
        }
    }

    /// Underlying numeric display domain.
    pub const fn domain(self) -> Domain {
        match self {
            Self::Linear(d) | Self::Log(d) => d,
            Self::Percent { domain, .. } => domain,
        }
    }
}

/// Computes clean Heckbert/Wilkinson `1-2-5` tick step for `[domain.min, domain.max]`.
pub fn nice_tick_step(domain: Domain, max_ticks: usize) -> f64 {
    let ticks = max_ticks.max(2) as f64;
    let rough = domain.span() / (ticks - 1.0);
    if !rough.is_finite() || rough <= 0.0 {
        return 1.0;
    }
    let exp = rough.log10().floor();
    let mag = 10.0_f64.powf(exp);
    let norm = rough / mag;
    let nice_mult = if norm <= 1.2 {
        1.0
    } else if norm <= 2.4 {
        2.0
    } else if norm <= 3.5 {
        2.5
    } else if norm <= 5.5 {
        5.0
    } else {
        10.0
    };
    (nice_mult * mag).max(1e-12)
}

/// Generates nicely rounded axis tick positions within `domain`.
pub fn generate_ticks(domain: Domain, kind: ScaleKind, max_ticks: usize) -> Vec<f64> {
    let norm = Domain::normalized(domain.min, domain.max);
    if kind == ScaleKind::Log {
        let mut out = Vec::new();
        let lo_exp = norm.min.max(1e-6).log10().floor() as i32;
        let hi_exp = norm.max.max(1e-5).log10().ceil() as i32;
        for e in lo_exp..=hi_exp.min(lo_exp.saturating_add(12)) {
            let v = 10.0_f64.powi(e);
            if v >= norm.min * 0.99 && v <= norm.max * 1.01 {
                out.push(v);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    let step = nice_tick_step(norm, max_ticks);
    let mut out = Vec::new();
    if step.is_finite() && step > 0.0 {
        let raw_start = (norm.min / step).ceil();
        let raw_end = (norm.max / step).floor();
        if raw_start.is_finite()
            && raw_end.is_finite()
            && raw_start.abs() <= 4.0e15
            && raw_end.abs() <= 4.0e15
        {
            let start_idx = raw_start as i64;
            let end_idx = raw_end as i64;
            for idx in start_idx..=end_idx.min(start_idx.saturating_add(24)) {
                let v = (idx as f64) * step;
                if v.abs() < step * 1e-6 {
                    out.push(0.0);
                } else {
                    out.push(v);
                }
            }
        }
    }
    if out.is_empty() {
        out.push(norm.min);
        out.push(norm.max);
    }
    out
}

/// Formats a numeric tick value cleanly for axis/crosshair labels.
pub fn format_tick_value(val: f64, step: f64, kind: ScaleKind) -> String {
    format_tick_value_with_suffix(val, step, kind, "")
}

pub(crate) fn format_tick_value_with_suffix(
    val: f64,
    step: f64,
    kind: ScaleKind,
    custom_suffix: &str,
) -> String {
    if !val.is_finite() {
        return "—".to_string();
    }
    let abs = val.abs();
    let suffix = if !custom_suffix.is_empty() {
        custom_suffix
    } else if kind == ScaleKind::Percent {
        "%"
    } else {
        ""
    };
    if abs >= 1_000_000_000.0 && step >= 10_000_000.0 {
        return format!("{:.2}B{suffix}", val / 1_000_000_000.0);
    }
    if abs >= 1_000_000.0 && step >= 10_000.0 {
        return format!("{:.2}M{suffix}", val / 1_000_000.0);
    }
    if abs >= 10_000.0 && step >= 100.0 {
        return format!("{:.1}K{suffix}", val / 1_000.0);
    }
    let decimals = if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else {
        3
    };
    let clean = if val.abs() < 1e-9 { 0.0 } else { val };
    format!("{clean:.decimals$}{suffix}")
}
