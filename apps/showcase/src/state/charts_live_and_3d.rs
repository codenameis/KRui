//! Live bar-append indicator streaming and 3D Surface / Bar3d / Scatter3d demo generators.

use super::charts_demo_data::next_unit;
use krui::charts::*;

/// Appends one new live OHLCV bar plus synchronized BB(20), SMA(20), EMA(50), and RSI(14) values.
pub fn append_live_ohlc_and_indicators(ds: &mut ChartDataset, seed: &mut u64) {
    let Some((next_t, next_close, mean20, upper20, lower20, rsi_val)) =
        append_next_ohlc_bar(ds, seed)
    else {
        return;
    };
    if let Some(SeriesData::Band(bb)) = ds.series.get_mut(1) {
        bb.append(next_t, upper20, lower20);
    }
    if let Some(SeriesData::Xy(sma_col)) = ds.series.get_mut(2) {
        sma_col.append(next_t, mean20);
    }
    if let Some(SeriesData::Xy(ema_col)) = ds.series.get_mut(3) {
        let prev = ema_col.y.last().copied().unwrap_or(next_close);
        let prev_fin = if prev.is_finite() { prev } else { next_close };
        let alpha = 2.0 / 51.0;
        ema_col.append(next_t, prev_fin + alpha * (next_close - prev_fin));
    }
    if let Some(SeriesData::Xy(rsi_col)) = ds.series.get_mut(4) {
        rsi_col.append(next_t, rsi_val);
    }
    ds.revision = ds.revision.wrapping_add(1);
}

fn append_next_ohlc_bar(
    ds: &mut ChartDataset,
    seed: &mut u64,
) -> Option<(f64, f64, f64, f64, f64, f64)> {
    let (r1, r2, r3) = (next_unit(seed), next_unit(seed), next_unit(seed));
    let Some(SeriesData::Ohlc(ohlc)) = ds.series.first_mut() else {
        return None;
    };
    let last_t = ohlc.time.last().copied().unwrap_or(0.0);
    let last_c = ohlc.close.last().copied().unwrap_or(72_000.0);
    let next_t = last_t + 1.0;
    let delta = (r1 - 0.485) * 560.0 + (next_t * 0.08).sin() * 90.0;
    let open = last_c;
    let close = (open + delta).clamp(12_000.0, 240_000.0);
    let high = open.max(close) + r2 * 280.0 + 40.0;
    let low = (open.min(close) - r3 * 250.0 - 40.0).max(1_000.0);
    let vol = 450.0 + delta.abs() * 7.2 + r2 * 1_900.0;
    ohlc.append(next_t, open, high, low, close, vol);

    let (mean20, upper20, lower20) = tail_bb_stats(&ohlc.close, 20, 2.0);
    let rsi_val = tail_rsi(&ohlc.close, 14);
    Some((next_t, close, mean20, upper20, lower20, rsi_val))
}

fn tail_bb_stats(closes: &[f64], period: usize, mult: f64) -> (f64, f64, f64) {
    let start = closes.len().saturating_sub(period);
    let win = &closes[start..];
    let n = win.len().max(1) as f64;
    let mean = win.iter().sum::<f64>() / n;
    let var = win
        .iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / n;
    let sd = var.sqrt();
    (mean, mean + mult * sd, mean - mult * sd)
}

fn tail_rsi(closes: &[f64], period: usize) -> f64 {
    if closes.len() < period + 1 {
        return 50.0;
    }
    let start = closes.len() - (period + 1);
    let mut gain = 0.0_f64;
    let mut loss = 0.0_f64;
    for w in closes[start..].windows(2) {
        let diff = w[1] - w[0];
        if diff >= 0.0 {
            gain += diff;
        } else {
            loss -= diff;
        }
    }
    let avg_g = gain / period as f64;
    let avg_l = loss / period as f64;
    if avg_l <= 1e-9 {
        100.0
    } else {
        let rs = avg_g / avg_l;
        100.0 - (100.0 / (1.0 + rs))
    }
}

