#![forbid(unsafe_code)]

use krui_charts::{
    build_chart3d_gpu_mesh, pack_chart3d_uniforms, rebuild_chart3d_data_into, Bar3dData, Camera3d,
    Chart3dController, Chart3dDataset, Chart3dKind, Chart3dMeshScratch, Chart3dPassKind,
    Chart3dSpec, Chart3dThemeTone, ChartTheme, ColorMap3d, Scatter3dData, Surface3dData,
    VisibilityMode, CHART_3D_UNIFORM_BYTES, CHART_3D_VERTEX_STRIDE,
};
use krui_signals::{Effect, ReactiveSession, Signal};
use krui_ui_types::{CanvasCommand, PointerButton, PointerEvent, Size};
use std::cell::Cell;
use std::rc::Rc;

fn project_via_clip_matrix(cam: &Camera3d, p: [f32; 3], size: Size) -> ([f32; 2], f32) {
    let m = cam.clip_matrix(size);
    let cx = m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12];
    let cy = m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13];
    let cz = m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14];
    let cw = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
    let ndc_x = cx / cw;
    let ndc_y = cy / cw;
    let ndc_z = cz / cw;
    let px = (ndc_x + 1.0) * 0.5 * size.width;
    let py = (1.0 - ndc_y) * 0.5 * size.height;
    ([px, py], ndc_z)
}

#[test]
fn camera_clip_matrix_matches_project_to_subpixel_precision() {
    let poses = [
        Camera3d {
            yaw_deg: 36.0,
            pitch_deg: 26.0,
            distance: 2.38,
        },
        Camera3d {
            yaw_deg: 138.0,
            pitch_deg: 68.0,
            distance: 2.42,
        },
        Camera3d {
            yaw_deg: 245.0,
            pitch_deg: 14.0,
            distance: 3.10,
        },
        Camera3d {
            yaw_deg: 315.0,
            pitch_deg: 42.0,
            distance: 1.85,
        },
    ];
    let stages = [Size::new(720.0, 440.0), Size::new(1080.0, 520.0)];
    let points = [
        [-0.5_f32, 0.0, -0.5],
        [0.5, 0.85, 0.5],
        [0.0, 0.42, 0.0],
        [-0.35, 0.68, 0.4],
        [0.42, 0.15, -0.28],
    ];
    for cam in poses {
        for stage in stages {
            for pt in points {
                let (expected_xy, _) = cam.project(pt, stage).expect("point in front of camera");
                let (clip_xy, ndc_z) = project_via_clip_matrix(&cam, pt, stage);
                assert!(
                    (clip_xy[0] - expected_xy[0]).abs() < 1e-2
                        && (clip_xy[1] - expected_xy[1]).abs() < 1e-2,
                    "clip_matrix mismatch: expected {expected_xy:?}, got {clip_xy:?}"
                );
                assert!(
                    ndc_z > 0.0 && ndc_z < 1.0,
                    "ndc_z must fall in OpenGL/WGPU 0..1 range, got {ndc_z}"
                );
            }
        }
    }
}

#[test]
fn gpu_mesh_builder_generates_valid_indexed_geometry_for_all_3d_modes() {
    let stride = CHART_3D_VERTEX_STRIDE as usize;
    let cam = Camera3d::default();
    let back = cam.back_wall_signs();
    let size = Size::new(800.0, 440.0);

    let cases = [
        (
            Chart3dSpec {
                kind: Chart3dKind::Surface,
                floor_projection: VisibilityMode::Visible,
                ..Chart3dSpec::default()
            },
            Chart3dDataset::Surface(Surface3dData {
                nx: 16,
                nz: 16,
                x_labels: (0..16).map(|i| format!("X{i}")).collect(),
                z_labels: (0..16).map(|i| format!("Z{i}")).collect(),
                y_values: (0..256).map(|i| 15.0 + (i as f64) * 0.25).collect(),
            }),
        ),
        (
            Chart3dSpec {
                kind: Chart3dKind::Bar3d,
                color_map: ColorMap3d::Ocean,
                ..Chart3dSpec::default()
            },
            Chart3dDataset::Bar3d(Bar3dData {
                rows: 3,
                cols: 3,
                row_labels: vec!["R0".into(), "R1".into(), "R2".into()],
                col_labels: vec!["C0".into(), "C1".into(), "C2".into()],
                values: vec![12.0, 28.0, 39.0, 19.0, 44.0, 31.0, 14.0, 25.0, 37.0],
            }),
        ),
        (
            Chart3dSpec {
                kind: Chart3dKind::Scatter3d,
                color_map: ColorMap3d::Thermal,
                ..Chart3dSpec::default()
            },
            Chart3dDataset::Scatter3d(Scatter3dData {
                xs: (-6..6).map(|i| i as f64 * 0.08).collect(),
                ys: (0..12).map(|i| 10.0 + i as f64 * 7.0).collect(),
                zs: (-6..6).map(|i| -i as f64 * 0.07).collect(),
                labels: (0..12).map(|i| format!("P{i}")).collect(),
            }),
        ),
    ];

    for (spec, ds) in &cases {
        let mesh = build_chart3d_gpu_mesh(spec, ds, back, true);
        assert!(!mesh.opaque_verts.is_empty() && !mesh.opaque_indices.is_empty());
        assert!(!mesh.alpha_verts.is_empty() && !mesh.alpha_indices.is_empty());
        assert_eq!(mesh.opaque_verts.len() % stride, 0);
        assert_eq!(mesh.alpha_verts.len() % stride, 0);
        let o_verts = (mesh.opaque_verts.len() / stride) as u32;
        let a_verts = (mesh.alpha_verts.len() / stride) as u32;
        assert!(mesh.opaque_indices.iter().all(|&idx| idx < o_verts));
        assert!(mesh.alpha_indices.iter().all(|&idx| idx < a_verts));
        let u = pack_chart3d_uniforms(
            &cam,
            size,
            spec,
            Chart3dThemeTone::Dark,
            Chart3dPassKind::Scene,
        );
        assert_eq!(u.len(), CHART_3D_UNIFORM_BYTES as usize);
        assert!(u
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&c| f32::from_le_bytes(c).is_finite()));
    }
}

