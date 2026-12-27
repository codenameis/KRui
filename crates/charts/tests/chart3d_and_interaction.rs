#![forbid(unsafe_code)]

use krui_charts::{
    AxisId, Bar3dData, Camera3d, Chart3dController, Chart3dDataset, Chart3dKind, Chart3dSpec,
    ChartController, ChartDataset, ChartPaneSpec, ChartSpec, ChartTheme, ColorMap3d, OhlcColumns,
    PaneId, PieSlice, PieStyle, PointMarker, RadarData, RadarStyle, Scatter3dData, SeriesData,
    SeriesSpec, SeriesStyle, StrokeColor, Surface3dData, VisibilityMode, YAxisSpec,
};
use krui_ui_types::{CanvasCommand, ImageSource, PointerEvent, Size};
use std::f32::consts::FRAC_PI_2;

fn has_non_transparent_image(cmds: &[CanvasCommand]) -> bool {
    cmds.iter().any(|cmd| match cmd {
        CanvasCommand::DrawImage {
            source: ImageSource::Decoded(img),
            ..
        } => img.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
        _ => false,
    })
}

#[test]
fn zbuffered_3d_surface_emits_opaque_image_and_picks_crosshairs() {
    let surf = Chart3dDataset::Surface(Surface3dData::new(
        8,
        8,
        (0..8).map(|i| format!("X{i}")).collect(),
        (0..8).map(|i| format!("Z{i}")).collect(),
        (0..64)
            .map(|i| 20.0 + ((i as f64) * 0.4).sin() * 14.0 + (i as f64) * 0.5)
            .collect(),
    ));
    let ctrl = Chart3dController::new(Chart3dSpec::default(), surf, ChartTheme::trading_dark_kr());
    let stage = Size::new(720.0, 440.0);
    let data_ctx = ctrl.render_data_for_test(stage);
    assert!(
        has_non_transparent_image(data_ctx.commands()),
        "Surface3d must emit Z-buffered DrawImage"
    );

    ctrl.on_pointer_move.call(PointerEvent {
        local_x: 330.0,
        local_y: 220.0,
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());
    assert_eq!(ctrl.tooltip_items.get_untracked().len(), 3);
    let ov_ctx = ctrl.render_overlay_for_test(stage);
    assert!(
        ov_ctx
            .commands()
            .iter()
            .any(|c| matches!(c, CanvasCommand::StrokeSegmentsBatch { .. })),
        "Overlay must draw 3-wall XYZ projection lines"
    );

    ctrl.on_pointer_move.call(PointerEvent {
        local_x: -1.0,
        local_y: -1.0,
        buttons: 0,
        ..PointerEvent::default()
    });
    assert!(!ctrl.tooltip_visible.get_untracked());
    assert_eq!(ctrl.tooltip_opacity.get_untracked(), 0.0);
}

#[test]
fn live_wave_animates_3d_bars_and_scatter_emit_opaque_images() {
    let surf = Chart3dDataset::Surface(Surface3dData::new(
        8,
        8,
        (0..8).map(|i| format!("X{i}")).collect(),
        (0..8).map(|i| format!("Z{i}")).collect(),
        vec![30.0; 64],
    ));
    let ctrl = Chart3dController::new(Chart3dSpec::default(), surf, ChartTheme::trading_dark_kr());
    let stage = Size::new(720.0, 440.0);
    ctrl.toggle_live_wave();
    let y0 = ctrl.dataset.with_untracked(|ds| match ds {
        Chart3dDataset::Surface(s) => s.y_values()[20],
        _ => 0.0,
    });
    assert!(ctrl.tick_animation(0.05));
    let y1 = ctrl.dataset.with_untracked(|ds| match ds {
        Chart3dDataset::Surface(s) => s.y_values()[20],
        _ => 0.0,
    });
    assert!((y1 - y0).abs() > 1e-3, "Live wave should animate surface");

    ctrl.set_model(
        Chart3dSpec {
            kind: Chart3dKind::Bar3d,
            color_map: ColorMap3d::Ocean,
            ..Chart3dSpec::default()
        },
        Chart3dDataset::Bar3d(Bar3dData::new(
            3,
            3,
            vec!["R0".into(), "R1".into(), "R2".into()],
            vec!["C0".into(), "C1".into(), "C2".into()],
            vec![10.0, 22.0, 35.0, 18.0, 44.0, 29.0, 12.0, 26.0, 39.0],
        )),
    );
    assert!(has_non_transparent_image(
        ctrl.render_data_for_test(stage).commands()
    ));

    ctrl.set_model(
        Chart3dSpec {
            kind: Chart3dKind::Scatter3d,
            color_map: ColorMap3d::Thermal,
            ..Chart3dSpec::default()
        },
        Chart3dDataset::Scatter3d(Scatter3dData::new(
            vec![-0.3, 0.0, 0.3],
            vec![15.0, 50.0, 85.0],
            vec![0.2, -0.1, 0.25],
            vec!["A".into(), "B".into(), "C".into()],
        )),
    );
    assert!(has_non_transparent_image(
        ctrl.render_data_for_test(stage).commands()
    ));
}

#[test]
fn camera_back_walls_flip_across_all_four_yaw_quadrants() {
    let corners: Vec<(f32, f32)> = [36.0, 135.0, 225.0, 315.0]
        .into_iter()
        .map(|yaw_deg| {
            Camera3d {
                yaw_deg,
                pitch_deg: 26.0,
                distance: 2.55,
            }
            .back_wall_signs()
        })
        .collect();
    assert_eq!(corners[0], (0.5, 0.5));
    assert_eq!(corners[1], (0.5, -0.5));
    assert_eq!(corners[2], (-0.5, -0.5));
    assert_eq!(corners[3], (-0.5, 0.5));
}

#[test]
fn donut_center_hole_ignores_hover_and_skips_cartesian_crosshairs() {
    let stage = Size::new(400.0, 300.0);
    let mut ds_pie = ChartDataset::new();
    let p_id = ds_pie.push_series(SeriesData::Pie(vec![
        PieSlice {
            label: "A".into(),
            value: 50.0,
            color: None,
        },
        PieSlice {
            label: "B".into(),
            value: 50.0,
            color: None,
        },
    ]));
    let pie_spec = ChartSpec {
        title: "Donut".into(),
        series: vec![SeriesSpec {
            id: p_id,
            name: "Mix".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Pie(PieStyle {
                inner_radius_ratio: 0.58,
                ..PieStyle::default()
            }),
        }],
        ..ChartSpec::default()
    };
    let donut = ChartController::new(pie_spec, ds_pie, ChartTheme::light());
    drop(donut.render_data_for_test(stage));

    donut.on_pointer_move.call(PointerEvent {
        local_x: 200.0,
        local_y: 150.0,
        ..PointerEvent::default()
    });
    assert!(!donut.tooltip_visible.get_untracked());

    donut.on_pointer_move.call(PointerEvent {
        local_x: 295.0,
        local_y: 150.0,
        ..PointerEvent::default()
    });
    assert!(donut.tooltip_visible.get_untracked());
    let ty = donut.tooltip_y.get_untracked();
    assert!(
        !(ty < 210.0 && ty + 60.0 > 90.0) || donut.tooltip_x.get_untracked() >= 265.0,
        "Donut tooltip at y={ty} must not cover center 100.0/TOTAL KPI hole"
    );
    let ov_pie = donut.render_overlay_for_test(stage);
    assert!(
        !ov_pie
            .commands()
            .iter()
            .any(|c| matches!(c, CanvasCommand::StrokeSegmentsBatch { .. })),
        "Donut overlay must not emit cartesian crosshair segments"
    );
}

#[test]
fn radar_vertex_anchor_matches_true_data_radius() {
    let stage = Size::new(400.0, 300.0);
    let mut ds_rad = ChartDataset::new();
    let r_id = ds_rad.push_series(SeriesData::Radar(RadarData::new(
        vec!["N".into(), "E".into(), "S".into(), "W".into()],
        vec![50.0, 80.0, 40.0, 90.0],
        Some(100.0),
    )));
    let rad_spec = ChartSpec {
        title: "Radar".into(),
        series: vec![SeriesSpec {
            id: r_id,
            name: "Score".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Radar(RadarStyle {
                color: StrokeColor::ThemePalette(0),
                width: 2.0,
                fill_alpha: 0.25,
                marker: PointMarker::default(),
            }),
        }],
        ..ChartSpec::default()
    };
    let radar = ChartController::new(rad_spec, ds_rad, ChartTheme::light());
    drop(radar.render_data_for_test(stage));
    radar.on_pointer_move.call(PointerEvent {
        local_x: 200.0,
        local_y: 100.0,
        ..PointerEvent::default()
    });
    assert!(radar.tooltip_visible.get_untracked());
    let radius = (400.0_f32.min(300.0) * 0.35).max(24.0);
    let expected_y = 150.0 + (-FRAC_PI_2).sin() * radius * 0.50;
    let anchor = radar
        .interaction
        .with_untracked(|i| i.active_hit.as_ref().map(|h| h.anchor_px));
    let ay = anchor.map_or(0.0, |a| a[1]);
    assert!(
        (ay - expected_y).abs() < 0.5,
        "Radar anchor_y {ay} must match true vertex {expected_y}"
    );
    let ov_rad = radar.render_overlay_for_test(stage);
    assert!(
        !ov_rad
            .commands()
            .iter()
            .any(|c| matches!(c, CanvasCommand::StrokeSegmentsBatch { .. })),
        "Radar overlay must not emit cartesian crosshair segments"
    );
}

#[test]
fn pointer_leave_restores_idle_docked_summary_on_cartesian_chart() {
    let mut ds = ChartDataset::new();
    let cid = ds.push_series(SeriesData::Ohlc(OhlcColumns::new(
        vec![0.0, 1.0, 2.0, 3.0],
        vec![100.0, 102.0, 101.0, 104.0],
        vec![104.0, 105.0, 104.0, 108.0],
        vec![98.0, 100.0, 99.0, 102.0],
        vec![102.0, 101.0, 104.0, 106.0],
        vec![100.0; 4],
    )));
    let spec = ChartSpec {
        title: "IdleRestore".into(),
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: "Main".into(),
            weight: 1.0,
            y_axes: vec![YAxisSpec::default()],
        }],
        series: vec![SeriesSpec {
            id: cid,
            name: "Price".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Candle(Default::default()),
        }],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::trading_dark_kr());
    let idle_before = ctrl.docked_summary.get_untracked();
    drop(ctrl.render_data_for_test(Size::new(600.0, 320.0)));
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: 240.0,
        local_y: 160.0,
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());
    assert_ne!(ctrl.docked_summary.get_untracked(), idle_before);

    ctrl.on_pointer_move.call(PointerEvent {
        local_x: -1.0,
        local_y: -1.0,
        buttons: 0,
        ..PointerEvent::default()
    });
    assert!(!ctrl.tooltip_visible.get_untracked());
    assert_eq!(ctrl.docked_summary.get_untracked(), idle_before);
}

