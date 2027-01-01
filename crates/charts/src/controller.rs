//! High-level data-oriented [`ChartController`] uniting 3-layer Data, Overlay, and Chrome UI.

use crate::controller_runtime::{
    CoreStateSignals, HoverCacheSignals, InputSignalRefs, TooltipChromeSignals, TooltipTextSignals,
    build_input_handlers, draw_data_layer_pass, draw_overlay_layer_pass, format_idle_summary,
    format_zoom_badge,
};
use crate::data::ChartDataset;
use crate::ids::{MinimapMode, SeriesId, ThemePresetKind};
use crate::pane::ChartSpec;
use crate::scale::Domain;
use crate::scratch::RenderScratch;
use crate::theme::ChartTheme;
use crate::tooltip::{LegendItem, TooltipItem, build_legend_items};
use crate::viewport::{InteractionState, ViewportState, compute_full_x_domain};
use krui_signals::{Signal, batch};
use krui_style::ColorScheme;
use krui_ui_types::{CanvasDraw, PointerHandler, Size, WheelHandler};
use std::cell::Cell;

/// Pure-Rust interactive chart controller (`0` `Rc<RefCell>`, `0` `Arc<Mutex>`, `0` `Box<dyn>` hot-path).
#[derive(Clone)]
pub struct ChartController {
    /// Active chart pane/axis/series layout specification.
    pub spec: Signal<ChartSpec>,
    /// Columnar SoA data storage with monotonic `revision`.
    pub dataset: Signal<ChartDataset>,
    /// Shared X viewport domain & drag-pan anchor.
    pub viewport: Signal<ViewportState>,
    /// High-frequency crosshair & active hover result.
    pub interaction: Signal<InteractionState>,
    /// Active chart theme tokens.
    pub theme: Signal<ChartTheme>,
    /// Pre-built Data Layer `<canvas draw={...}>` callback.
    pub data_draw: CanvasDraw,
    /// Pre-built transparent 120fps Overlay Layer `<canvas draw={...}>` callback.
    pub overlay_draw: CanvasDraw,
    /// Pre-built pointer press handler (double-click fits viewport; drag pans).
    pub on_pointer_down: PointerHandler,
    /// Pre-built pointer move handler (updates crosshair, halo, and floating tooltip).
    pub on_pointer_move: PointerHandler,
    /// Pre-built pointer release handler.
    pub on_pointer_up: PointerHandler,
    /// Pre-built wheel zoom handler anchored cleanly at cursor X.
    pub on_wheel: WheelHandler,
    /// Clickable Chrome legend pills.
    pub legend_items: Signal<Vec<LegendItem>>,
    /// Floating tooltip visibility (`true` while hovering with `Floating` or `Both`).
    pub tooltip_visible: Signal<bool>,
    /// Paint Fast-Path tooltip opacity (`0.0` or `1.0`).
    pub tooltip_opacity: Signal<f32>,
    /// Paint Fast-Path tooltip X offset in logical pixels.
    pub tooltip_x: Signal<f32>,
    /// Paint Fast-Path tooltip Y offset in logical pixels.
    pub tooltip_y: Signal<f32>,
    /// Chrome tooltip header string (updated only on hover index change).
    pub tooltip_title: Signal<String>,
    /// Chrome tooltip series rows (updated only on hover index change).
    pub tooltip_items: Signal<Vec<TooltipItem>>,
    /// Fixed Docked summary readout bar string (`tabular-nums`).
    pub docked_summary: Signal<String>,
    /// Compact status badge (`Zoom % · visible count`).
    pub viewport_status: Signal<String>,
    scratch: Signal<Cell<RenderScratch>>,
    measured_size: Signal<Cell<Size>>,
    last_hover_key: Signal<Cell<Option<(usize, u32)>>>,
    last_hover_rev: Signal<Cell<u64>>,
}

