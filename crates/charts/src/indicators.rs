//! Pure-Rust slice technical analysis indicators (`SMA`, `EMA`, `Bollinger`, `RSI`, `MACD`).

/// Bollinger Bands three-channel output (`NaN` for initial `< period - 1` warm-up elements).
#[derive(Clone, Debug, PartialEq)]
pub struct BollingerOutput {
    /// Upper band (`middle + std_mult * stddev`).
    pub upper: Vec<f64>,
    /// Middle SMA baseline.
    pub middle: Vec<f64>,
    /// Lower band (`middle - std_mult * stddev`).
    pub lower: Vec<f64>,
}

/// MACD oscillator three-channel output (`NaN` where slow EMA or signal EMA is warming up).
#[derive(Clone, Debug, PartialEq)]
pub struct MacdOutput {
    /// MACD line (`ema_fast - ema_slow`).
    pub macd: Vec<f64>,
    /// Exponential signal line over `macd`.
    pub signal: Vec<f64>,
    /// MACD histogram (`macd - signal`).
    pub histogram: Vec<f64>,
}

/// Computes Simple Moving Average using a subtraction-free two-stack sliding queue (`O(N)`).
pub fn sma(values: &[f64], period: usize) -> Vec<f64> {
    let n = values.len();
    let mut out = vec![f64::NAN; n];
    if period == 0 || n < period {
        return out;
    }
    let mut front: Vec<(f64, usize)> = Vec::with_capacity(period);
    let mut back: Vec<(f64, usize)> = Vec::with_capacity(period);
    let (mut back_sum, mut back_nan) = (0.0_f64, 0_usize);
    let push_back = |v: f64, b: &mut Vec<(f64, usize)>, sum: &mut f64, nans: &mut usize| {
        if v.is_finite() {
            *sum += v;
            b.push((v, 0));
        } else {
            *nans += 1;
            b.push((0.0, 1));
        }
    };
    let transfer =
        |f: &mut Vec<(f64, usize)>, b: &mut Vec<(f64, usize)>, sum: &mut f64, nans: &mut usize| {
            let (mut rs, mut rn) = (0.0_f64, 0_usize);
            while let Some((v, is_nan)) = b.pop() {
                rs += v;
                rn += is_nan;
                f.push((rs, rn));
            }
            *sum = 0.0;
            *nans = 0;
        };
    for &v in values.iter().take(period) {
        push_back(v, &mut back, &mut back_sum, &mut back_nan);
    }
    if back_nan == 0 {
        out[period - 1] = back_sum / period as f64;
    }
    for i in period..n {
        if front.is_empty() {
            transfer(&mut front, &mut back, &mut back_sum, &mut back_nan);
        }
        let _ = front.pop();
        push_back(values[i], &mut back, &mut back_sum, &mut back_nan);
        let (fs, fnan) = front.last().copied().unwrap_or((0.0, 0));
        if fnan + back_nan == 0 {
            out[i] = (fs + back_sum) / period as f64;
        }
    }
    out
}

/// Computes Exponential Moving Average seeded by initial SMA (`O(N)`).
pub fn ema(values: &[f64], period: usize) -> Vec<f64> {
    let n = values.len();
    let mut out = vec![f64::NAN; n];
    if period == 0 || n < period {
        return out;
    }
    let Some(seed_idx) = find_first_finite_window(values, period) else {
        return out;
    };
    let start = seed_idx + 1 - period;
    let seed_sum: f64 = values[start..=seed_idx].iter().copied().sum();
    let mut prev = seed_sum / period as f64;
    out[seed_idx] = prev;
    let alpha = 2.0 / (period as f64 + 1.0);
    for i in (seed_idx + 1)..n {
        let v = values[i];
        if v.is_finite() {
            prev = (v - prev) * alpha + prev;
            out[i] = prev;
        }
    }
    out
}