fn extract_decoded_image(cmds: &[CanvasCommand]) -> Option<&krui_ui_types::DecodedImage> {
    cmds.iter().find_map(|cmd| match cmd {
        CanvasCommand::DrawImage {
            source: ImageSource::Decoded(img),
            ..
        } => Some(img),
        _ => None,
    })
}

fn count_alpha_bands(rgba: &[u8]) -> (usize, usize) {
    let mut opaque = 0_usize;
    let mut partial = 0_usize;
    for px in rgba.as_chunks::<4>().0 {
        if px[3] == 255 {
            opaque += 1;
        } else if px[3] > 0 {
            partial += 1;
        }
    }
    (opaque, partial)
}

#[test]
fn msaa_3d_surface_emits_supersampled_image_with_antialiased_edges() {
    let surf = Chart3dDataset::Surface(Surface3dData::new(
        12,
        12,
        (0..12).map(|i| format!("X{i}")).collect(),
        (0..12).map(|i| format!("Z{i}")).collect(),
        (0..144)
            .map(|i| 25.0 + ((i as f64) * 0.45).sin() * 18.0 + (i as f64) * 0.2)
            .collect(),
    ));
    let ctrl = Chart3dController::new(Chart3dSpec::default(), surf, ChartTheme::trading_dark_kr());
    let stage = Size::new(720.0, 440.0);
    let data_ctx = ctrl.render_data_for_test(stage);
    let img = extract_decoded_image(data_ctx.commands()).expect("Surface3d DrawImage");
    assert!(
        img.width > 720 && img.height > 440,
        "Expected >1x supersampled 3D raster, got {}x{}",
        img.width,
        img.height
    );
    let (opaque, partial) = count_alpha_bands(&img.rgba8);
    assert!(opaque > 5_000, "Expected opaque interior, got {opaque}");
    assert!(
        partial > 200,
        "Expected 4x RGSS MSAA partial-alpha edge pixels, got {partial}"
    );
    assert!(
        img.rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| (55..=200).contains(&p[3]) && p[0].max(p[1]).max(p[2]) > 75),
        "Partial-alpha MSAA edges must preserve straight-alpha luminance without halo darkening"
    );
}

