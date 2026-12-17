//! Track 2 `#[component(manual)]` frame driver owning `#[on_frame]` animations cleanly outside `#[state_holder]`.

use crate::features::ShowcaseRuntimeBridge;
use crate::orbit_camera::advance_turntable_yaw;
use crate::services::{ChartDemoTab, ShowcasePage, ShowcaseServices};
use krui::{component, on_frame};
use std::cell::Cell;
use std::rc::Rc;

const MIN_FRAME_DT_SECS: f32 = 0.0005;
const MAX_FRAME_DT_SECS: f32 = 0.05;
const STOCK_LIVE_INTERVAL_SECS: f32 = 0.26;

/// `#[component]` driving per-frame 3D turntable, live chart streaming, and 3D chart animation via `#[on_frame]`.
#[component(manual)]
#[derive(Clone)]
pub struct ShowcaseFrameDriver {
    #[prop]
    pub services: ShowcaseServices,
    #[prop]
    pub bridge: ShowcaseRuntimeBridge,
    live_accum: Rc<Cell<f32>>,
}

#[component]
impl ShowcaseFrameDriver {
    /// Advances active 3D viewport or live chart animations on each frame tick.
    #[on_frame]
    pub fn tick(&self, dt_secs: f32) -> bool {
        if self.services.shell.animations_paused() || !dt_secs.is_finite() {
            return false;
        }
        let dt = dt_secs.clamp(MIN_FRAME_DT_SECS, MAX_FRAME_DT_SECS);
        match self.services.shell.page() {
            ShowcasePage::Viewport3d => {
                if !self.bridge.is_viewport_spinning() {
                    return false;
                }
                self.bridge
                    .update_viewport_yaw(|y| advance_turntable_yaw(y, dt))
            }
            ShowcasePage::Charts => self.tick_charts_frame(dt),
            ShowcasePage::Components => false,
        }
    }
}

impl ShowcaseFrameDriver {
    /// Creates a [`ShowcaseFrameDriver`] bound to `services` and `bridge`.
    #[must_use]
    pub fn new(services: ShowcaseServices, bridge: ShowcaseRuntimeBridge) -> Self {
        Self {
            services,
            bridge,
            live_accum: Rc::new(Cell::new(0.0)),
        }
    }

    /// Returns `true` when the active page has running 120Hz frame animations.
    #[must_use]
    pub fn has_active_animations(&self) -> bool {
        if self.services.shell.animations_paused() {
            return false;
        }
        match self.services.shell.page() {
            ShowcasePage::Viewport3d => self.bridge.is_viewport_spinning(),
            ShowcasePage::Charts => self.has_chart_animations(),
            ShowcasePage::Components => false,
        }
    }

    fn tick_charts_frame(&self, dt: f32) -> bool {
        match self.services.shell.active_chart_tab() {
            ChartDemoTab::Stock50k => {
                if !self.bridge.is_stock_live_streaming() {
                    return false;
                }
                let next_acc = self.live_accum.get() + dt;
                if next_acc >= STOCK_LIVE_INTERVAL_SECS {
                    self.live_accum.set(next_acc - STOCK_LIVE_INTERVAL_SECS);
                    let _ = self.services.charts.push_stock_tick();
                    krui::poll_async_tasks();
                    true
                } else {
                    self.live_accum.set(next_acc);
                    false
                }
            }
            ChartDemoTab::Charts3d => self
                .bridge
                .chart3d_controller()
                .is_some_and(|ctrl| ctrl.tick_animation(dt)),
            ChartDemoTab::StylePacks | ChartDemoTab::BiPivot => false,
        }
    }

    fn has_chart_animations(&self) -> bool {
        match self.services.shell.active_chart_tab() {
            ChartDemoTab::Stock50k => self.bridge.is_stock_live_streaming(),
            ChartDemoTab::Charts3d => self.bridge.chart3d_controller().is_some_and(|ctrl| {
                ctrl.auto_orbit.get_untracked() || ctrl.live_wave.get_untracked()
            }),
            ChartDemoTab::StylePacks | ChartDemoTab::BiPivot => false,
        }
    }
}
