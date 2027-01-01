//! Thread-local bridge synchronizing the active showcase theme (Material 3 / Tailwind /
//! Liquid Glass + Light/Dark) and both 3D GPU viewport handles (Page 5 Chart3D & Page 6 City3D)
//! between declarative `.htmlx` views and the native `winit` event hook.

use crate::city_mesh::CityBridgeState;
use crate::{ShowcaseRuntimeFlags, showcase_theme_from_index, showcase_theme_to_index};
use krui::charts::{
    BandStyle, Chart3dController, ChartColorPack, ChartController, ChartSpec, ChartTheme,
    ColorMap3d, PivotChartController, SeriesStyle,
};
use krui::controls::themes::BuiltInTheme;
use krui::{ColorScheme, ExternalTextureId, apply_color_alpha};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Offscreen GPU texture slot used by Page 5's embedded 3D Chart viewport.
pub const CHART3D_TEX_ID: ExternalTextureId = ExternalTextureId(7001);
/// Offscreen GPU texture slot used by Page 6's external 3D City viewport.
pub const CITY3D_TEX_ID: ExternalTextureId = ExternalTextureId(7002);

const TAILWIND_INDIGO_HUE_DEG: f32 = 264.0;

static NEXT_REG_ID: AtomicU64 = AtomicU64::new(1);

struct ActiveChartsSlot {
    reg_id: u64,
    chart: ChartController,
    pivot: PivotChartController,
}

struct ActiveViewer3dSlot {
    reg_id: u64,
    ctrl: Chart3dController,
    is_dark: Rc<Cell<bool>>,
    tex_id: ExternalTextureId,
    runtime: Arc<ShowcaseRuntimeFlags>,
}

struct ActiveCity3dSlot {
    reg_id: u64,
    state: Rc<RefCell<CityBridgeState>>,
    dirty_rev: krui::Signal<u64>,
    tex_id: ExternalTextureId,
    runtime: Arc<ShowcaseRuntimeFlags>,
}

/// Cloned handle returned to the native `winit` GPU hook while Page 5's 3D chart is mounted.
#[derive(Clone)]
pub struct ActiveViewer3dHandle {
    pub ctrl: Chart3dController,
    pub is_dark: Rc<Cell<bool>>,
    pub tex_id: ExternalTextureId,
    pub runtime: Arc<ShowcaseRuntimeFlags>,
}

/// Cloned handle returned to the native `winit` GPU hook while Page 6's 3D city is mounted.
#[derive(Clone)]
pub struct ActiveCity3dHandle {
    pub state: Rc<RefCell<CityBridgeState>>,
    pub tex_id: ExternalTextureId,
    pub runtime: Arc<ShowcaseRuntimeFlags>,
}

thread_local! {
    static ACTIVE_DARK_MODE: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_THEME_IDX: Cell<u8> = const { Cell::new(0) };
    static GPU_3D_ENABLED: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_CHARTS: RefCell<Option<ActiveChartsSlot>> = const { RefCell::new(None) };
    static ACTIVE_VIEWER3D: RefCell<Option<ActiveViewer3dSlot>> = const { RefCell::new(None) };
    static ACTIVE_CITY3D: RefCell<Option<ActiveCity3dSlot>> = const { RefCell::new(None) };
    static ACTIVE_CITY_OVERRIDE: RefCell<Option<String>> = const { RefCell::new(None) };
    static SHARED_RUNTIME: RefCell<Option<Arc<ShowcaseRuntimeFlags>>> = const { RefCell::new(None) };
}

/// Registers the shared [`ShowcaseRuntimeFlags`] instance owned by `ShowcaseApp`.
pub fn set_shared_runtime(runtime: Arc<ShowcaseRuntimeFlags>) {
    SHARED_RUNTIME.with(|slot| {
        *slot.borrow_mut() = Some(runtime);
    });
}

/// Returns the shared [`ShowcaseRuntimeFlags`] instance when mounted under `ShowcaseApp`,
/// falling back to a fresh instance for isolated component tests.
#[must_use]
pub fn shared_runtime(fallback_gpu: bool) -> Arc<ShowcaseRuntimeFlags> {
    SHARED_RUNTIME.with(|slot| {
        slot.borrow().as_ref().map_or_else(
            || Arc::new(ShowcaseRuntimeFlags::new(fallback_gpu)),
            Arc::clone,
        )
    })
}