#[test]
fn msaa_3d_bars_and_scatter_emit_antialiased_edges_and_pick_accurately() {
    let stage = Size::new(720.0, 440.0);
    let bars = Chart3dDataset::Bar3d(Bar3dData::new(
        3,
        3,
        vec!["R0".into(), "R1".into(), "R2".into()],
        vec!["C0".into(), "C1".into(), "C2".into()],
        vec![15.0, 28.0, 40.0, 22.0, 48.0, 32.0, 18.0, 30.0, 44.0],
    ));
    let ctrl = Chart3dController::new(
        Chart3dSpec {
            kind: Chart3dKind::Bar3d,
            ..Chart3dSpec::default()
        },
        bars,
        ChartTheme::trading_dark_kr(),
    );
    let bar_ctx = ctrl.render_data_for_test(stage);
    let bar_img = extract_decoded_image(bar_ctx.commands()).expect("Bar3d DrawImage");
    let (bar_opaque, bar_partial) = count_alpha_bands(&bar_img.rgba8);
    assert!(bar_img.width > 720 && bar_opaque > 2_000 && bar_partial > 150);

    let (bar_pt, _) = Camera3d::default()
        .project([0.0, 0.4, 0.0], stage)
        .expect("center bar projection");
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: bar_pt[0],
        local_y: bar_pt[1],
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());

    ctrl.set_model(
        Chart3dSpec {
            kind: Chart3dKind::Scatter3d,
            ..Chart3dSpec::default()
        },
        Chart3dDataset::Scatter3d(Scatter3dData::new(
            vec![-0.4, 0.0, 0.4],
            vec![10.0, 50.0, 90.0],
            vec![-0.4, 0.0, 0.4],
            vec!["Low".into(), "Center".into(), "Peak".into()],
        )),
    );
    let sc_ctx = ctrl.render_data_for_test(stage);
    let sc_img = extract_decoded_image(sc_ctx.commands()).expect("Scatter3d DrawImage");
    let (sc_opaque, sc_partial) = count_alpha_bands(&sc_img.rgba8);
    assert!(sc_img.width > 720 && sc_opaque > 300 && sc_partial > 150);

    let (mid_pt, _) = Camera3d::default()
        .project([0.0, 0.425, 0.0], stage)
        .expect("center scatter point projection");
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: mid_pt[0],
        local_y: mid_pt[1],
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());
    assert_eq!(ctrl.tooltip_title.get_untracked(), "Center");
}