impl ChartController {
    /// Creates a new [`ChartController`] wired to 3-layer Data / Overlay / Chrome reactivity.
    pub fn new(spec: ChartSpec, dataset: ChartDataset, theme: ChartTheme) -> Self {
        let mut vp = ViewportState::default();
        let full_x = compute_full_x_domain(&spec.series, &dataset, &spec.x_categories);
        vp.sync_full_domain(full_x);

        let initial_legend = build_legend_items(&spec, &theme);
        let initial_summary = format_idle_summary(&spec, &dataset, &vp);

        let sig_spec = Signal::new(spec);
        let sig_data = Signal::new(dataset);
        let sig_vp = Signal::new(vp);
        let sig_inter = Signal::new(InteractionState::default());
        let sig_theme = Signal::new(theme);
        let sig_scratch = Signal::new(Cell::new(RenderScratch::default()));
        let sig_measured = Signal::new(Cell::new(Size::new(640.0, 360.0)));
        let sig_legend = Signal::new(initial_legend);
        let sig_tt_vis = Signal::new(false);
        let sig_tt_op = Signal::new(0.0_f32);
        let sig_tt_x = Signal::new(0.0_f32);
        let sig_tt_y = Signal::new(0.0_f32);
        let sig_tt_title = Signal::new(String::new());
        let sig_tt_items = Signal::new(Vec::new());
        let sig_docked = Signal::new(initial_summary);
        let sig_vp_status = Signal::new("Zoom 100%".to_string());
        let sig_hover_key = Signal::new(Cell::new(None));
        let sig_hover_rev = Signal::new(Cell::new(0_u64));

        let (data_draw, overlay_draw) = build_layer_draws(LayerSignals {
            spec: sig_spec,
            dataset: sig_data,
            viewport: sig_vp,
            interaction: sig_inter,
            theme: sig_theme,
            scratch: sig_scratch,
            measured: sig_measured,
        });
        let (on_pointer_down, on_pointer_move, on_pointer_up, on_wheel) =
            build_input_handlers(InputSignalRefs {
                core: CoreStateSignals {
                    spec: sig_spec,
                    dataset: sig_data,
                    viewport: sig_vp,
                    interaction: sig_inter,
                    theme: sig_theme,
                },
                measured: sig_measured,
                chrome: TooltipChromeSignals {
                    visible: sig_tt_vis,
                    opacity: sig_tt_op,
                    x: sig_tt_x,
                    y: sig_tt_y,
                },
                texts: TooltipTextSignals {
                    title: sig_tt_title,
                    items: sig_tt_items,
                    docked_summary: sig_docked,
                    viewport_status: sig_vp_status,
                },
                cache: HoverCacheSignals {
                    key: sig_hover_key,
                    rev: sig_hover_rev,
                },
            });

        Self {
            spec: sig_spec,
            dataset: sig_data,
            viewport: sig_vp,
            interaction: sig_inter,
            theme: sig_theme,
            data_draw,
            overlay_draw,
            on_pointer_down,
            on_pointer_move,
            on_pointer_up,
            on_wheel,
            legend_items: sig_legend,
            tooltip_visible: sig_tt_vis,
            tooltip_opacity: sig_tt_op,
            tooltip_x: sig_tt_x,
            tooltip_y: sig_tt_y,
            tooltip_title: sig_tt_title,
            tooltip_items: sig_tt_items,
            docked_summary: sig_docked,
            viewport_status: sig_vp_status,
            scratch: sig_scratch,
            measured_size: sig_measured,
            last_hover_key: sig_hover_key,
            last_hover_rev: sig_hover_rev,
        }
    }

    /// Replaces the active `ChartSpec` and `ChartDataset`, preserving or resetting viewport bounds.
    pub fn set_model(&self, spec: ChartSpec, dataset: ChartDataset, reset_zoom: bool) {
        let full_x = compute_full_x_domain(&spec.series, &dataset, &spec.x_categories);
        let theme = self.theme.get_untracked();
        let legend = build_legend_items(&spec, &theme);
        let this = self.clone();
        batch(move || {
            this.spec.set(spec);
            this.dataset.set(dataset);
            this.viewport.update(|vp| {
                if reset_zoom {
                    vp.initialized = false;
                }
                vp.sync_full_domain(full_x);
            });
            this.legend_items.set(legend);
            this.interaction.set(InteractionState::default());
            this.tooltip_visible.set(false);
            this.tooltip_opacity.set(0.0);
            this.last_hover_key.with_untracked(|c| c.set(None));
            this.last_hover_rev.with_untracked(|c| c.set(0));
        });
        self.refresh_status_strings();
    }

    /// Mutates the live dataset in-place (e.g., live tick append/update) and updates viewport/readout.
    pub fn update_dataset(&self, f: impl FnOnce(&mut ChartDataset)) {
        self.dataset.update(f);
        let spec = self.spec.get_untracked();
        let full_x = self
            .dataset
            .with_untracked(|d| compute_full_x_domain(&spec.series, d, &spec.x_categories));
        self.viewport.update(|vp| vp.sync_full_domain(full_x));
        self.refresh_status_strings();
    }

    /// Toggles visibility of series slot `series_id` from a legend button click.
    pub fn toggle_series(&self, series_id: u32) {
        let target = SeriesId::new(series_id);
        self.spec.update(|sp| {
            for s in &mut sp.series {
                if s.id == target {
                    s.visibility = s.visibility.toggled();
                }
            }
        });
        let legend = self
            .spec
            .with_untracked(|sp| self.theme.with_untracked(|t| build_legend_items(sp, t)));
        self.last_hover_key.with_untracked(|c| c.set(None));
        self.legend_items.set(legend);
    }

    /// Switches chart theme preset cleanly.
    pub fn apply_chart_theme_preset(&self, preset: ThemePresetKind) {
        self.apply_chart_theme(ChartTheme::from_preset(preset));
    }

    /// Switches active `ChartTheme` and refreshes legend swatch colors.
    pub fn apply_chart_theme(&self, next: ChartTheme) {
        self.theme.set(next);
        let legend = self.spec.with_untracked(|sp| build_legend_items(sp, &next));
        self.last_hover_key.with_untracked(|c| c.set(None));
        self.legend_items.set(legend);
    }

