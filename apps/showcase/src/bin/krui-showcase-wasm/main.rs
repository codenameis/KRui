//! Cross-platform WebAssembly showcase entry point (`krui-showcase-wasm`).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub(crate) use krui_showcase::{features, frame_driver, services};

#[cfg(all(
    target_arch = "wasm32",
    feature = "native-engine",
    not(feature = "web-dom")
))]
mod wasm_browser_host;

#[cfg(all(target_arch = "wasm32", feature = "web-dom"))]
mod web_dom_host;

#[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
mod web_viewport3d;

#[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
mod web_charts3d;

#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "native-engine"),
    all(
        target_arch = "wasm32",
        feature = "native-engine",
        not(feature = "web-dom")
    )
))]
mod native_impl;

#[cfg(any(
    all(target_arch = "wasm32", feature = "web-dom"),
    all(
        not(target_arch = "wasm32"),
        feature = "web-dom",
        not(feature = "native-engine")
    )
))]
mod web_dom_impl {
    use super::features::{showcase_root_element, ShowcaseRuntimeBridge};
    use super::frame_driver::ShowcaseFrameDriver;
    use super::services::ShowcaseServices;
    use krui::{poll_async_tasks, AsyncWatch, Effect, FrameClock, ReactiveSession, ViewTree};

    #[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
    type Charts3dHandle = super::web_charts3d::WebCharts3dHandle;
    #[cfg(not(all(target_arch = "wasm32", feature = "web-gpu-3d")))]
    type Charts3dHandle = ();

    /// Native Browser DOM showcase host mounting [`ShowcaseRoot`] into `#krui-root`.
    pub struct WasmShowcaseHost {
        pub(super) reactive_session: ReactiveSession,
        clock: FrameClock,
        tree: ViewTree,
        services: ShowcaseServices,
        bridge: ShowcaseRuntimeBridge,
        frame_driver: ShowcaseFrameDriver,
        #[cfg_attr(
            not(all(target_arch = "wasm32", feature = "web-gpu-3d")),
            expect(
                dead_code,
                reason = "Empty marker field keeps non-GPU web builds uniform with web-gpu-3d"
            )
        )]
        charts_3d: Charts3dHandle,
    }

    impl Default for WasmShowcaseHost {
        fn default() -> Self {
            Self::new()
        }
    }

    fn install_dom_shell_effects(tree: &ViewTree, services: &ShowcaseServices) {
        let scheme_watch = AsyncWatch::from_stream(
            services.shell.color_scheme_mode(),
            services.shell.subscribe_color_scheme(),
        );
        let paused_watch = AsyncWatch::from_stream(
            services.shell.animations_paused(),
            services.shell.subscribe_animations_paused(),
        );
        let tree_scheme = tree.clone();
        let _ = Effect::new(move || {
            tree_scheme
                .clone()
                .set_color_scheme_preference(scheme_watch.get().preference());
        });
        let tree_pause = tree.clone();
        let _ = Effect::new(move || {
            tree_pause.clone().set_animations_paused(paused_watch.get());
        });
    }

    impl WasmShowcaseHost {
        /// Mounts [`ShowcaseRoot`] and connects reactive color-scheme, motion, and 3D hooks.
        pub fn new() -> Self {
            let reactive_session = ReactiveSession::new();
            let (clock, tree, services, bridge, frame_driver, charts_3d) =
                reactive_session.enter(|| {
                    let clock = FrameClock::new();
                    let mut tree = ViewTree::new();
                    let services = ShowcaseServices::new_in_memory();
                    let bridge = ShowcaseRuntimeBridge::new();
                    let frame_driver = ShowcaseFrameDriver::new(services.clone(), bridge.clone());
                    #[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
                    super::web_viewport3d::register(&mut tree, &bridge);
                    #[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
                    let charts_3d: Charts3dHandle =
                        super::web_charts3d::register(&mut tree, &bridge);
                    #[cfg(not(all(target_arch = "wasm32", feature = "web-gpu-3d")))]
                    let charts_3d: Charts3dHandle = ();
                    let (srv_view, br_view) = (services.clone(), bridge.clone());
                    tree.mount_with(move || showcase_root_element(srv_view, br_view));
                    install_dom_shell_effects(&tree, &services);
                    poll_async_tasks();
                    (clock, tree, services, bridge, frame_driver, charts_3d)
                });
            Self {
                reactive_session,
                clock,
                tree,
                services,
                bridge,
                frame_driver,
                charts_3d,
            }
        }

        /// Returns a reference to [`ViewTree`] (`WebDomTree`).
        pub fn tree(&self) -> &ViewTree {
            &self.tree
        }

        /// Returns shared [`ShowcaseServices`].
        pub fn services(&self) -> &ShowcaseServices {
            &self.services
        }

        /// Returns shared [`ShowcaseRuntimeBridge`].
        pub fn bridge(&self) -> &ShowcaseRuntimeBridge {
            &self.bridge
        }

        /// Executes `f` within this host's isolated [`ReactiveSession`].
        pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
            self.reactive_session.enter(f)
        }

        /// Returns `true` when reactive springs, 3D turntable, or live chart streaming need frames.
        pub fn needs_spin_tick(&self) -> bool {
            self.reactive_session.enter(|| {
                self.clock.has_active_animations() || self.frame_driver.has_active_animations()
            })
        }

        /// Advances reactive frame clocks, 3D turntable, or live chart streaming by `dt_secs`.
        pub fn tick(&mut self, dt_secs: f32) -> bool {
            self.reactive_session.enter(|| {
                poll_async_tasks();
                self.clock.tick(dt_secs);
                let _ = self.frame_driver.tick(dt_secs);
                poll_async_tasks();
                #[cfg(all(target_arch = "wasm32", feature = "web-gpu-3d"))]
                self.charts_3d.flush_if_dirty(&self.bridge);
                self.tree.flush_dirty_canvases();
            });
            self.needs_spin_tick()
        }
    }
}