#[test]
fn round5_non_finite_pie_3d_camera_ticks_and_single_dim_transpose() {
    let mut single = krui_charts::PivotSpec {
        row_dims: vec!["Region".into()],
        col_dim: None,
        ..krui_charts::PivotSpec::default()
    };
    single.transpose();
    assert_eq!(single.row_dims, vec!["Region".to_string()]);
    assert_eq!(single.col_dim, None);

    let ticks = krui_charts::generate_ticks(
        krui_charts::Domain::normalized(1.0e20, 1.0e20 + 1.0e18),
        krui_charts::ScaleKind::Linear,
        5,
    );
    assert!(!ticks.is_empty());

    let bad_cam = Camera3d {
        yaw_deg: f32::NAN,
        pitch_deg: f32::INFINITY,
        distance: f32::NAN,
    };
    let stage = Size::new(400.0, 300.0);
    assert!(bad_cam.project([0.0, 0.0, 0.0], stage).is_none());
    assert!(bad_cam.clip_matrix(stage).iter().all(|v| v.is_finite()));
    assert!(bad_cam.camera_world_pos().iter().all(|v| v.is_finite()));
    let (bx, bz) = bad_cam.back_wall_signs();
    assert!(bx.is_finite() && bx.abs() == 0.5 && bz.is_finite() && bz.abs() == 0.5);

    let mut ds_pie = ChartDataset::new();
    let p_id = ds_pie.push_series(SeriesData::Pie(vec![
        PieSlice {
            label: "Inf".into(),
            value: f64::INFINITY,
            color: None,
        },
        PieSlice {
            label: "Valid".into(),
            value: 50.0,
            color: None,
        },
    ]));
    let pie_spec = ChartSpec {
        series: vec![SeriesSpec {
            id: p_id,
            name: "Mix".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Pie(PieStyle {
                inner_radius_ratio: 0.0,
                pad_px: 1.0,
                border_color: None,
                show_center_total: VisibilityMode::Hidden,
            }),
        }],
        ..ChartSpec::default()
    };
    let pie = ChartController::new(pie_spec, ds_pie, ChartTheme::light());
    let ctx = pie.render_data_for_test(stage);
    assert!(!ctx.commands().is_empty());
    pie.on_pointer_move.call(PointerEvent {
        local_x: 260.0,
        local_y: 150.0,
        ..PointerEvent::default()
    });
    assert!(pie.tooltip_visible.get_untracked());
    assert!(pie.tooltip_x.get_untracked().is_finite());

    pie.on_pointer_move.call(PointerEvent {
        local_x: 200.0,
        local_y: 100.0,
        ..PointerEvent::default()
    });
    assert_eq!(
        pie.interaction
            .with_untracked(|i| i.active_hit.as_ref().map(|h| h.index)),
        Some(1)
    );
}