#[test]
fn hover_same_3d_item_deduplicates_dom_signals_and_orbit_skips_scene_revision() {
    let sess = ReactiveSession::new();
    sess.enter(|| {
        let spec = Chart3dSpec {
            kind: Chart3dKind::Bar3d,
            ..Chart3dSpec::default()
        };
        let ds = Chart3dDataset::Bar3d(Bar3dData {
            rows: 3,
            cols: 3,
            row_labels: vec!["R0".into(), "R1".into(), "R2".into()],
            col_labels: vec!["C0".into(), "C1".into(), "C2".into()],
            values: vec![20.0, 28.0, 35.0, 24.0, 62.0, 30.0, 18.0, 26.0, 41.0],
        });
        let ctrl = Chart3dController::new(spec, ds, ChartTheme::trading_dark_kr());
        let stage = Size::new(720.0, 440.0);
        drop(ctrl.render_overlay_for_test(stage));

        let items_runs = Rc::new(Cell::new(0_u32));
        let docked_runs = Rc::new(Cell::new(0_u32));
        let (ir, dr) = (Rc::clone(&items_runs), Rc::clone(&docked_runs));
        let (ti, ds_sig) = (ctrl.tooltip_items, ctrl.docked_summary);
        let _e1 = Effect::new(move || {
            ti.with(|_| {});
            ir.set(ir.get() + 1);
        });
        let _e2 = Effect::new(move || {
            ds_sig.with(|_| {});
            dr.set(dr.get() + 1);
        });

        let cam = ctrl.camera.get_untracked();
        let (center_xy, _) = cam
            .project([0.0, 0.55, 0.0], stage)
            .expect("center bar top");
        let rev_before = ctrl.scene_revision.get_untracked();
        ctrl.on_pointer_move.call(PointerEvent {
            local_x: center_xy[0],
            local_y: center_xy[1],
            ..PointerEvent::default()
        });
        assert!(ctrl.tooltip_visible.get_untracked());
        let items_after_enter = items_runs.get();
        let docked_after_enter = docked_runs.get();
        let x1 = ctrl.tooltip_x.get_untracked();

        ctrl.on_pointer_move.call(PointerEvent {
            local_x: center_xy[0] + 1.5,
            local_y: center_xy[1] + 1.0,
            ..PointerEvent::default()
        });
        assert_eq!(items_runs.get(), items_after_enter);
        assert_eq!(docked_runs.get(), docked_after_enter);
        assert!((ctrl.tooltip_x.get_untracked() - x1).abs() > 0.5);
        assert_eq!(ctrl.scene_revision.get_untracked(), rev_before);

        ctrl.on_pointer_down.call(PointerEvent {
            local_x: center_xy[0],
            local_y: center_xy[1],
            button: PointerButton::Primary,
            buttons: 1,
            ..PointerEvent::default()
        });
        ctrl.on_pointer_move.call(PointerEvent {
            local_x: center_xy[0] + 45.0,
            local_y: center_xy[1] + 18.0,
            button: PointerButton::Primary,
            buttons: 1,
            ..PointerEvent::default()
        });
        ctrl.on_pointer_up.call(PointerEvent {
            local_x: center_xy[0] + 45.0,
            local_y: center_xy[1] + 18.0,
            ..PointerEvent::default()
        });
        assert!((ctrl.camera.get_untracked().yaw_deg - cam.yaw_deg).abs() > 5.0);
        assert_eq!(ctrl.scene_revision.get_untracked(), rev_before);
    });
}