/// Builds one of 3 rich commercial 3D chart demos (`Surface`, `Bar3d`, or `Scatter3d`).
pub fn build_3d_demo_model(
    kind: Chart3dKind,
    color_map: ColorMap3d,
    wireframe: VisibilityMode,
    contours: VisibilityMode,
    floor_projection: VisibilityMode,
) -> (Chart3dSpec, Chart3dDataset) {
    match kind {
        Chart3dKind::Surface => {
            build_surface_3d_demo(color_map, wireframe, contours, floor_projection)
        }
        Chart3dKind::Bar3d => build_bar_3d_demo(color_map, wireframe, contours, floor_projection),
        Chart3dKind::Scatter3d => {
            build_scatter_3d_demo(color_map, wireframe, contours, floor_projection)
        }
    }
}

fn build_surface_3d_demo(
    color_map: ColorMap3d,
    wireframe: VisibilityMode,
    contours: VisibilityMode,
    floor_projection: VisibilityMode,
) -> (Chart3dSpec, Chart3dDataset) {
    let (nx, nz) = (88_usize, 88_usize);
    let mut y_values = Vec::with_capacity(nx * nz);
    for iz in 0..nz {
        let z = (iz as f64 / (nz - 1) as f64) * 2.0 - 1.0;
        for ix in 0..nx {
            let x = (ix as f64 / (nx - 1) as f64) * 2.0 - 1.0;
            let r = (x * x + z * z).sqrt();
            let wave = (r * 6.4).cos() * (-r * 1.15).exp() * 26.0;
            let gauss1 = (-(x - 0.35).powi(2) * 5.0 - (z - 0.25).powi(2) * 5.0).exp() * 22.0;
            let smile = x * x * 15.0 + (1.0 - (z + 1.0) * 0.32) * 14.0;
            y_values.push((20.0 + smile + wave + gauss1).max(5.0));
        }
    }
    let x_labels = (0..nx).map(|i| format!("K{}", 75 + i)).collect();
    let z_labels = (0..nz).map(|i| format!("{}d", 7 + i * 8)).collect();
    let spec = Chart3dSpec {
        title: "Implied Volatility Surface (88×88 Hardware 4×MSAA GPU · Contours)".to_string(),
        kind: Chart3dKind::Surface,
        color_map,
        wireframe,
        contours,
        floor_projection,
        y_domain: None,
        x_title: "Strike %".to_string(),
        y_title: "IV %".to_string(),
        z_title: "Tenor".to_string(),
    };
    let ds = Chart3dDataset::Surface(Surface3dData {
        nx,
        nz,
        x_labels,
        z_labels,
        y_values,
    });
    (spec, ds)
}

