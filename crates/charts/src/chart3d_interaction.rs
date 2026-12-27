//! Interactive 3D orbit/zoom handlers, Z-buffer hover picking, and tooltip positioning.

use crate::chart3d_model::{Camera3d, Chart3dDataset, Chart3dSpec, Hit3d};
use crate::raster3d::RasterBuffer3d;
use crate::render_3d::{pick_3d_from_buffer_with_bounds, pick_3d_point_with_bounds};
use crate::render_3d_chrome::Axis3dMeta;
use crate::render_3d_pick::hit_3d_by_key;
use crate::theme::{color_to_css, ChartTheme};
use crate::tooltip::{estimate_tooltip_card_size, TooltipItem};
use krui_signals::{batch, Signal};
use krui_ui_types::{
    prevent_default_wheel, GesturePhase, PinchEvent, PinchHandler, PointerButton, PointerEvent,
    PointerHandler, Size, WheelEvent, WheelHandler,
};
use std::cell::Cell;
use std::rc::Rc;

pub(crate) type Drag3dState = Option<([f32; 2], Camera3d, bool)>;

pub(crate) struct RasterGuard<'a> {
    pub(crate) cell: &'a Cell<RasterBuffer3d>,
    pub(crate) buf: Option<RasterBuffer3d>,
}

impl Drop for RasterGuard<'_> {
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            self.cell.set(buf);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Refs3d {
    pub(crate) spec: Signal<Chart3dSpec>,
    pub(crate) dataset: Signal<Chart3dDataset>,
    pub(crate) camera: Signal<Camera3d>,
    pub(crate) theme: Signal<ChartTheme>,
    pub(crate) axis_meta: Signal<Axis3dMeta>,
    pub(crate) scene_rev: Signal<u64>,
    pub(crate) active_hit: Signal<Option<Hit3d>>,
    pub(crate) last_hit_key: Signal<Cell<u32>>,
    pub(crate) measured: Signal<Cell<Size>>,
    pub(crate) drag_state: Signal<Drag3dState>,
    pub(crate) raster: Signal<Cell<RasterBuffer3d>>,
    pub(crate) tt_vis: Signal<bool>,
    pub(crate) tt_op: Signal<f32>,
    pub(crate) tt_x: Signal<f32>,
    pub(crate) tt_y: Signal<f32>,
    pub(crate) tt_title: Signal<String>,
    pub(crate) tt_items: Signal<Vec<TooltipItem>>,
    pub(crate) docked: Signal<String>,
    pub(crate) cam_status: Signal<String>,
}

pub(crate) fn build_3d_handlers(
    r: Refs3d,
) -> (PointerHandler, PointerHandler, PointerHandler, WheelHandler) {
    let down = PointerHandler::new(move |ev: PointerEvent| {
        if ev.click_count >= 2 {
            let cam = Camera3d::default();
            let idle = r.spec.with_untracked(format_idle_3d);
            r.last_hit_key.with_untracked(|c| c.set(0));
            batch(move || {
                r.camera.set(cam);
                r.cam_status.set(format_cam_badge(&cam));
                r.active_hit.set(None);
                r.tt_vis.set(false);
                r.tt_op.set(0.0);
                r.docked.set(idle);
            });
            return;
        }
        if ev.button == PointerButton::Primary {
            let cam = r.camera.get_untracked();
            r.drag_state
                .set(Some(([ev.local_x, ev.local_y], cam, false)));
            pick_3d_at([ev.local_x, ev.local_y], r);
        }
    });
    let up = PointerHandler::new(move |ev: PointerEvent| {
        let moved = r
            .drag_state
            .with_untracked(|d| d.is_some_and(|(_, _, m)| m));
        r.drag_state.set(None);
        if moved {
            r.cam_status
                .set(format_cam_badge(&r.camera.get_untracked()));
        } else {
            pick_3d_at([ev.local_x, ev.local_y], r);
        }
    });
    let mv = make_move_handler(r);
    let wheel = WheelHandler::new(move |ev: WheelEvent| {
        if !ev.delta_y.is_finite() || ev.delta_y == 0.0 {
            return false;
        }
        let factor = if ev.delta_y > 0.0 { 0.90 } else { 1.11 };
        let mut cam = r.camera.get_untracked();
        cam.distance = (cam.distance * factor).clamp(1.55, 4.4);
        r.camera.set(cam);
        r.cam_status.set(format_cam_badge(&cam));
        r.last_hit_key.with_untracked(|c| c.set(0));
        pick_3d_at([ev.local_x, ev.local_y], r);
        prevent_default_wheel();
        true
    });
    (down, mv, up, wheel)
}

