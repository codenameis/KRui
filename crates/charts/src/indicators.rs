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

/// Computes Simple Moving Average with rolling sum (`O(N)`), returning `NaN` for warm-up indices.
pub fn sma(values: &[f64], period: usize) -> Vec<f64> {
    let n = values.len();
    let mut out = vec![f64::NAN; n];
    if period == 0 || n < period {
        return out;
    }
    let mut sum = 0.0_f64;
    let mut nan_count = 0_usize;
    for &v in values.iter().take(period) {
        if v.is_finite() {
            sum += v;
        } else {
            nan_count += 1;
        }
    }
    if nan_count == 0 {
        out[period - 1] = sum / period as f64;
    }
    for i in period..n {
        let enter = values[i];
        let leave = values[i - period];
        if enter.is_finite() {
            sum += enter;
        } else {
            nan_count += 1;
        }
        if leave.is_finite() {
            sum -= leave;
        } else {
            nan_count = nan_count.saturating_sub(1);
        }
        if nan_count == 0 {
            out[i] = sum / period as f64;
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

/// Computes Bollinger Bands (`middle = SMA(period)`, `upper/lower = middle ± std_mult * stddev`).
pub fn bollinger_bands(values: &[f64], period: usize, std_mult: f64) -> BollingerOutput {
    let n = values.len();
    let middle = sma(values, period);
    let mut upper = vec![f64::NAN; n];
    let mut lower = vec![f64::NAN; n];
    if period == 0 || n < period {
        return BollingerOutput {
            upper,
            middle,
            lower,
        };
    }
    for i in (period - 1)..n {
        let mean = middle[i];
        if !mean.is_finite() {
            continue;
        }
        let start = i + 1 - period;
        let var: f64 = values[start..=i]
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f64>()
            / period as f64;
        let sd = var.max(0.0).sqrt() * std_mult;
        upper[i] = mean + sd;
        lower[i] = mean - sd;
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
    let mut avg_gain = 0.0_f64;
    let mut avg_loss = 0.0_f64;
    for i in 1..=period {
        let diff = values[i] - values[i - 1];
        if !diff.is_finite() {
            return out;
        }
        if diff >= 0.0 {
            avg_gain += diff;
        } else {
            avg_loss -= diff;
        }
    }
    avg_gain /= period as f64;
    avg_loss /= period as f64;
    out[period] = rsi_from_avgs(avg_gain, avg_loss);

    let p_f = period as f64;
    for i in (period + 1)..n {
        let diff = values[i] - values[i - 1];
        if !diff.is_finite() {
            continue;
        }
        let gain = diff.max(0.0);
        let loss = (-diff).max(0.0);
        avg_gain = (avg_gain * (p_f - 1.0) + gain) / p_f;
        avg_loss = (avg_loss * (p_f - 1.0) + loss) / p_f;
        out[i] = rsi_from_avgs(avg_gain, avg_loss);
    }
    out
}

fn rsi_from_avgs(avg_gain: f64, avg_loss: f64) -> f64 {
    if avg_loss <= 1e-12 {
        if avg_gain <= 1e-12 {
            50.0
        } else {
            100.0
        }
    } else {
        let rs = avg_gain / avg_loss;
        100.0 - (100.0 / (1.0 + rs))
    }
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