fn find_first_finite_window(values: &[f64], period: usize) -> Option<usize> {
    let mut run = 0_usize;
    for (i, &v) in values.iter().enumerate() {
        if v.is_finite() {
            run += 1;
            if run >= period {
                return Some(i);
            }
        } else {
            run = 0;
        }
    }
    None
}

#[derive(Clone, Copy)]
struct WelfordStats {
    count: usize,
    mean: f64,
    m2: f64,
    has_non_finite: bool,
}

impl WelfordStats {
    const EMPTY: Self = Self {
        count: 0,
        mean: 0.0,
        m2: 0.0,
        has_non_finite: false,
    };

    fn single(x: f64) -> Self {
        if x.is_finite() {
            Self {
                count: 1,
                mean: x,
                m2: 0.0,
                has_non_finite: false,
            }
        } else {
            Self {
                count: 1,
                mean: 0.0,
                m2: 0.0,
                has_non_finite: true,
            }
        }
    }

    fn merge(a: Self, b: Self) -> Self {
        if a.count == 0 {
            return b;
        }
        if b.count == 0 {
            return a;
        }
        if a.has_non_finite || b.has_non_finite {
            return Self {
                count: a.count + b.count,
                mean: 0.0,
                m2: 0.0,
                has_non_finite: true,
            };
        }
        let n = a.count + b.count;
        let delta = b.mean - a.mean;
        let na = a.count as f64;
        let nb = b.count as f64;
        let nf = n as f64;
        let mean = if delta.is_finite() {
            a.mean + delta * (nb / nf)
        } else {
            a.mean * (na / nf) + b.mean * (nb / nf)
        };
        let m2 = a.m2 + b.m2 + delta * delta * (na * nb / nf);
        Self {
            count: n,
            mean,
            m2,
            has_non_finite: false,
        }
    }
}

/// Computes Bollinger Bands (`middle = window mean`, `upper/lower = middle ± std_mult * stddev`)
/// in `O(N)` via a two-stack queue using Chan's parallel variance merge.
pub fn bollinger_bands(values: &[f64], period: usize, std_mult: f64) -> BollingerOutput {
    let n = values.len();
    let mut middle = vec![f64::NAN; n];
    let mut upper = vec![f64::NAN; n];
    let mut lower = vec![f64::NAN; n];
    if period == 0 || n < period || !std_mult.is_finite() || std_mult < 0.0 {
        return BollingerOutput {
            upper,
            middle,
            lower,
        };
    }
    let mut in_stack: Vec<(WelfordStats, WelfordStats)> = Vec::with_capacity(period);
    let mut out_stack: Vec<(WelfordStats, WelfordStats)> = Vec::with_capacity(period);
    let mut in_agg = WelfordStats::EMPTY;
    for (i, &v) in values.iter().enumerate() {
        let item = WelfordStats::single(v);
        in_agg = WelfordStats::merge(in_agg, item);
        in_stack.push((item, in_agg));
        if in_stack.len() + out_stack.len() > period {
            if out_stack.is_empty() {
                let mut agg = WelfordStats::EMPTY;
                while let Some((val, _)) = in_stack.pop() {
                    agg = WelfordStats::merge(val, agg);
                    out_stack.push((val, agg));
                }
                in_agg = WelfordStats::EMPTY;
            }
            let _ = out_stack.pop();
        }
        if i + 1 >= period {
            let out_agg = out_stack.last().map_or(WelfordStats::EMPTY, |&(_, a)| a);
            let win = WelfordStats::merge(out_agg, in_agg);
            if !win.has_non_finite && win.count == period {
                let var = (win.m2 / period as f64).max(0.0);
                let sd = if std_mult == 0.0 {
                    0.0
                } else {
                    var.sqrt() * std_mult
                };
                middle[i] = win.mean;
                upper[i] = win.mean + sd;
                lower[i] = win.mean - sd;
            }
        }
    }
    BollingerOutput {
        upper,
        middle,
        lower,
    }
}