fn make_move_handler(r: Refs3d) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        if !ev.local_x.is_finite() || !ev.local_y.is_finite() {
            return;
        }
        if ev.buttons == 0 && r.drag_state.with_untracked(Option::is_some) {
            r.drag_state.set(None);
        }
        if let Some((start, base_cam, moved)) = r.drag_state.get_untracked() {
            let (dx, dy) = (ev.local_x - start[0], ev.local_y - start[1]);
            if moved || dx.hypot(dy) >= 3.5 {
                let next_cam = Camera3d {
                    yaw_deg: (base_cam.yaw_deg + dx * 0.45).rem_euclid(360.0),
                    pitch_deg: (base_cam.pitch_deg + dy * 0.35).clamp(5.0, 86.0),
                    distance: base_cam.distance,
                };
                r.last_hit_key.with_untracked(|c| c.set(0));
                batch(move || {
                    r.drag_state.set(Some((start, base_cam, true)));
                    r.camera.set(next_cam);
                    r.tt_vis.set(false);
                    r.tt_op.set(0.0);
                    r.active_hit.set(None);
                });
                return;
            }
        }
        pick_3d_at([ev.local_x, ev.local_y], r);
    })
}

fn pick_3d_at(cursor: [f32; 2], r: Refs3d) {
    let size = r.measured.with_untracked(|c| c.get());
    let idle = r.spec.with_untracked(format_idle_3d);
    if !cursor[0].is_finite()
        || !cursor[1].is_finite()
        || cursor[0] < 0.0
        || cursor[1] < 0.0
        || cursor[0] > size.width
        || cursor[1] > size.height
    {
        r.last_hit_key.with_untracked(|c| c.set(0));
        batch(move || {
            r.active_hit.set(None);
            r.tt_vis.set(false);
            r.tt_op.set(0.0);
            r.docked.set(idle);
        });
        return;
    }
    let cam = r.camera.get_untracked();
    let expected_key = crate::raster3d::raster_state_key(r.scene_rev.get_untracked(), &cam, size);
    let y_bounds = r.axis_meta.with_untracked(|m| m.y_bounds);
    let hit = r.dataset.with_untracked(|ds| {
        r.raster.with_untracked(|cell| {
            let guard = RasterGuard {
                cell,
                buf: Some(cell.take()),
            };
            match guard.buf.as_ref() {
                Some(buf)
                    if buf.width > 0 && buf.height > 0 && buf.state_key == Some(expected_key) =>
                {
                    pick_3d_from_buffer_with_bounds(buf, ds, y_bounds, &cam, size, cursor)
                }
                _ => pick_3d_point_with_bounds(ds, y_bounds, &cam, size, cursor),
            }
        })
    });
    apply_3d_pick_result(cursor, size, hit, idle, r);
}

pub(crate) fn refresh_hovered_readout(r: Refs3d, y_bounds: (f64, f64)) {
    let Some(prev_key) = r
        .active_hit
        .with_untracked(|h| h.as_ref().map(|hit| hit.hit_key))
    else {
        return;
    };
    let size = r.measured.with_untracked(|c| c.get());
    let cam = r.camera.get_untracked();
    let next = r
        .dataset
        .with_untracked(|ds| hit_3d_by_key(ds, prev_key, y_bounds, &cam, size));
    if let Some(h) = next {
        batch(move || {
            r.tt_title.set(h.label.clone());
            r.tt_items.update(|items| {
                if items.len() == 3 {
                    items[0].value = h.x_text.clone();
                    items[1].value = h.z_text.clone();
                    items[2].value = h.value_text.clone();
                }
            });
            r.docked.set(format!("{}  |  {}", h.label, h.value_text));
            r.active_hit.set(Some(h));
        });
    } else {
        let idle = r.spec.with_untracked(format_idle_3d);
        r.last_hit_key.with_untracked(|c| c.set(0));
        batch(move || {
            r.active_hit.set(None);
            r.tt_vis.set(false);
            r.tt_op.set(0.0);
            r.docked.set(idle);
        });
    }
}

