//! Financial market pivots (`Classic`, `Fibonacci`, `Camarilla`, `Woodie`), swing pivots, and anchor return.

use crate::data::OhlcColumns;
use crate::ids::{AxisId, LineDash, MarkerShape, PaneId};
use crate::style::{EventMarker, ReferenceLine};
use crate::theme::ChartTheme;

/// Classic floor-trader & quantitative pivot-point formulas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarketPivotMethod {
    /// Standard Floor-Trader Pivot (`(H + L + C) / 3`).
    #[default]
    Classic,
    /// Fibonacci retracement/extension pivot ratios (`0.382`, `0.618`, `1.000`).
    Fibonacci,
    /// Camarilla intraday mean-reversion levels around prior close.
    Camarilla,
    /// Woodie open-weighted pivot (`(H + L + 2 * O) / 4`).
    Woodie,
}

/// Computed support & resistance ladder (`S3..R3`) around pivot `PP`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarketPivotLevels {
    /// Central pivot point.
    pub pp: f64,
    /// First resistance level.
    pub r1: f64,
    /// Second resistance level.
    pub r2: f64,
    /// Third resistance level.
    pub r3: f64,
    /// First support level.
    pub s1: f64,
    /// Second support level.
    pub s2: f64,
    /// Third support level.
    pub s3: f64,
}

/// Computes `(PP, R1..R3, S1..S3)` from reference session `(high, low, close, open)`.
pub fn compute_market_pivots(
    high: f64,
    low: f64,
    close: f64,
    open: f64,
    method: MarketPivotMethod,
) -> MarketPivotLevels {
    let range = high - low;
    match method {
        MarketPivotMethod::Classic => {
            let pp = (high + low + close) / 3.0;
            MarketPivotLevels {
                pp,
                r1: 2.0 * pp - low,
                s1: 2.0 * pp - high,
                r2: pp + range,
                s2: pp - range,
                r3: high + 2.0 * (pp - low),
                s3: low - 2.0 * (high - pp),
            }
        }
        MarketPivotMethod::Fibonacci => {
            let pp = (high + low + close) / 3.0;
            MarketPivotLevels {
                pp,
                r1: pp + 0.382 * range,
                r2: pp + 0.618 * range,
                r3: pp + 1.000 * range,
                s1: pp - 0.382 * range,
                s2: pp - 0.618 * range,
                s3: pp - 1.000 * range,
            }
        }
        MarketPivotMethod::Camarilla => {
            let pp = (high + low + close) / 3.0;
            MarketPivotLevels {
                pp,
                r1: close + range * (1.1 / 12.0),
                r2: close + range * (1.1 / 6.0),
                r3: close + range * (1.1 / 4.0),
                s1: close - range * (1.1 / 12.0),
                s2: close - range * (1.1 / 6.0),
                s3: close - range * (1.1 / 4.0),
            }
        }
        MarketPivotMethod::Woodie => {
            let pp = (high + low + 2.0 * open) / 4.0;
            MarketPivotLevels {
                pp,
                r1: 2.0 * pp - low,
                s1: 2.0 * pp - high,
                r2: pp + range,
                s2: pp - range,
                r3: high + 2.0 * (pp - low),
                s3: low - 2.0 * (high - pp),
            }
        }
    }
}

/// Converts computed [`MarketPivotLevels`] into dashed [`ReferenceLine`] overlays ready for [`crate::ChartSpec`].
pub fn market_pivots_to_references(
    levels: MarketPivotLevels,
    pane: PaneId,
    y_axis: AxisId,
    theme: &ChartTheme,
) -> Vec<ReferenceLine> {
    let entries = [
        (
            "R3",
            levels.r3,
            theme.financial.resistance,
            LineDash::Dotted,
        ),
        (
            "R2",
            levels.r2,
            theme.financial.resistance,
            LineDash::Dashed,
        ),
        (
            "R1",
            levels.r1,
            theme.financial.resistance,
            LineDash::Dashed,
        ),
        ("PP", levels.pp, theme.financial.pivot, LineDash::Solid),
        ("S1", levels.s1, theme.financial.support, LineDash::Dashed),
        ("S2", levels.s2, theme.financial.support, LineDash::Dashed),
        ("S3", levels.s3, theme.financial.support, LineDash::Dotted),
    ];
    entries
        .into_iter()
        .map(|(tag, val, col, dash)| ReferenceLine {
            pane,
            y_axis,
            value: val,
            label: format!("{tag} {val:.1}"),
            color: col,
            width: if tag == "PP" { 1.4 } else { 1.0 },
            dash,
        })
        .collect()
}