/// Computes Wilder's Relative Strength Index (`0.0..=100.0`).
pub fn rsi(values: &[f64], period: usize) -> Vec<f64> {
    let n = values.len();
    let mut out = vec![f64::NAN; n];
    if period == 0 || n <= period {
        return out;
    }
    let Some(first_finite) = values.iter().position(|v| v.is_finite()) else {
        return out;
    };
    let mut prev_finite = values[first_finite];
    let mut avg_gain = 0.0_f64;
    let mut avg_loss = 0.0_f64;
    let mut seed_count = 0_usize;
    let p_f = period as f64;
    for (i, &v) in values.iter().enumerate().skip(first_finite + 1) {
        if !v.is_finite() {
            continue;
        }
        let diff = v - prev_finite;
        prev_finite = v;
        if !diff.is_finite() {
            continue;
        }
        let gain = diff.max(0.0);
        let loss = (-diff).max(0.0);
        if seed_count < period {
            avg_gain += gain;
            avg_loss += loss;
            seed_count += 1;
            if seed_count == period {
                avg_gain /= p_f;
                avg_loss /= p_f;
                out[i] = rsi_from_avgs(avg_gain, avg_loss);
            }
        } else {
            avg_gain = (avg_gain * (p_f - 1.0) + gain) / p_f;
            avg_loss = (avg_loss * (p_f - 1.0) + loss) / p_f;
            out[i] = rsi_from_avgs(avg_gain, avg_loss);
        }
    }
    out
}

fn rsi_from_avgs(avg_gain: f64, avg_loss: f64) -> f64 {
    let scale = avg_gain.max(avg_loss);
    if scale == 0.0 || !scale.is_finite() {
        return 50.0;
    }
    if avg_loss <= scale * 1e-15 {
        return 100.0;
    }
    if avg_gain <= scale * 1e-15 {
        return 0.0;
    }
    let rs = avg_gain / avg_loss;
    100.0 - (100.0 / (1.0 + rs))
}

/// Computes Moving Average Convergence Divergence (`fast=12, slow=26, signal=9` standard).
pub fn macd(values: &[f64], fast: usize, slow: usize, signal_period: usize) -> MacdOutput {
    let n = values.len();
    let ema_fast = ema(values, fast);
    let ema_slow = ema(values, slow);
    let mut macd_line = vec![f64::NAN; n];
    for i in 0..n {
        if ema_fast[i].is_finite() && ema_slow[i].is_finite() {
            macd_line[i] = ema_fast[i] - ema_slow[i];
        }
    }
    let signal = ema(&macd_line, signal_period);
    let mut histogram = vec![f64::NAN; n];
    for i in 0..n {
        if macd_line[i].is_finite() && signal[i].is_finite() {
            histogram[i] = macd_line[i] - signal[i];
        }
    }
    MacdOutput {
        macd: macd_line,
        signal,
        histogram,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bollinger_bands_centered_variance_avoids_cancellation() {
        let bb = bollinger_bands(&[1e9 + 1.0, 1e9 + 2.0, 1e9 + 3.0], 3, 2.0);
        let expected_sd = (2.0_f64 / 3.0).sqrt() * 2.0;
        assert!((bb.middle[2] - (1e9 + 2.0)).abs() < 1e-6);
        assert!((bb.upper[2] - bb.middle[2] - expected_sd).abs() < 1e-6);
        assert!((bb.middle[2] - bb.lower[2] - expected_sd).abs() < 1e-6);
    }

    #[test]
    fn rsi_skips_mid_series_nan_without_aborting_seed_or_losing_prev_finite() {
        let vals = [10.0, 11.0, f64::NAN, 12.0, 13.0, 12.0];
        let out = rsi(&vals, 3);
        assert!(out[2].is_nan());
        assert!(out[4].is_finite());
        assert!((out[4] - 100.0).abs() < 1e-9);
        assert!(out[5].is_finite());
        assert!(out[5] < 100.0 && out[5] > 0.0);
    }
}