fn apply_3d_pick_result(cursor: [f32; 2], size: Size, hit: Option<Hit3d>, idle: String, r: Refs3d) {
    let next_key = hit.as_ref().map_or(0, |h| h.hit_key);
    let prev_key = r.last_hit_key.with_untracked(|c| c.get());
    if next_key == prev_key {
        if let Some(ref h) = hit {
            let [cw, ch] = r
                .tt_items
                .with_untracked(|items| estimate_tooltip_card_size(&h.label, items));
            let pos = compute_3d_hud_tooltip_pos(cursor, size, cw, ch);
            batch(move || {
                r.tt_x.set(pos[0]);
                r.tt_y.set(pos[1]);
            });
        }
        return;
    }
    r.last_hit_key.with_untracked(|c| c.set(next_key));
    let show = hit.is_some();
    let (x_title, z_title, y_title) = r
        .spec
        .with_untracked(|s| (s.x_title.clone(), s.z_title.clone(), s.y_title.clone()));
    let col_accent = color_to_css(r.theme.with_untracked(|t| t.series_color(0)));
    let col_muted = color_to_css(r.theme.with_untracked(|t| t.series_color(2)));

    batch(move || {
        if let Some(ref h) = hit {
            let items = vec![
                TooltipItem {
                    id: 0,
                    label: x_title,
                    value: h.x_text.clone(),
                    color_css: col_muted.clone(),
                },
                TooltipItem {
                    id: 1,
                    label: z_title,
                    value: h.z_text.clone(),
                    color_css: col_muted,
                },
                TooltipItem {
                    id: 2,
                    label: y_title,
                    value: h.value_text.clone(),
                    color_css: col_accent,
                },
            ];
            let [cw, ch] = estimate_tooltip_card_size(&h.label, &items);
            let pos = compute_3d_hud_tooltip_pos(cursor, size, cw, ch);
            r.tt_title.set(h.label.clone());
            r.tt_items.set(items);
            r.tt_x.set(pos[0]);
            r.tt_y.set(pos[1]);
            r.docked.set(format!("{}  |  {}", h.label, h.value_text));
        } else {
            r.docked.set(idle);
        }
        r.active_hit.set(hit);
        r.tt_vis.set(show);
        r.tt_op.set(if show { 1.0 } else { 0.0 });
    });
}

pub(crate) fn format_idle_3d(spec: &Chart3dSpec) -> String {
    format!(
        "{}  |  {} (Drag Orbit · Wheel Zoom · Hover 3-Wall Crosshair)",
        spec.title,
        spec.kind.label()
    )
}

fn compute_3d_hud_tooltip_pos(cursor: [f32; 2], size: Size, cw: f32, ch: f32) -> [f32; 2] {
    let max_right = (size.width - 84.0).max(cw + 12.0);
    let mut tx = cursor[0] + 16.0;
    if tx + cw > max_right {
        tx = (cursor[0] - cw - 16.0).max(8.0);
    }
    let mut ty = cursor[1] - ch - 18.0;
    if ty < 10.0 {
        ty = (cursor[1] + 18.0).min((size.height - ch - 10.0).max(10.0));
    }
    [tx, ty]
}

pub(crate) fn format_cam_badge(cam: &Camera3d) -> String {
    format!("Yaw {:.0}° · Pitch {:.0}°", cam.yaw_deg, cam.pitch_deg)
}

pub(crate) fn build_3d_pinch_handler(r: Refs3d) -> PinchHandler {
    let last_center: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
    PinchHandler::new(move |ev: PinchEvent| {
        match ev.phase {
            GesturePhase::Start => {
                last_center.set(Some((ev.center_x, ev.center_y)));
                r.drag_state.set(None);
            }
            GesturePhase::Update => {
                let mut cam = r.camera.get_untracked();
                if ev.delta_scale.is_finite() && ev.delta_scale > 0.01 {
                    cam.distance = (cam.distance / ev.delta_scale).clamp(1.55, 4.4);
                }
                if ev.center_x.is_finite() && ev.center_y.is_finite() {
                    if let Some((px, py)) = last_center.get() {
                        cam.yaw_deg = (cam.yaw_deg + (ev.center_x - px) * 0.35).rem_euclid(360.0);
                        cam.pitch_deg =
                            (cam.pitch_deg + (ev.center_y - py) * 0.35).clamp(5.0, 86.0);
                    }
                    last_center.set(Some((ev.center_x, ev.center_y)));
                }
                r.last_hit_key.with_untracked(|c| c.set(0));
                batch(move || {
                    r.camera.set(cam);
                    r.cam_status.set(format_cam_badge(&cam));
                    r.tt_vis.set(false);
                    r.tt_op.set(0.0);
                    r.active_hit.set(None);
                });
            }
            GesturePhase::End | GesturePhase::Cancel => {
                last_center.set(None);
            }
        }
        true
    })
}
