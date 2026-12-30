//! Wear OS host profile controller (`DisplayShape::Round`, rotary bezel spatial focus navigation,
//! Vulkan-first `wgpu` vs low-power `ANativeWindow` CPU partial mode, and ambient pause state).

use krui_host_api::{HostEnvPatch, HostedApp};
use krui_ui_types::{
    ColorDepthBits, DamageTrackingMode, DisplayShape, FocusableCandidate, NodeId, RootProfileAttrs,
    SpatialNavDirection, TierProfile, next_spatial_focus,
};

/// Wear OS rendering strategy selected according to screen complexity (scrolling vs static watchface).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WearRenderBackend {
    /// Vulkan `wgpu::Backends::PRIMARY` hardware pipeline for 60 FPS continuous list scrolling.
    VulkanWgpu,
    /// Low-power CPU `TinySkiaRenderer` partial-damage rendering into `ANativeWindow` for dials/AOD.
    CpuNativeWindowPartial,
}

/// Wear OS power / visibility state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WearDisplayMode {
    /// Interactive wake mode running animations and high-cadence input.
    Active,
    /// Ambient / always-on low-power mode pausing transitions and cutting frame updates.
    Ambient,
}

/// Configuration for [`WearHostState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WearHostConfig {
    /// Circular display diameter in physical pixels (e.g. `454` on Galaxy Watch / Pixel Watch).
    pub diameter_px: u32,
    /// Selected GPU (`VulkanWgpu`) or low-power CPU partial (`CpuNativeWindowPartial`) backend.
    pub render_backend: WearRenderBackend,
    /// Pause CSS transitions and `@keyframes` automatically when entering ambient mode.
    pub pause_animations_in_ambient: bool,
}