    /// Synchronizes light/dark base theme automatically with KRui `ColorScheme`.
    pub fn sync_color_scheme(&self, scheme: ColorScheme) {
        let cur = self.theme.get_untracked();
        let next =
            ChartTheme::from_color_scheme(scheme).with_market_convention(cur.financial.convention);
        self.apply_chart_theme(next);
    }

    /// Updates visible X domain explicitly and refreshes zoom badge & docked summary.
    pub fn set_x_domain(&self, domain: Domain) {
        self.viewport.update(|vp| {
            vp.x_domain = domain;
            vp.initialized = true;
            vp.drag_anchor = None;
            vp.revision = vp.revision.wrapping_add(1);
        });
        self.refresh_status_strings();
    }

    /// Clears active crosshair, hover cache, and floating tooltip visibility.
    pub fn clear_hover(&self) {
        let this = self.clone();
        batch(move || {
            this.interaction.set(InteractionState::default());
            this.tooltip_visible.set(false);
            this.tooltip_opacity.set(0.0);
            this.last_hover_key.with_untracked(|c| c.set(None));
        });
        self.refresh_status_strings();
    }

    /// Resets X viewport to show 100% of data.
    pub fn reset_zoom(&self) {
        self.viewport.update(|vp| vp.auto_fit());
        self.clear_hover();
    }

    /// Steps a smooth horizontal zoom in or out around canvas center (`factor < 1.0` zooms in).
    pub fn zoom_center(&self, factor: f64) {
        self.viewport.update(|vp| vp.zoom_at_anchor(0.5, factor));
        self.refresh_status_strings();
    }

    /// Configures overview minimap visibility (`Hidden`, `AutoWhenZoomed`, or `Always`).
    pub fn set_minimap_mode(&self, mode: MinimapMode) {
        self.spec.update(|s| s.minimap = mode);
        self.refresh_status_strings();
    }

    /// Pans the visible X domain horizontally by `frac_of_visible` (`+` right, `-` left).
    pub fn pan_by_fraction(&self, frac_of_visible: f64) {
        self.viewport
            .update(|vp| vp.pan_by_fraction(frac_of_visible));
        self.clear_hover();
    }

    fn refresh_status_strings(&self) {
        let vp = self.viewport.get_untracked();
        self.viewport_status.set(format_zoom_badge(&vp));
        let docked = self.spec.with_untracked(|sp| {
            self.dataset
                .with_untracked(|d| format_idle_summary(sp, d, &vp))
        });
        if self.interaction.with_untracked(|i| i.active_hit.is_none()) {
            self.docked_summary.set(docked);
        }
    }

    /// Returns the measured stage logical size updated by the Data Layer.
    pub fn measured_size(&self) -> Size {
        self.measured_size.with_untracked(|c| c.get())
    }

    /// Returns the sum of geometry `RenderScratch` capacities retained across frames.
    pub fn scratch_capacity_total(&self) -> usize {
        self.scratch.with_untracked(|c| {
            let s = c.take();
            let cap = s.points.capacity()
                + s.aux_points.capacity()
                + s.lower_points.capacity()
                + s.ohlc_buckets.capacity()
                + s.poly_runs.capacity();
            c.set(s);
            cap
        })
    }

    /// Helper directly invoking Data Layer drawing inside tests with zero GUI window required.
    pub fn render_data_for_test(&self, size: Size) -> krui_ui_types::CanvasContext2D {
        let mut ctx = krui_ui_types::CanvasContext2D::with_size(size.width, size.height);
        self.data_draw.draw(&mut ctx, size);
        ctx
    }

    /// Helper directly invoking Overlay Layer drawing inside tests.
    pub fn render_overlay_for_test(&self, size: Size) -> krui_ui_types::CanvasContext2D {
        let mut ctx = krui_ui_types::CanvasContext2D::with_size(size.width, size.height);
        self.overlay_draw.draw(&mut ctx, size);
        ctx
    }
}

struct LayerSignals {
    spec: Signal<ChartSpec>,
    dataset: Signal<ChartDataset>,
    viewport: Signal<ViewportState>,
    interaction: Signal<InteractionState>,
    theme: Signal<ChartTheme>,
    scratch: Signal<Cell<RenderScratch>>,
    measured: Signal<Cell<Size>>,
}

fn build_layer_draws(s: LayerSignals) -> (CanvasDraw, CanvasDraw) {
    let LayerSignals {
        spec,
        dataset,
        viewport,
        interaction,
        theme,
        scratch,
        measured,
    } = s;
    let data_draw = CanvasDraw::new(move |ctx, size| {
        draw_data_layer_pass(
            ctx,
            size,
            CoreStateSignals {
                spec,
                dataset,
                viewport,
                interaction,
                theme,
            },
            scratch,
            measured,
        );
    });
    let overlay_draw = CanvasDraw::new(move |ctx, size| {
        draw_overlay_layer_pass(
            ctx,
            size,
            CoreStateSignals {
                spec,
                dataset,
                viewport,
                interaction,
                theme,
            },
            measured,
        );
    });
    (data_draw, overlay_draw)
}
