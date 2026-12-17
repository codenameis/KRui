//! Render pass execution and interactive pointer/wheel handler builders for [`super::ChartController`].

use crate::data::ChartDataset;
use crate::hit_test::hit_test_chart;
use crate::ids::TooltipMode;
use crate::pane::{compute_chart_layout_for_viewport, ChartSpec, ComputedChartLayout};
use crate::render_axes::{render_axes_and_zones, render_foreground_annotations};
use crate::render_bars_candles::render_bars_candles_heatmaps;
use crate::render_cartesian::render_cartesian_lines_and_bands;
use crate::render_minimap::{
    hit_test_minimap, point_in_minimap, render_minimap_navigator, MinimapHit,
};
use crate::render_non_cartesian::render_non_cartesian_charts;
use crate::render_overlay::render_overlay_layer;
use crate::scratch::RenderScratch;
use crate::theme::ChartTheme;
use crate::tooltip::{
    build_tooltip_snapshot, compute_smart_tooltip_position, estimate_tooltip_card_size, TooltipItem,
};
use crate::viewport::{InteractionState, ViewportDragKind, ViewportDragState, ViewportState};
use krui_signals::{batch, Signal};
use krui_ui_types::{
    prevent_default_wheel, CanvasContext2D, PointerButton, PointerEvent, PointerHandler, Size,
    WheelEvent, WheelHandler,
};
use std::cell::Cell;

struct ScratchGuard<'a> {
    cell: &'a Cell<RenderScratch>,
    buf: Option<RenderScratch>,
}

impl Drop for ScratchGuard<'_> {
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            self.cell.set(buf);
        }
    }
}

pub(crate) type TooltipChromeSignals = (Signal<bool>, Signal<f32>, Signal<f32>, Signal<f32>);
pub(crate) type TooltipTextSignals = (
    Signal<String>,
    Signal<Vec<TooltipItem>>,
    Signal<String>,
    Signal<String>,
);
pub(crate) type HoverCacheSignals = (Signal<Cell<Option<(usize, u32)>>>, Signal<Cell<u64>>);
pub(crate) type CoreStateSignals = (
    Signal<ChartSpec>,
    Signal<ChartDataset>,
    Signal<ViewportState>,
    Signal<InteractionState>,
    Signal<ChartTheme>,
);

#[derive(Clone, Copy)]
struct InputSignalRefs {
    core: CoreStateSignals,
    measured: Signal<Cell<Size>>,
    chrome: TooltipChromeSignals,
    texts: TooltipTextSignals,
    cache: HoverCacheSignals,
}

