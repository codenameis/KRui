//! Pointer, minimap drag, wheel zoom/pan, and hover tooltip handlers for [`super::super::ChartController`].

use super::{InputSignalRefs, has_non_cartesian};
use crate::data::ChartDataset;
use crate::hit_test::hit_test_chart;
use crate::ids::TooltipMode;
use crate::pane::{ChartSpec, ComputedChartLayout, compute_chart_layout_for_viewport};
use crate::render_minimap::{MinimapHit, hit_test_minimap, point_in_minimap};
use crate::tooltip::{
    build_tooltip_snapshot, compute_smart_tooltip_position, estimate_tooltip_card_size,
};
use crate::viewport::{InteractionState, ViewportDragKind, ViewportDragState, ViewportState};
use krui_signals::{Signal, batch};
use krui_ui_types::{
    PointerButton, PointerEvent, PointerHandler, Size, WheelEvent, WheelHandler,
    prevent_default_wheel,
};

pub(crate) fn build_input_handlers(
    refs: InputSignalRefs,
) -> (PointerHandler, PointerHandler, PointerHandler, WheelHandler) {
    (
        make_pointer_down_handler(refs),
        make_pointer_move_handler(refs),
        make_pointer_up_handler(refs),
        make_wheel_handler(refs),
    )
}

fn make_pointer_down_handler(r: InputSignalRefs) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        let sig_vp = r.core.viewport;
        if ev.click_count >= 2 {
            sig_vp.update(|vp| vp.auto_fit());
            update_zoom_badge(sig_vp, r.texts.viewport_status);
            clear_interaction_chrome(r);
            return;
        }
        if ev.button != PointerButton::Primary {
            return;
        }
        let size = r.measured.with_untracked(|c| c.get());
        let layout = r.layout(size);
        if try_minimap_pointer_down(ev, &layout, r) {
            return;
        }
        let axis_px = layout.domain_px_at([ev.local_x, ev.local_y]);
        let plot_span = layout
            .pane_at_px(ev.local_x, ev.local_y)
            .map_or(layout.x_range, |p| layout.domain_range_for_pane(p))
            .span()
            .abs()
            .max(1.0);
        sig_vp.update(|vp| {
            vp.drag_anchor = Some(ViewportDragState {
                kind: ViewportDragKind::PlotPan,
                start_px: axis_px,
                start_domain: vp.x_domain,
                plot_span,
                moved: false,
            });
        });
        handle_hover_move([ev.local_x, ev.local_y], size, r);
    })
}

fn try_minimap_pointer_down(
    ev: PointerEvent,
    layout: &ComputedChartLayout,
    r: InputSignalRefs,
) -> bool {
    let Some(mrect) = layout.minimap_rect else {
        return false;
    };
    let sig_vp = r.core.viewport;
    let Some(hit) =
        sig_vp.with_untracked(|vp| hit_test_minimap([ev.local_x, ev.local_y], vp, mrect))
    else {
        return false;
    };
    sig_vp.update(|vp| {
        let kind = match hit {
            MinimapHit::ResizeLeft => ViewportDragKind::MinimapResizeLeft,
            MinimapHit::ResizeRight => ViewportDragKind::MinimapResizeRight,
            MinimapHit::InsideWindow => ViewportDragKind::MinimapMove,
            MinimapHit::OutsideJump(frac) => {
                let full_span = vp.full_x_domain.span();
                let center = vp.full_x_domain.min() + frac * full_span;
                let span = vp.x_domain.span().min(full_span);
                let lo = (center - span * 0.5).clamp(
                    vp.full_x_domain.min(),
                    (vp.full_x_domain.max() - span).max(vp.full_x_domain.min()),
                );
                vp.x_domain =
                    crate::scale::Domain::normalized(lo, (lo + span).min(vp.full_x_domain.max()));
                vp.revision = vp.revision.wrapping_add(1);
                ViewportDragKind::MinimapMove
            }
        };
        vp.drag_anchor = Some(ViewportDragState {
            kind,
            start_px: ev.local_x,
            start_domain: vp.x_domain,
            plot_span: mrect.width.max(1.0),
            moved: true,
        });
    });
    update_zoom_badge(sig_vp, r.texts.viewport_status);
    clear_interaction_chrome(r);
    true
}

