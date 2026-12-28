//! Render pass execution and interactive pointer/wheel handler builders for [`super::ChartController`].

use crate::data::ChartDataset;
use crate::pane::{ChartSpec, ComputedChartLayout, compute_chart_layout_for_viewport};
use crate::render_axes::{render_axes_and_zones, render_foreground_annotations};
use crate::render_bars_candles::render_bars_candles_heatmaps;
use crate::render_cartesian::render_cartesian_lines_and_bands;
use crate::render_minimap::render_minimap_navigator;
use crate::render_non_cartesian::render_non_cartesian_charts;
use crate::render_overlay::render_overlay_layer;
use crate::scratch::RenderScratch;
use crate::theme::ChartTheme;
use crate::tooltip::TooltipItem;
use crate::viewport::{InteractionState, ViewportState};
use krui_signals::Signal;
use krui_ui_types::{CanvasContext2D, Size};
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
pub(crate) struct InputSignalRefs {
    pub(crate) core: CoreStateSignals,
    pub(crate) measured: Signal<Cell<Size>>,
    pub(crate) chrome: TooltipChromeSignals,
    pub(crate) texts: TooltipTextSignals,
    pub(crate) cache: HoverCacheSignals,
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
                    render_axes_and_zones(ctx, spec, &layout, theme, is_non_cart);
                    render_scene_layers(
                        ctx,
                        &SceneLayerInput {
                            spec,
                            dataset,
                            vp: &vp,
                            layout: &layout,
                            theme,
                            is_non_cart,
                        },
                        scratch,
                    );
                });
            });
        });
    });
}

struct SceneLayerInput<'a> {
    spec: &'a ChartSpec,
    dataset: &'a ChartDataset,
    vp: &'a ViewportState,
    layout: &'a ComputedChartLayout,
    theme: &'a ChartTheme,
    is_non_cart: bool,
}

fn render_scene_layers(
    ctx: &mut CanvasContext2D,
    input: &SceneLayerInput<'_>,
    scratch: &mut RenderScratch,
) {
    let SceneLayerInput {
        spec,
        dataset,
        vp,
        layout,
        theme,
        is_non_cart,
    } = *input;
    if is_non_cart {
        render_non_cartesian_charts(ctx, spec, dataset, layout.canvas_size, theme);
        return;
    }
    render_bars_candles_heatmaps(ctx, spec, dataset, layout, theme, scratch);
    render_cartesian_lines_and_bands(ctx, spec, dataset, layout, theme, scratch);
    render_foreground_annotations(ctx, spec, layout, theme);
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

pub(super) fn has_non_cartesian(spec: &ChartSpec, dataset: &ChartDataset) -> bool {
    spec.series.iter().any(|s| {
        s.visibility.is_visible()
            && matches!(
                dataset.get(s.id),
                Some(crate::data::SeriesData::Pie(_) | crate::data::SeriesData::Radar(_))
            )
    })
}

mod interaction;
pub(crate) use self::interaction::{build_input_handlers, format_idle_summary, format_zoom_badge};