/// Local structural peak or trough direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwingKind {
    /// Local swing high (`high[i]` strictly dominates neighbors).
    High,
    /// Local swing low (`low[i]` strictly dominates neighbors).
    Low,
}

/// Detected fractal swing pivot on an [`OhlcColumns`] series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingPivot {
    /// Raw OHLC index.
    pub index: usize,
    /// Bar X timestamp / index.
    pub x: f64,
    /// Extremum price (`high[index]` for `High`, `low[index]` for `Low`).
    pub y: f64,
    /// Peak vs trough direction.
    pub kind: SwingKind,
}

/// Detects swing highs and swing lows requiring strictly higher highs / lower lows across `[i-left..=i+right]`.
pub fn detect_swing_pivots(
    ohlc: &OhlcColumns,
    left_bars: usize,
    right_bars: usize,
) -> Vec<SwingPivot> {
    let n = ohlc.len();
    let mut out = Vec::new();
    if left_bars == 0 || right_bars == 0 || n <= left_bars.saturating_add(right_bars) {
        return out;
    }
    for i in left_bars..(n - right_bars) {
        let h_i = ohlc.high()[i];
        let l_i = ohlc.low()[i];
        if !(h_i.is_finite() && l_i.is_finite() && ohlc.time()[i].is_finite()) {
            continue;
        }
        let is_high = ((i - left_bars)..i).all(|k| ohlc.high()[k] < h_i)
            && ((i + 1)..=(i + right_bars)).all(|k| ohlc.high()[k] <= h_i);
        if is_high {
            out.push(SwingPivot {
                index: i,
                x: ohlc.time()[i],
                y: h_i,
                kind: SwingKind::High,
            });
        }
        let is_low = ((i - left_bars)..i).all(|k| ohlc.low()[k] > l_i)
            && ((i + 1)..=(i + right_bars)).all(|k| ohlc.low()[k] >= l_i);
        if is_low {
            out.push(SwingPivot {
                index: i,
                x: ohlc.time()[i],
                y: l_i,
                kind: SwingKind::Low,
            });
        }
    }
    out
}

/// Converts detected [`SwingPivot`] markers into [`EventMarker`] annotations.
pub fn swing_pivots_to_events(
    swings: &[SwingPivot],
    pane: PaneId,
    y_axis: AxisId,
    theme: &ChartTheme,
) -> Vec<EventMarker> {
    swings
        .iter()
        .map(|sw| match sw.kind {
            SwingKind::High => EventMarker {
                pane,
                y_axis,
                x: sw.x,
                y: sw.y,
                label: "H".to_string(),
                shape: MarkerShape::TriangleDown,
                color: theme.financial.bearish,
            },
            SwingKind::Low => EventMarker {
                pane,
                y_axis,
                x: sw.x,
                y: sw.y,
                label: "L".to_string(),
                shape: MarkerShape::TriangleUp,
                color: theme.financial.bullish,
            },
        })
        .collect()
}

/// Normalizes `values` into cumulative percentage return (`((v / anchor) - 1.0) * 100.0`) from `anchor_idx`.
pub fn normalize_anchor_return(values: &[f64], anchor_idx: usize) -> Vec<f64> {
    let Some(&anchor) = values.get(anchor_idx) else {
        return vec![f64::NAN; values.len()];
    };
    if !anchor.is_finite() || anchor.abs() <= 1e-12 {
        return vec![f64::NAN; values.len()];
    }
    values
        .iter()
        .map(|&v| {
            if v.is_finite() {
                (v / anchor - 1.0) * 100.0
            } else {
                f64::NAN
            }
        })
        .collect()
}