fn build_bar_3d_demo(
    color_map: ColorMap3d,
    wireframe: VisibilityMode,
    contours: VisibilityMode,
    floor_projection: VisibilityMode,
) -> (Chart3dSpec, Chart3dDataset) {
    let row_labels = ["APAC", "EMEA", "NA", "LATAM", "MEA"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let col_labels = ["Q1", "Q2", "Q3", "Q4", "Q5"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let values = vec![
        18.4, 24.2, 29.5, 34.1, 37.8, // APAC
        14.8, 17.6, 21.3, 25.0, 28.4, // EMEA
        22.1, 27.4, 31.8, 38.6, 42.5, // NA
        9.2, 11.4, 14.9, 19.2, 22.8, // LATAM
        11.6, 15.1, 18.7, 23.4, 26.9, // MEA
    ];
    let spec = Chart3dSpec {
        title: "Regional 5×5 Revenue Matrix ($M)".to_string(),
        kind: Chart3dKind::Bar3d,
        color_map,
        wireframe,
        contours,
        floor_projection,
        y_domain: None,
        x_title: "Quarter".to_string(),
        y_title: "Revenue".to_string(),
        z_title: "Region".to_string(),
    };
    let ds = Chart3dDataset::Bar3d(Bar3dData {
        rows: 5,
        cols: 5,
        row_labels,
        col_labels,
        values,
    });
    (spec, ds)
}

fn build_scatter_3d_demo(
    color_map: ColorMap3d,
    wireframe: VisibilityMode,
    contours: VisibilityMode,
    floor_projection: VisibilityMode,
) -> (Chart3dSpec, Chart3dDataset) {
    let count = 200_usize;
    let mut xs = Vec::with_capacity(count);
    let mut ys = Vec::with_capacity(count);
    let mut zs = Vec::with_capacity(count);
    let mut labels = Vec::with_capacity(count);
    let mut seed: u64 = 0xCAFE_BABE_1234_5678;
    let centers = [
        (-0.34, 30.0, -0.30),
        (0.32, 78.0, 0.28),
        (-0.18, 64.0, 0.26),
        (0.24, 42.0, -0.22),
    ];
    for i in 0..count {
        let (cx, cy, cz) = centers[i % centers.len()];
        let dx = (next_unit(&mut seed) + next_unit(&mut seed) - 1.0) * 0.28;
        let dy = (next_unit(&mut seed) + next_unit(&mut seed) - 1.0) * 18.0;
        let dz = (next_unit(&mut seed) + next_unit(&mut seed) - 1.0) * 0.28;
        xs.push(cx + dx);
        ys.push((cy + dy).clamp(6.0, 99.0));
        zs.push(cz + dz);
        labels.push(format!("Cluster {} #{}", (i % 4) + 1, i + 1));
    }
    let spec = Chart3dSpec {
        title: "4-Cluster Glossy Telemetry Cloud (200 Pts)".to_string(),
        kind: Chart3dKind::Scatter3d,
        color_map,
        wireframe,
        contours,
        floor_projection,
        y_domain: None,
        x_title: "Throughput".to_string(),
        y_title: "Score".to_string(),
        z_title: "Latency".to_string(),
    };
    let ds = Chart3dDataset::Scatter3d(Scatter3dData { xs, ys, zs, labels });
    (spec, ds)
}

/// Constructs initial showcase controllers (`Stock`, `Style`, `Donut`, `Radar`, `Pivot`, `3D`).
pub(super) fn build_init_charts() -> (
    ChartController,
    ChartController,
    ChartController,
    ChartController,
    PivotChartController,
    Chart3dController,
) {
    use super::charts_demo_data::{
        build_bi_pivot_table, build_donut_and_radar_models, build_stock_model,
        build_style_showcase_model, generate_stock_ohlc,
    };
    let stock_theme = ChartTheme::trading_dark_kr();
    let ohlc = generate_stock_ohlc(50_000);
    let (stock_spec, stock_data) = build_stock_model(
        ohlc,
        CandleKind::Solid,
        Some(MarketPivotMethod::Classic),
        &stock_theme,
    );
    let stock = ChartController::new(stock_spec, stock_data, stock_theme);
    let max = stock.viewport.with_untracked(|vp| vp.full_x_domain.max);
    stock.set_x_domain(Domain::normalized((max - 160.0).max(0.0), max));

    let style_theme = ChartTheme::light();
    let (st_spec, st_data) = build_style_showcase_model(
        CurveKind::Linear,
        MarkerVisibility::Auto { min_gap_px: 20.0 },
        TooltipMode::Both,
        0.0,
        &style_theme,
    );
    let style_chart = ChartController::new(st_spec, st_data, style_theme);
    let ((pie_sp, pie_ds), (rad_sp, rad_ds)) = build_donut_and_radar_models();
    let donut_chart = ChartController::new(pie_sp, pie_ds, style_theme);
    let radar_chart = ChartController::new(rad_sp, rad_ds, style_theme);

    let pivot_spec = PivotSpec {
        row_dims: vec!["Region".to_string(), "Quarter".to_string()],
        col_dim: Some("Category".to_string()),
        value_field: "Revenue".to_string(),
        agg: AggFn::Sum,
        view: PivotChartView::GroupedBar,
        ..PivotSpec::default()
    };
    let pivot = PivotChartController::new(build_bi_pivot_table(), pivot_spec, ChartTheme::light());
    let (sp3, ds3) = build_3d_demo_model(
        Chart3dKind::Surface,
        ColorMap3d::SciChart,
        VisibilityMode::Hidden,
        VisibilityMode::Visible,
        VisibilityMode::Visible,
    );
    let chart3d = Chart3dController::new(sp3, ds3, stock_theme);
    (stock, style_chart, donut_chart, radar_chart, pivot, chart3d)
}