fn make_pointer_up_handler(r: InputSignalRefs) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        let sig_vp = r.core.viewport;
        let was_moved = sig_vp.with_untracked(|vp| vp.drag_anchor.is_some_and(|a| a.moved));
        sig_vp.update(|vp| vp.drag_anchor = None);
        if !was_moved {
            let size = r.measured.with_untracked(|c| c.get());
            handle_hover_move([ev.local_x, ev.local_y], size, r);
        }
    })
}

fn make_pointer_move_handler(r: InputSignalRefs) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        let size = r.measured.with_untracked(|c| c.get());
        let sig_vp = r.core.viewport;
        if ev.buttons == 0 && sig_vp.with_untracked(|vp| vp.drag_anchor.is_some()) {
            sig_vp.update(|vp| vp.drag_anchor = None);
        }
        let layout = r.layout(size);
        if let Some(anchor) = sig_vp.with_untracked(|vp| vp.drag_anchor) {
            match anchor.kind {
                ViewportDragKind::PlotPan => {
                    let axis_px = layout.domain_px_at([ev.local_x, ev.local_y]);
                    if anchor.moved || (axis_px - anchor.start_px).abs() >= 4.0 {
                        apply_drag_pan(r, axis_px, anchor.plot_span);
                        return;
                    }
                }
                ViewportDragKind::MinimapMove
                | ViewportDragKind::MinimapResizeLeft
                | ViewportDragKind::MinimapResizeRight => {
                    if let Some(mrect) = layout.minimap_rect {
                        sig_vp.update(|vp| vp.apply_minimap_drag(ev.local_x, mrect.x, mrect.width));
                        update_zoom_badge(sig_vp, r.texts.viewport_status);
                        clear_interaction_chrome(r);
                    }
                    return;
                }
            }
        }
        if layout
            .minimap_rect
            .is_some_and(|mrect| point_in_minimap([ev.local_x, ev.local_y], mrect))
        {
            clear_interaction_chrome(r);
            return;
        }
        handle_hover_move([ev.local_x, ev.local_y], size, r);
    })
}

fn apply_drag_pan(r: InputSignalRefs, axis_px: f32, plot_span: f32) {
    let sig_vp = r.core.viewport;
    batch(move || {
        sig_vp.update(|vp| {
            if let Some(ref mut anchor) = vp.drag_anchor {
                anchor.moved = true;
            }
            vp.pan_from_anchor(axis_px, plot_span);
        });
        clear_interaction_chrome(r);
    });
    update_zoom_badge(sig_vp, r.texts.viewport_status);
}