fn make_88x88_surface(phase: f64) -> Chart3dDataset {
    let (nx, nz) = (88, 88);
    let mut y_values = Vec::with_capacity(nx * nz);
    for gz in 0..nz {
        for gx in 0..nx {
            let x = (gx as f64) / 14.0;
            let z = (gz as f64) / 14.0;
            y_values.push(18.0 * (x + phase).sin() * (z - phase * 0.5).cos());
        }
    }
    Chart3dDataset::Surface(Surface3dData {
        nx,
        nz,
        x_labels: (0..nx).map(|i| format!("X{i}")).collect(),
        z_labels: (0..nz).map(|i| format!("Z{i}")).collect(),
        y_values,
    })
}

#[test]
fn external_bind_dataset_streams_88x88_with_zero_index_rebuilds_and_reused_capacity() {
    let sess = ReactiveSession::new();
    sess.enter(|| {
        let spec = Chart3dSpec {
            kind: Chart3dKind::Surface,
            floor_projection: VisibilityMode::Visible,
            ..Chart3dSpec::default()
        };
        let ext_sig = Signal::new(make_88x88_surface(0.0));
        let ctrl = Chart3dController::new(
            spec.clone(),
            make_88x88_surface(0.0),
            ChartTheme::trading_dark_kr(),
        );
        let _binding = ctrl.bind_dataset(ext_sig);
        let stage = Size::new(720.0, 440.0);
        drop(ctrl.render_overlay_for_test(stage));
        let cam = ctrl.camera.get_untracked();
        let (center_xy, _) = cam
            .project([0.0, 0.425, 0.0], stage)
            .expect("surface center");
        ctrl.on_pointer_move.call(PointerEvent {
            local_x: center_xy[0],
            local_y: center_xy[1],
            ..PointerEvent::default()
        });
        assert!(ctrl.tooltip_visible.get_untracked());

        let mut scratch = Chart3dMeshScratch::default();
        ctrl.dataset.with_untracked(|ds| {
            rebuild_chart3d_data_into(&mut scratch, &spec, ds, ctrl.y_bounds());
        });
        assert!(scratch.indices_dirty);
        let vert_cap = scratch.opaque_verts.capacity();
        let idx_cap = scratch.opaque_indices.capacity();

        for step in 1..=5 {
            let prev_rev = ctrl.scene_revision.get_untracked();
            ext_sig.set(make_88x88_surface(step as f64 * 0.35));
            assert!(ctrl.scene_revision.get_untracked() > prev_rev);
            let docked = ctrl.docked_summary.get_untracked();
            let tt_val = ctrl
                .tooltip_items
                .with_untracked(|items| items[2].value.clone());
            assert!(
                docked.ends_with(&tt_val),
                "tooltip value `{tt_val}` must match live docked readout `{docked}`"
            );
            ctrl.dataset.with_untracked(|ds| {
                rebuild_chart3d_data_into(&mut scratch, &spec, ds, ctrl.y_bounds());
            });
            assert!(!scratch.indices_dirty);
            assert_eq!(scratch.opaque_verts.capacity(), vert_cap);
            assert_eq!(scratch.opaque_indices.capacity(), idx_cap);
        }

        ctrl.set_y_domain(Some((-10.0, 10.0)));
        assert_eq!(ctrl.y_bounds(), (-10.0, 10.0));
    });
}

#[test]
fn auto_orbit_and_live_wave_emit_single_vector_batch_and_zero_dom_status_churn() {
    let sess = ReactiveSession::new();
    sess.enter(|| {
        let spec = Chart3dSpec {
            kind: Chart3dKind::Surface,
            ..Chart3dSpec::default()
        };
        let ctrl =
            Chart3dController::new(spec, make_88x88_surface(0.0), ChartTheme::trading_dark_kr());
        ctrl.toggle_auto_orbit();
        ctrl.toggle_live_wave();

        let status_runs = Rc::new(Cell::new(0_u32));
        let sr = Rc::clone(&status_runs);
        let status_sig = ctrl.camera_status;
        let _e = Effect::new(move || {
            status_sig.with(|_| {});
            sr.set(sr.get() + 1);
        });
        let initial_runs = status_runs.get();
        let yaw_start = ctrl.camera.get_untracked().yaw_deg;
        let rev_start = ctrl.scene_revision.get_untracked();

        for _ in 0..60 {
            assert!(ctrl.tick_animation(1.0 / 120.0));
        }
        assert_eq!(status_runs.get(), initial_runs);
        assert!((ctrl.camera.get_untracked().yaw_deg - yaw_start).abs() > 1.0);
        assert!(ctrl.scene_revision.get_untracked() >= rev_start + 60);

        let overlay = ctrl.render_overlay_for_test(Size::new(720.0, 440.0));
        let mut saw_text = false;
        let mut vector_count = 0_usize;
        let mut text_count = 0_usize;
        for cmd in overlay.commands() {
            if matches!(cmd, CanvasCommand::DrawText { .. }) {
                saw_text = true;
                text_count += 1;
            } else {
                assert!(
                    !saw_text,
                    "vector command must never interleave after DrawText"
                );
                vector_count += 1;
            }
        }
        assert!(vector_count > 0 && text_count > 0);
    });
}