impl InputSignalRefs {
    fn layout(&self, size: Size) -> ComputedChartLayout {
        let (sig_spec, sig_data, sig_vp, _, _) = self.core;
        let vp = sig_vp.get_untracked();
        sig_spec.with_untracked(|spec| {
            sig_data.with_untracked(|dataset| {
                compute_chart_layout_for_viewport(spec, dataset, &vp, size)
            })
        })
    }
}
pub(crate) fn draw_data_layer_pass(
    ctx: &mut CanvasContext2D,
    size: Size,
    (sig_spec, sig_data, sig_vp, _, sig_theme): CoreStateSignals,
    sig_scratch: Signal<Cell<RenderScratch>>,
    sig_measured: Signal<Cell<Size>>,
) {
    sig_measured.with_untracked(|c| c.set(size));
    let vp = sig_vp.get();
    sig_spec.with(|spec| {
        sig_data.with(|dataset| {
            sig_theme.with(|theme| {
                sig_scratch.with_untracked(|cell| {
                    let mut guard = ScratchGuard {
                        cell,
                        buf: Some({
                            let mut s = cell.take();
                            s.clear_frame();
                            s
                        }),
                    };
                    let Some(scratch) = guard.buf.as_mut() else {
                        return;
                    };
                    let is_non_cart = has_non_cartesian(spec, dataset);
                    let layout = compute_chart_layout_for_viewport(spec, dataset, &vp, size);
                    render_axes_and_zones(ctx, spec, &layout, theme, scratch, is_non_cart);
                    render_scene_layers(
                        ctx,
                        spec,
                        dataset,
                        &vp,
                        &layout,
                        theme,
                        scratch,
                        is_non_cart,
                    );
                });
            });
        });
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "Passes borrowed frame state without allocating wrapper structs"
)]
fn render_scene_layers(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
    is_non_cart: bool,
) {
    if is_non_cart {
        render_non_cartesian_charts(ctx, spec, dataset, layout.canvas_size, theme, scratch);
        return;
    }
    render_bars_candles_heatmaps(ctx, spec, dataset, layout, theme, scratch);
    render_cartesian_lines_and_bands(ctx, spec, dataset, layout, theme, scratch);
    render_foreground_annotations(ctx, spec, layout, theme, scratch);
    if let Some(mrect) = layout.minimap_rect {
        render_minimap_navigator(ctx, spec, dataset, vp, mrect, theme);
    }
}

pub(crate) fn draw_overlay_layer_pass(
    ctx: &mut CanvasContext2D,
    size: Size,
    (sig_spec, sig_data, sig_vp, sig_inter, sig_theme): CoreStateSignals,
    sig_measured: Signal<Cell<Size>>,
) {
    sig_measured.with_untracked(|c| c.set(size));
    let vp = sig_vp.get();
    sig_inter.with(|interaction| {
        if interaction.active_hit.is_none() || interaction.cursor_px.is_none() {
            return;
        }
        sig_spec.with(|spec| {
            sig_theme.with(|theme| {
                sig_data.with_untracked(|dataset| {
                    let layout = compute_chart_layout_for_viewport(spec, dataset, &vp, size);
                    render_overlay_layer(ctx, spec, dataset, &layout, interaction, theme);
                });
            });
        });
    });
}

fn has_non_cartesian(spec: &ChartSpec, dataset: &ChartDataset) -> bool {
    spec.series.iter().any(|s| {
        s.visibility.is_visible()
            && matches!(
                dataset.get(s.id),
                Some(crate::data::SeriesData::Pie(_) | crate::data::SeriesData::Radar(_))
            )
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Builds 4 stateless closures over Copy Signal handles without Rc<RefCell>"
)]
pub(crate) fn build_input_handlers(
    sig_spec: Signal<ChartSpec>,
    sig_data: Signal<ChartDataset>,
    sig_vp: Signal<ViewportState>,
    sig_inter: Signal<InteractionState>,
    sig_theme: Signal<ChartTheme>,
    sig_measured: Signal<Cell<Size>>,
    chrome: TooltipChromeSignals,
    texts: TooltipTextSignals,
    cache: HoverCacheSignals,
) -> (PointerHandler, PointerHandler, PointerHandler, WheelHandler) {
    let refs = InputSignalRefs {
        core: (sig_spec, sig_data, sig_vp, sig_inter, sig_theme),
        measured: sig_measured,
        chrome,
        texts,
        cache,
    };
    (
        make_pointer_down_handler(refs),
        make_pointer_move_handler(refs),
        make_pointer_up_handler(refs),
        make_wheel_handler(refs),
    )
}

fn make_pointer_down_handler(r: InputSignalRefs) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        let (_, _, sig_vp, _, _) = r.core;
        if ev.click_count >= 2 {
            sig_vp.update(|vp| vp.auto_fit());
            update_zoom_badge(sig_vp, r.texts.3);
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
        sig_vp.update(|vp| {
            vp.drag_anchor = Some(ViewportDragState {
                kind: ViewportDragKind::PlotPan,
                start_px: axis_px,
                start_domain: vp.x_domain,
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
    let (_, _, sig_vp, _, _) = r.core;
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
                let center = vp.full_x_domain.min + frac * full_span;
                let span = vp.x_domain.span().min(full_span);
                let lo = (center - span * 0.5).clamp(
                    vp.full_x_domain.min,
                    (vp.full_x_domain.max - span).max(vp.full_x_domain.min),
                );
                vp.x_domain =
                    crate::scale::Domain::normalized(lo, (lo + span).min(vp.full_x_domain.max));
                vp.revision = vp.revision.wrapping_add(1);
                ViewportDragKind::MinimapMove
            }
        };
        vp.drag_anchor = Some(ViewportDragState {
            kind,
            start_px: ev.local_x,
            start_domain: vp.x_domain,
            moved: true,
        });
    });
    update_zoom_badge(sig_vp, r.texts.3);
    clear_interaction_chrome(r);
    true
}

fn make_pointer_up_handler(r: InputSignalRefs) -> PointerHandler {
    PointerHandler::new(move |ev: PointerEvent| {
        let (_, _, sig_vp, _, _) = r.core;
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
        let (_, _, sig_vp, _, _) = r.core;
        if ev.buttons == 0 && sig_vp.with_untracked(|vp| vp.drag_anchor.is_some()) {
            sig_vp.update(|vp| vp.drag_anchor = None);
        }
        let layout = r.layout(size);
        if let Some(anchor) = sig_vp.with_untracked(|vp| vp.drag_anchor) {
            match anchor.kind {
                ViewportDragKind::PlotPan => {
                    let axis_px = layout.domain_px_at([ev.local_x, ev.local_y]);
                    if anchor.moved || (axis_px - anchor.start_px).abs() >= 4.0 {
                        apply_drag_pan(r, axis_px, layout.x_range.span().abs().max(1.0));
                        return;
                    }
                }
                ViewportDragKind::MinimapMove
                | ViewportDragKind::MinimapResizeLeft
                | ViewportDragKind::MinimapResizeRight => {
                    if let Some(mrect) = layout.minimap_rect {
                        sig_vp.update(|vp| vp.apply_minimap_drag(ev.local_x, mrect.x, mrect.width));
                        update_zoom_badge(sig_vp, r.texts.3);
                        r.chrome.0.set(false);
                        r.chrome.1.set(0.0);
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
    let (_, _, sig_vp, _, _) = r.core;
    batch(move || {
        sig_vp.update(|vp| {
            if let Some(ref mut anchor) = vp.drag_anchor {
                anchor.moved = true;
            }
            vp.pan_from_anchor(axis_px, plot_span);
        });
        r.chrome.0.set(false);
        r.chrome.1.set(0.0);
    });
    update_zoom_badge(sig_vp, r.texts.3);
}

fn make_wheel_handler(r: InputSignalRefs) -> WheelHandler {
    WheelHandler::new(move |ev: WheelEvent| {
        let size = r.measured.with_untracked(|c| c.get());
        let layout = r.layout(size);
        let (_, _, sig_vp, _, _) = r.core;
        if let Some(mrect) = layout
            .minimap_rect
            .filter(|&mr| point_in_minimap([ev.local_x, ev.local_y], mr))
        {
            if ev.mods.ctrl {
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
            update_zoom_badge(sig_vp, r.texts.3);
            clear_interaction_chrome(r);
            prevent_default_wheel();
            return true;
        }
        if layout.pane_at_px(ev.local_x, ev.local_y).is_none() {
            return false;
        }
        let plot_w = layout.x_range.span().abs().max(1.0);
        if ev.delta_x.abs() > 0.01 && ev.delta_x.abs() >= ev.delta_y.abs() {
            let frac = (ev.delta_x as f64 / plot_w as f64) * 1.15;
            sig_vp.update(|vp| vp.pan_by_fraction(frac));
        } else if ev.mods.shift && ev.delta_y.abs() > 0.01 {
            let frac = (-ev.delta_y.signum() as f64) * 0.14;
            sig_vp.update(|vp| vp.pan_by_fraction(frac));
        } else {
            let frac = layout.domain_frac_at([ev.local_x, ev.local_y]);
            let zoom_factor = if ev.delta_y > 0.0 { 0.85 } else { 1.18 };
            sig_vp.update(|vp| vp.zoom_at_anchor(frac, zoom_factor));
        }
        update_zoom_badge(sig_vp, r.texts.3);
        handle_hover_move([ev.local_x, ev.local_y], size, r);
        prevent_default_wheel();
        true
    })
}

fn clear_interaction_chrome(r: InputSignalRefs) {
    let (sig_spec, sig_data, sig_vp, sig_inter, _) = r.core;
    let idle = sig_vp.with_untracked(|vp| {
        sig_spec.with_untracked(|sp| sig_data.with_untracked(|ds| format_idle_summary(sp, ds, vp)))
    });
    batch(move || {
        sig_inter.set(InteractionState::default());
        r.chrome.0.set(false);
        r.chrome.1.set(0.0);
        r.cache.0.with_untracked(|c| c.set(None));
        r.texts.2.set(idle);
    });
}

fn handle_hover_move(cursor: [f32; 2], size: Size, r: InputSignalRefs) {
    if cursor[0] < 0.0 || cursor[1] < 0.0 || cursor[0] > size.width || cursor[1] > size.height {
        clear_interaction_chrome(r);
        return;
    }
    let (sig_spec, sig_data, _, sig_inter, sig_theme) = r.core;
    let (sig_tt_vis, sig_tt_op, sig_tt_x, sig_tt_y) = r.chrome;
    let (sig_tt_title, sig_tt_items, sig_docked, _) = r.texts;
    let (sig_hover_key, sig_hover_rev) = r.cache;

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
    let (sig_spec, sig_data, sig_vp, _, sig_theme) = r.core;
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
                    dataset.revision,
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
    let bars = dataset.series.first().map_or(0, |s| s.len());
    let zoom = format_zoom_badge(vp);
    format!("{title}  |  {bars} pts  |  {zoom}")
}