fn make_wheel_handler(r: InputSignalRefs) -> WheelHandler {
    WheelHandler::new(move |ev: WheelEvent| {
        let (sig_spec, sig_data, sig_vp) = (r.core.spec, r.core.dataset, r.core.viewport);
        if sig_spec.with_untracked(|sp| sig_data.with_untracked(|ds| has_non_cartesian(sp, ds))) {
            return false;
        }
        let size = r.measured.with_untracked(|c| c.get());
        let layout = r.layout(size);
        if !ev.delta_x.is_finite()
            || !ev.delta_y.is_finite()
            || (ev.delta_x.abs() <= 0.01 && ev.delta_y.abs() <= 0.01)
        {
            return false;
        }
        if let Some(mrect) = layout
            .minimap_rect
            .filter(|&mr| point_in_minimap([ev.local_x, ev.local_y], mr))
        {
            if ev.mods.ctrl() {
                if ev.delta_y.abs() <= 0.01 {
                    return false;
                }
                let frac = ((ev.local_x - mrect.x) / mrect.width.max(1.0)).clamp(0.0, 1.0);
                let factor = if ev.delta_y > 0.0 { 0.85 } else { 1.18 };
                sig_vp.update(|vp| vp.zoom_at_anchor(frac, factor));
            } else {
                let step = if ev.delta_x.abs() >= ev.delta_y.abs() && ev.delta_x.abs() > 0.01 {
                    (ev.delta_x as f64 / mrect.width.max(1.0) as f64) * 1.15
                } else {
                    (-ev.delta_y.signum() as f64) * 0.14
                };
                sig_vp.update(|vp| vp.pan_by_fraction(step));
            }
            update_zoom_badge(sig_vp, r.texts.viewport_status);
            clear_interaction_chrome(r);
            prevent_default_wheel();
            return true;
        }
        let Some(pane) = layout.pane_at_px(ev.local_x, ev.local_y) else {
            return false;
        };
        let plot_w = layout.domain_range_for_pane(pane).span().abs().max(1.0);
        if ev.delta_x.abs() > 0.01 && ev.delta_x.abs() >= ev.delta_y.abs() {
            let frac = (ev.delta_x as f64 / plot_w as f64) * 1.15;
            sig_vp.update(|vp| vp.pan_by_fraction(frac));
        } else if ev.mods.shift() && ev.delta_y.abs() > 0.01 {
            let frac = (-ev.delta_y.signum() as f64) * 0.14;
            sig_vp.update(|vp| vp.pan_by_fraction(frac));
        } else if ev.delta_y.abs() > 0.01 {
            let frac = layout.domain_frac_at([ev.local_x, ev.local_y]);
            let zoom_factor = if ev.delta_y > 0.0 { 0.85 } else { 1.18 };
            sig_vp.update(|vp| vp.zoom_at_anchor(frac, zoom_factor));
        } else {
            return false;
        }
        update_zoom_badge(sig_vp, r.texts.viewport_status);
        handle_hover_move([ev.local_x, ev.local_y], size, r);
        prevent_default_wheel();
        true
    })
}

fn clear_interaction_chrome(r: InputSignalRefs) {
    let (sig_spec, sig_data, sig_vp, sig_inter) = (
        r.core.spec,
        r.core.dataset,
        r.core.viewport,
        r.core.interaction,
    );
    let idle = sig_vp.with_untracked(|vp| {
        sig_spec.with_untracked(|sp| sig_data.with_untracked(|ds| format_idle_summary(sp, ds, vp)))
    });
    batch(move || {
        sig_inter.set(InteractionState::default());
        r.chrome.visible.set(false);
        r.chrome.opacity.set(0.0);
        r.cache.key.with_untracked(|c| c.set(None));
        r.texts.docked_summary.set(idle);
    });
}