#[test]
fn round5_non_finite_radar_renders_and_hit_tests_cleanly() {
    let stage = Size::new(400.0, 300.0);
    let mut ds_rad = ChartDataset::new();
    let r_id = ds_rad.push_series(SeriesData::Radar(RadarData::new(
        vec!["N".into(), "E".into(), "S".into(), "W".into()],
        vec![f64::INFINITY, f64::NAN, 50.0, 80.0],
        None,
    )));
    let rad_spec = ChartSpec {
        series: vec![SeriesSpec {
            id: r_id,
            name: "Rad".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Radar(RadarStyle {
                color: StrokeColor::ThemePalette(0),
                width: 2.0,
                fill_alpha: 0.25,
                marker: PointMarker::default(),
            }),
        }],
        ..ChartSpec::default()
    };
    let radar = ChartController::new(rad_spec, ds_rad, ChartTheme::light());
    let r_ctx = radar.render_data_for_test(stage);
    assert!(!r_ctx.commands().is_empty());
    for cmd in r_ctx.commands() {
        if let CanvasCommand::StrokePolyline { points, .. } = cmd {
            assert!(points.iter().all(|p| p[0].is_finite() && p[1].is_finite()));
        }
    }
    radar.on_pointer_move.call(PointerEvent {
        local_x: 200.0,
        local_y: 100.0,
        ..PointerEvent::default()
    });
    assert!(!radar.tooltip_visible.get_untracked());
    radar.on_pointer_move.call(PointerEvent {
        local_x: 200.0,
        local_y: 200.0,
        ..PointerEvent::default()
    });
    assert!(radar.tooltip_visible.get_untracked());
    assert!(radar.interaction.with_untracked(|i| {
        i.active_hit
            .as_ref()
            .is_some_and(|h| h.index == 2 && h.anchor_px.iter().all(|v| v.is_finite()))
    }));
}