/// Stores an optional CLI `--city-file` override read by Page 6 on mount.
pub fn set_city_file_override(path: Option<String>) {
    ACTIVE_CITY_OVERRIDE.with(|slot| {
        *slot.borrow_mut() = path;
    });
}

/// Returns the configured CLI `--city-file` override, if any.
#[must_use]
pub fn city_file_override() -> Option<String> {
    ACTIVE_CITY_OVERRIDE.with(|slot| slot.borrow().clone())
}

/// Returns a globally unique monotonic registration token preventing ABA clears on remount.
#[must_use]
pub fn next_registration_id() -> u64 {
    NEXT_REG_ID.fetch_add(1, Ordering::Relaxed)
}

/// Returns the current showcase `ColorScheme` mirrored from `MainPage`.
#[must_use]
pub fn current_scheme() -> ColorScheme {
    if ACTIVE_DARK_MODE.with(Cell::get) {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// Returns the currently selected showcase [`BuiltInTheme`].
#[must_use]
pub fn current_theme() -> BuiltInTheme {
    showcase_theme_from_index(ACTIVE_THEME_IDX.with(Cell::get))
}

/// Derives matching `(ChartTheme, ColorMap3d, effective_scheme)` for a main showcase theme.
#[must_use]
pub fn chart_theme_for(
    theme: BuiltInTheme,
    scheme: ColorScheme,
) -> (ChartTheme, ColorMap3d, ColorScheme) {
    let (pack, cmap, eff_scheme) = match theme {
        BuiltInTheme::Material3Expressive => (ChartColorPack::Violet, ColorMap3d::Plasma, scheme),
        BuiltInTheme::TailwindCss => (
            ChartColorPack::CustomHue(TAILWIND_INDIGO_HUE_DEG),
            ColorMap3d::Viridis,
            scheme,
        ),
        BuiltInTheme::LiquidGlass => (ChartColorPack::Cyan, ColorMap3d::Ocean, ColorScheme::Dark),
    };
    (
        ChartTheme::from_color_pack(pack, eff_scheme),
        cmap,
        eff_scheme,
    )
}

/// Returns the active derived `(ChartTheme, ColorMap3d, effective_scheme)`.
#[must_use]
pub fn current_chart_theme() -> (ChartTheme, ColorMap3d, ColorScheme) {
    chart_theme_for(current_theme(), current_scheme())
}

/// Updates theme-dependent `Band` and `Heatmap` colors inside `spec` in place.
pub fn refresh_chart_spec_theme_colors(spec: &mut ChartSpec, theme: &ChartTheme) {
    let accent = theme.series_color(0);
    for s in &mut spec.series {
        match &mut s.style {
            SeriesStyle::Band(band) => {
                *band = BandStyle {
                    fill: apply_color_alpha(accent, 0.14),
                    stroke: Some(apply_color_alpha(accent, 0.55)),
                    stroke_width: band.stroke_width,
                };
            }
            SeriesStyle::Heatmap(hm) => {
                hm.low_color = theme.series_color(5);
                hm.mid_color = theme.series_color(3);
                hm.high_color = theme.series_color(1);
            }
            _ => {}
        }
    }
}

/// Records whether desktop `wgpu` 3D rendering is enabled for newly mounted 3D viewports.
pub fn set_gpu_3d_enabled(enabled: bool) {
    GPU_3D_ENABLED.with(|c| c.set(enabled));
}

/// Returns whether desktop `wgpu` 3D rendering is currently enabled.
#[must_use]
pub fn gpu_3d_enabled() -> bool {
    GPU_3D_ENABLED.with(Cell::get)
}

/// Registers the mounted Page 5 2D/Pivot controllers for live theme synchronization.
pub fn register_charts(reg_id: u64, chart: ChartController, pivot: PivotChartController) {
    ACTIVE_CHARTS.with(|slot| {
        *slot.borrow_mut() = Some(ActiveChartsSlot {
            reg_id,
            chart,
            pivot,
        });
    });
}

/// Clears the Page 5 2D/Pivot slot only if it still belongs to `reg_id`.
pub fn unregister_charts(reg_id: u64) {
    let dropped = ACTIVE_CHARTS.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|s| s.reg_id == reg_id) {
            guard.take()
        } else {
            None
        }
    });
    drop(dropped);
}