impl Default for WearHostConfig {
    fn default() -> Self {
        Self {
            diameter_px: 454,
            render_backend: WearRenderBackend::VulkanWgpu,
            pause_animations_in_ambient: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WearRuntimeState {
    display_mode: WearDisplayMode,
    focused_node: Option<NodeId>,
}

/// Stateful Wear OS smartwatch coordinator attached alongside an [`crate::AndroidSession`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WearHostState {
    config: WearHostConfig,
    runtime: WearRuntimeState,
}

impl WearHostState {
    /// Initializes Wear OS host state and configures `app` for round bezel layout & damage mode.
    pub fn new(app: &mut dyn HostedApp, config: WearHostConfig) -> Self {
        let state = Self {
            config,
            runtime: WearRuntimeState {
                display_mode: WearDisplayMode::Active,
                focused_node: None,
            },
        };
        state.sync_app_profile(app, None);
        state
    }

    /// Returns the currently active [`WearDisplayMode`].
    pub const fn display_mode(&self) -> WearDisplayMode {
        self.runtime.display_mode
    }

    /// Returns the active [`WearRenderBackend`] preference.
    pub const fn render_backend(&self) -> WearRenderBackend {
        self.config.render_backend
    }

    /// Switches between [`WearDisplayMode::Active`] and [`WearDisplayMode::Ambient`], pausing
    /// animations and reducing root motion preference during ambient mode.
    pub fn set_display_mode(&mut self, app: &mut dyn HostedApp, mode: WearDisplayMode) {
        self.runtime.display_mode = mode;
        let paused = self
            .config
            .pause_animations_in_ambient
            .then_some(mode == WearDisplayMode::Ambient);
        self.sync_app_profile(app, paused);
    }

    /// Routes a physical rotary bezel / crown detent tick (`+n` clockwise, `-n` counter-clockwise)
    /// into spatial focus selection over `candidates` and focuses the chosen node in `app`.
    pub fn on_rotary_detent(
        &mut self,
        app: &mut dyn HostedApp,
        detent_delta: i32,
        candidates: &[FocusableCandidate],
    ) -> Option<NodeId> {
        if detent_delta == 0 || candidates.is_empty() {
            return self.runtime.focused_node;
        }
        let dir = if detent_delta > 0 {
            SpatialNavDirection::Next
        } else {
            SpatialNavDirection::Prev
        };
        let steps = detent_delta.unsigned_abs().min(32);
        let mut probe = self.runtime.focused_node;
        let mut accepted = 0_u32;
        let mut consecutive_rejects = 0_usize;
        while accepted < steps && consecutive_rejects < candidates.len() {
            let Some(next_nid) = next_spatial_focus(candidates, probe, dir) else {
                break;
            };
            probe = Some(next_nid);
            if app
                .input(crate::input_translate::translate_focus_node(next_nid))
                .handled
            {
                self.runtime.focused_node = Some(next_nid);
                accepted += 1;
                consecutive_rejects = 0;
            } else {
                consecutive_rejects += 1;
            }
        }
        self.runtime.focused_node
    }

    fn sync_app_profile(&self, app: &mut dyn HostedApp, animations_paused: Option<bool>) {
        let tier = match self.config.render_backend {
            WearRenderBackend::VulkanWgpu => TierProfile::FullGpu,
            WearRenderBackend::CpuNativeWindowPartial => TierProfile::CpuKiosk,
        };
        let tracking = match self.config.render_backend {
            WearRenderBackend::VulkanWgpu => DamageTrackingMode::DirtyFlagOnly,
            WearRenderBackend::CpuNativeWindowPartial => DamageTrackingMode::BoundingRects {
                split_area_ratio_x10: 15,
                max_rects_per_commit: 6,
            },
        };
        app.configure(HostEnvPatch {
            root_profile: Some(RootProfileAttrs {
                tier,
                shape: DisplayShape::Round,
                color_depth: ColorDepthBits::Bpp24OrMore,
                reduced_motion: self.runtime.display_mode == WearDisplayMode::Ambient,
            }),
            damage_mode: Some(tracking),
            animations_paused,
            ..HostEnvPatch::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_core::{CoreApp, ElementAttrs, ElementRoleFlags, ViewTree};
    use krui_style::{CompiledStyle, LayoutRect};

    fn focusable_button(tree: &mut ViewTree) -> NodeId {
        tree.create_compiled_node(
            None,
            "button",
            ElementAttrs::default(),
            CompiledStyle::default(),
            ElementRoleFlags::BUTTON,
        )
    }

    #[test]
    fn rotary_bezel_and_ambient_mode_update_focus_and_animation_state() {
        let mut tree = ViewTree::new();
        let b0 = focusable_button(&mut tree);
        let b1 = focusable_button(&mut tree);
        let mut app = CoreApp::from_tree(tree);
        let candidates = [
            FocusableCandidate {
                node: b0,
                rect: LayoutRect {
                    x: 40.0,
                    y: 40.0,
                    width: 120.0,
                    height: 44.0,
                },
                order_hint: 0,
            },
            FocusableCandidate {
                node: b1,
                rect: LayoutRect {
                    x: 40.0,
                    y: 120.0,
                    width: 120.0,
                    height: 44.0,
                },
                order_hint: 1,
            },
        ];

        let mut wear = WearHostState::new(
            &mut app,
            WearHostConfig {
                diameter_px: 454,
                render_backend: WearRenderBackend::CpuNativeWindowPartial,
                pause_animations_in_ambient: true,
            },
        );
        assert!(matches!(
            app.tree().damage_tracking_mode(),
            DamageTrackingMode::BoundingRects { .. }
        ));
        assert!(!app.tree().animations_paused());

        assert_eq!(wear.on_rotary_detent(&mut app, 1, &candidates), Some(b0));
        assert_eq!(wear.on_rotary_detent(&mut app, 1, &candidates), Some(b1));
        assert_eq!(wear.on_rotary_detent(&mut app, -1, &candidates), Some(b0));

        wear.set_display_mode(&mut app, WearDisplayMode::Ambient);
        assert!(app.tree().animations_paused());
        wear.set_display_mode(&mut app, WearDisplayMode::Active);
        assert!(!app.tree().animations_paused());
    }

    #[test]
    fn rotary_detent_skips_rejected_candidate_and_never_returns_rejected_focus() {
        let mut tree = ViewTree::new();
        let b0 = focusable_button(&mut tree);
        let ghost = NodeId::new(99_999, 1);
        let b1 = focusable_button(&mut tree);
        let mut app = CoreApp::from_tree(tree);
        let rect = |y: f32| LayoutRect {
            x: 40.0,
            y,
            width: 120.0,
            height: 44.0,
        };
        let candidates = [
            FocusableCandidate {
                node: b0,
                rect: rect(20.0),
                order_hint: 0,
            },
            FocusableCandidate {
                node: ghost,
                rect: rect(80.0),
                order_hint: 1,
            },
            FocusableCandidate {
                node: b1,
                rect: rect(140.0),
                order_hint: 2,
            },
        ];
        let mut wear = WearHostState::new(&mut app, WearHostConfig::default());
        assert_eq!(wear.on_rotary_detent(&mut app, 1, &candidates), Some(b0));
        assert_eq!(wear.on_rotary_detent(&mut app, 1, &candidates), Some(b1));
        assert_eq!(wear.runtime.focused_node, Some(b1));

        let rejected_only = [FocusableCandidate {
            node: ghost,
            rect: rect(80.0),
            order_hint: 0,
        }];
        assert_eq!(wear.on_rotary_detent(&mut app, 1, &rejected_only), Some(b1));
    }
}