#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "native-engine"),
    all(
        target_arch = "wasm32",
        feature = "native-engine",
        not(feature = "web-dom")
    )
))]
pub use native_impl::{WasmShowcaseHost, DEFAULT_HEIGHT, DEFAULT_WIDTH, FRAME_DT_SECONDS};
#[cfg(any(
    all(target_arch = "wasm32", feature = "web-dom"),
    all(
        not(target_arch = "wasm32"),
        feature = "web-dom",
        not(feature = "native-engine")
    )
))]
pub use web_dom_impl::WasmShowcaseHost;

fn main() {
    #[cfg(all(target_arch = "wasm32", feature = "web-dom"))]
    web_dom_host::run_browser_showcase();
    #[cfg(all(
        target_arch = "wasm32",
        feature = "native-engine",
        not(feature = "web-dom")
    ))]
    wasm_browser_host::launch_browser_showcase();
}

#[cfg(all(
    test,
    any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    )
))]
mod mock_wake;

#[cfg(test)]
mod tests {
    use super::WasmShowcaseHost;
    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-engine"),
        all(
            target_arch = "wasm32",
            feature = "native-engine",
            not(feature = "web-dom")
        )
    ))]
    use super::{DEFAULT_HEIGHT, DEFAULT_WIDTH, FRAME_DT_SECONDS};

    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-engine"),
        all(
            target_arch = "wasm32",
            feature = "native-engine",
            not(feature = "web-dom")
        )
    ))]
    #[test]
    fn wasm_showcase_mounts_renders_and_switches_pure_css_themes_with_zero_relayout() {
        use super::services::{ColorSchemeMode, ComponentCategory, ThemePack};

        let mut host = WasmShowcaseHost::new();
        assert!(host.needs_frame(), "initial frame must be dirty");
        let stats = host.step_frame(FRAME_DT_SECONDS);
        assert!(stats.draw_primitives_submitted > 0);
        let fb_len = host
            .framebuffer_rgba()
            .expect("framebuffer must exist after step_frame")
            .len();
        assert_eq!(fb_len, (DEFAULT_WIDTH * DEFAULT_HEIGHT * 4) as usize);

        host.services()
            .shell
            .select_category(ComponentCategory::Actions);
        host.services()
            .shell
            .set_color_scheme_mode(ColorSchemeMode::Light);
        let _ = host.step_frame(FRAME_DT_SECONDS);
        let _ = host.step_frame(0.5);
        let relayout_light = host.tree.relayout_passes();
        host.services().shell.select_theme_pack(ThemePack::Tailwind);
        let _ = host.step_frame(FRAME_DT_SECONDS);
        let _ = host.step_frame(0.5);
        assert_eq!(host.tree.relayout_passes() - relayout_light, 0);

        host.services()
            .shell
            .set_color_scheme_mode(ColorSchemeMode::Dark);
        let _ = host.step_frame(FRAME_DT_SECONDS);
        let _ = host.step_frame(0.5);
        let relayout_dark = host.tree.relayout_passes();
        host.services().shell.select_theme_pack(ThemePack::Material);
        let _ = host.step_frame(FRAME_DT_SECONDS);
        let _ = host.step_frame(0.5);
        assert_eq!(host.tree.relayout_passes() - relayout_dark, 0);
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    #[test]
    fn wasm_showcase_web_dom_canvas_and_3d_spin() {
        use super::services::ShowcasePage;

        let mut host = WasmShowcaseHost::new();
        let mock_roots = host.tree().with_backend_ref(|b| {
            b.as_any()
                .unwrap()
                .downcast_ref::<krui::MockDomBackend>()
                .unwrap()
                .roots()
                .len()
        });
        assert!(mock_roots > 0);
        dispatch_mock_click(
            &host,
            find_mock_id(&host, "nav-page-3d").expect("#nav-page-3d"),
        );
        assert_eq!(host.services().shell.page(), ShowcasePage::Viewport3d);
        assert!(host.needs_spin_tick());
        let yaw_before = host.enter(|| host.bridge().viewport_yaw_deg());
        assert!(host.tick(0.05));
        let yaw_after = host.enter(|| host.bridge().viewport_yaw_deg());
        assert!(
            yaw_after > yaw_before,
            "auto-spin tick must advance orbit_yaw"
        );

        dispatch_mock_click(
            &host,
            find_mock_id(&host, "nav-page-charts").expect("#nav-page-charts"),
        );
        assert_eq!(host.services().shell.page(), ShowcasePage::Charts);
        dispatch_mock_click(
            &host,
            find_mock_id(&host, "charts-tab-pivot").expect("#charts-tab-pivot"),
        );
        let flip_id = find_mock_id(&host, "pivot-axis-flip").expect("#pivot-axis-flip");
        dispatch_mock_click(&host, flip_id);
        let flip_active = host.tree().with_backend_ref(|b| {
            b.as_any()
                .unwrap()
                .downcast_ref::<krui::MockDomBackend>()
                .unwrap()
                .node(flip_id)
                .unwrap()
                .attrs
                .get("data-active")
                .cloned()
        });
        assert_eq!(flip_active.as_deref(), Some("true"));
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    #[test]
    fn wasm_showcase_web_dom_nested_if_unmount_and_text_inputs() {
        let host = WasmShowcaseHost::new();
        dispatch_mock_click(
            &host,
            find_mock_id(&host, "nav-page-components").expect("#nav-page-components"),
        );
        assert!(find_mock_id(&host, "btn-demo-filled").is_some());
        dispatch_mock_click(
            &host,
            find_mock_id(&host, "cat-tab-text-inputs").expect("#cat-tab-text-inputs"),
        );
        assert!(find_mock_id(&host, "btn-demo-filled").is_none());
        let tf_filled = find_mock_id(&host, "tf-name-filled").expect("#tf-name-filled");
        let tf_outlined = find_mock_id(&host, "tf-name-outlined").expect("#tf-name-outlined");
        let (outlined_input, input_cbs) = host.tree().with_backend_ref(|b| {
            let mock = b
                .as_any()
                .unwrap()
                .downcast_ref::<krui::MockDomBackend>()
                .unwrap();
            let fi =
                find_descendant_by_tag(mock, tf_filled, "input").expect("#tf-name-filled input");
            let oi = find_descendant_by_tag(mock, tf_outlined, "input")
                .expect("#tf-name-outlined input");
            (oi, mock.input_handlers(fi))
        });
        assert!(
            !input_cbs.is_empty(),
            "#tf-name-filled input must have oninput handler"
        );
        for cb in &input_cbs {
            cb("한글".to_string());
            cb("한글 입력 테스트".to_string());
        }
        host.tree().with_backend_ref(|b| {
            let mock = b
                .as_any()
                .unwrap()
                .downcast_ref::<krui::MockDomBackend>()
                .unwrap();
            assert_eq!(mock.node(outlined_input).unwrap().value, "한글 입력 테스트");
            assert!(collect_mock_subtree_text(mock, tf_filled).contains("9 / 32자"));
        });
        dispatch_mock_click(
            &host,
            find_mock_id(&host, "nav-page-3d").expect("#nav-page-3d"),
        );
        assert!(find_mock_id(&host, "tf-name-filled").is_none());
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    fn find_mock_id(host: &WasmShowcaseHost, html_id: &str) -> Option<krui::NodeId> {
        host.tree().with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<krui::MockDomBackend>())
                .and_then(|m| m.find_by_html_id(html_id))
        })
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    use super::mock_wake;

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    fn dispatch_mock_click(host: &WasmShowcaseHost, id: krui::NodeId) {
        let handlers = host.tree().with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<krui::MockDomBackend>())
                .unwrap()
                .click_handlers(id)
        });
        mock_wake::run_with_wake_flush(
            &host.reactive_session,
            || host.services().event_epoch(),
            || host.services().has_unpolled_streams(),
            || {
                for cb in handlers {
                    cb();
                }
            },
        );
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    fn collect_mock_subtree_text(mock: &krui::MockDomBackend, root: krui::NodeId) -> String {
        let mut out = String::new();
        if let Some(node) = mock.node(root) {
            out.push_str(&node.text);
            for &c in &node.children {
                out.push_str(&collect_mock_subtree_text(mock, c));
            }
        }
        out
    }

    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    fn find_descendant_by_tag(
        mock: &krui::MockDomBackend,
        root: krui::NodeId,
        tag: &str,
    ) -> Option<krui::NodeId> {
        let node = mock.node(root)?;
        if node.tag == tag {
            return Some(root);
        }
        for &c in &node.children {
            if let Some(found) = find_descendant_by_tag(mock, c, tag) {
                return Some(found);
            }
        }
        None
    }
}