/// Registers the mounted Page 5 3D chart controller for theme sync and native GPU rendering.
pub fn register_viewer3d(
    reg_id: u64,
    ctrl: Chart3dController,
    is_dark: Rc<Cell<bool>>,
    tex_id: ExternalTextureId,
    runtime: Arc<ShowcaseRuntimeFlags>,
) {
    ACTIVE_VIEWER3D.with(|slot| {
        *slot.borrow_mut() = Some(ActiveViewer3dSlot {
            reg_id,
            ctrl,
            is_dark,
            tex_id,
            runtime,
        });
    });
}

/// Clears the Page 5 3D chart slot only if it still belongs to `reg_id`.
pub fn unregister_viewer3d(reg_id: u64) {
    let dropped = ACTIVE_VIEWER3D.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|s| s.reg_id == reg_id) {
            guard.take()
        } else {
            None
        }
    });
    drop(dropped);
}

/// Returns a cloned handle to the currently mounted Page 5 3D chart controller, if any.
#[must_use]
pub fn active_viewer3d() -> Option<ActiveViewer3dHandle> {
    ACTIVE_VIEWER3D.with(|slot| {
        slot.borrow().as_ref().map(|s| ActiveViewer3dHandle {
            ctrl: s.ctrl.clone(),
            is_dark: Rc::clone(&s.is_dark),
            tex_id: s.tex_id,
            runtime: Arc::clone(&s.runtime),
        })
    })
}

/// Registers the mounted Page 6 external 3D city viewer state for GPU rendering.
pub fn register_city3d(
    reg_id: u64,
    state: Rc<RefCell<CityBridgeState>>,
    dirty_rev: krui::Signal<u64>,
    tex_id: ExternalTextureId,
    runtime: Arc<ShowcaseRuntimeFlags>,
) {
    ACTIVE_CITY3D.with(|slot| {
        *slot.borrow_mut() = Some(ActiveCity3dSlot {
            reg_id,
            state,
            dirty_rev,
            tex_id,
            runtime,
        });
    });
}

/// Clears the Page 6 3D city slot only if it still belongs to `reg_id`.
pub fn unregister_city3d(reg_id: u64) {
    let dropped = ACTIVE_CITY3D.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|s| s.reg_id == reg_id) {
            guard.take()
        } else {
            None
        }
    });
    drop(dropped);
}

/// Returns a cloned handle to the currently mounted Page 6 3D city state, if any.
#[must_use]
pub fn active_city3d() -> Option<ActiveCity3dHandle> {
    ACTIVE_CITY3D.with(|slot| {
        slot.borrow().as_ref().map(|s| ActiveCity3dHandle {
            state: Rc::clone(&s.state),
            tex_id: s.tex_id,
            runtime: Arc::clone(&s.runtime),
        })
    })
}

/// Propagates showcase theme and Light/Dark scheme updates to all mounted charts and 3D views.
pub fn sync_showcase_theme(theme: BuiltInTheme, scheme: ColorScheme) {
    let theme_idx = showcase_theme_to_index(theme);
    ACTIVE_THEME_IDX.with(|c| c.set(theme_idx));
    ACTIVE_DARK_MODE.with(|c| c.set(scheme == ColorScheme::Dark));
    let (chart_theme, _cmap, eff_scheme) = chart_theme_for(theme, scheme);
    let eff_dark = eff_scheme == ColorScheme::Dark;

    ACTIVE_CHARTS.with(|slot| {
        if let Some(active) = slot.borrow().as_ref() {
            active.chart.apply_chart_theme(chart_theme);
            active
                .chart
                .spec
                .update(|sp| refresh_chart_spec_theme_colors(sp, &chart_theme));
            active.pivot.apply_chart_theme(chart_theme);
        }
    });
    ACTIVE_VIEWER3D.with(|slot| {
        if let Some(active) = slot.borrow().as_ref() {
            active.ctrl.apply_chart_theme(chart_theme);
            active.is_dark.set(eff_dark);
        }
    });
    ACTIVE_CITY3D.with(|slot| {
        if let Some(active) = slot.borrow().as_ref() {
            let mut st = active.state.borrow_mut();
            st.theme_idx = theme_idx;
            st.scheme = eff_scheme;
            drop(st);
            active.dirty_rev.update(|v| *v = v.wrapping_add(1));
        }
    });
}

/// Convenience helper preserving Light/Dark scheme sync with the currently active showcase theme.
pub fn sync_color_scheme(scheme: ColorScheme) {
    sync_showcase_theme(current_theme(), scheme);
}