fn handle_hover_move(cursor: [f32; 2], size: Size, r: InputSignalRefs) {
    if !cursor[0].is_finite()
        || !cursor[1].is_finite()
        || cursor[0] < 0.0
        || cursor[1] < 0.0
        || cursor[0] > size.width
        || cursor[1] > size.height
    {
        clear_interaction_chrome(r);
        return;
    }
    let (sig_spec, sig_data, sig_inter, sig_theme) = (
        r.core.spec,
        r.core.dataset,
        r.core.interaction,
        r.core.theme,
    );
    let (sig_tt_vis, sig_tt_op, sig_tt_x, sig_tt_y) =
        (r.chrome.visible, r.chrome.opacity, r.chrome.x, r.chrome.y);
    let (sig_tt_title, sig_tt_items, sig_docked) =
        (r.texts.title, r.texts.items, r.texts.docked_summary);
    let (sig_hover_key, sig_hover_rev) = (r.cache.key, r.cache.rev);

    let (hit, tooltip_mode, data_rev, idle, tooltip_stage) = probe_hover_context(cursor, size, r);
    let show_floating =
        hit.is_some() && matches!(tooltip_mode, TooltipMode::Floating | TooltipMode::Both);
    let next_key = hit.as_ref().map(|h| (h.index, h.series.0));
    let key_changed = sig_hover_key.with_untracked(|c| c.get() != next_key)
        || sig_hover_rev.with_untracked(|c| c.get() != data_rev);
    let snap = key_changed.then(|| {
        sig_spec.with_untracked(|spec| {
            sig_data.with_untracked(|dataset| {
                sig_theme.with_untracked(|theme| {
                    build_tooltip_snapshot(spec, dataset, hit.as_ref(), theme)
                })
            })
        })
    });
    let [card_w, card_h] = match &snap {
        Some(s) => estimate_tooltip_card_size(&s.title, &s.items),
        None => sig_tt_title.with_untracked(|t| {
            sig_tt_items.with_untracked(|items| estimate_tooltip_card_size(t, items))
        }),
    };
    let pos = sig_spec.with_untracked(|spec| {
        compute_smart_tooltip_position(spec, hit.as_ref(), cursor, tooltip_stage, [card_w, card_h])
    });

    batch(move || {
        sig_inter.set(InteractionState {
            cursor_px: hit.as_ref().map(|_| cursor),
            active_hit: hit,
        });
        sig_tt_vis.set(show_floating);
        sig_tt_op.set(if show_floating { 1.0 } else { 0.0 });
        sig_tt_x.set(pos[0]);
        sig_tt_y.set(pos[1]);
        if let Some(s) = snap {
            sig_hover_key.with_untracked(|c| c.set(next_key));
            sig_hover_rev.with_untracked(|c| c.set(data_rev));
            sig_tt_title.set(s.title);
            sig_tt_items.set(s.items);
            sig_docked.set(if s.docked_summary.is_empty() {
                idle
            } else {
                s.docked_summary
            });
        }
    });
}

fn probe_hover_context(
    cursor: [f32; 2],
    size: Size,
    r: InputSignalRefs,
) -> (
    Option<crate::viewport::HoverHit>,
    TooltipMode,
    u64,
    String,
    Size,
) {
    let (sig_spec, sig_data, sig_vp, sig_theme) =
        (r.core.spec, r.core.dataset, r.core.viewport, r.core.theme);
    let vp = sig_vp.get_untracked();
    sig_spec.with_untracked(|spec| {
        sig_data.with_untracked(|dataset| {
            sig_theme.with_untracked(|theme| {
                let layout = compute_chart_layout_for_viewport(spec, dataset, &vp, size);
                let hit = hit_test_chart(spec, dataset, &layout, cursor, theme);
                let idle = format_idle_summary(spec, dataset, &vp);
                let max_h = if !has_non_cartesian(spec, dataset) {
                    layout.panes.last().map_or(size.height, |b| {
                        (b.plot.y + b.plot.height + 6.0).min(size.height).max(96.0)
                    })
                } else {
                    size.height
                };
                (
                    hit,
                    spec.tooltip_mode,
                    dataset.revision(),
                    idle,
                    Size::new(size.width, max_h),
                )
            })
        })
    })
}

fn update_zoom_badge(sig_vp: Signal<ViewportState>, sig_vp_status: Signal<String>) {
    let vp = sig_vp.get_untracked();
    sig_vp_status.set(format_zoom_badge(&vp));
}

pub(crate) fn format_zoom_badge(vp: &ViewportState) -> String {
    let ratio = (vp.full_x_domain.span() / vp.x_domain.span().max(1e-9)).max(1.0);
    if ratio <= 1.02 {
        "Zoom 100%".to_string()
    } else if ratio < 10.0 {
        format!("Zoom {:.0}%", (ratio * 100.0).round())
    } else {
        format!(
            "{:.0} bars ({ratio:.0}×)",
            vp.x_domain.span().round().max(1.0)
        )
    }
}

pub(crate) fn format_idle_summary(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
) -> String {
    let title = if spec.title.is_empty() {
        "KRui Charts"
    } else {
        &spec.title
    };
    let bars = dataset.series().first().map_or(0, |s| s.len());
    let zoom = format_zoom_badge(vp);
    format!("{title}  |  {bars} pts  |  {zoom}")
}
