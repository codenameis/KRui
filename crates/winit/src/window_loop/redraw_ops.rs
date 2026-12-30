//! Frame presentation, accessibility updates, and title refresh helpers for `StandardWindowHost`.

use crate::frame_pacing::WindowEventHooks;
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{HostedApp, NextFrame};
use krui_ui_types::Timestamp;
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

pub(super) fn present_scene_and_check_upgrade<A: HostedApp>(
    session: &mut EngineSession<A>,
    presenter: &mut Option<DesktopWindowPresenter>,
    now: Timestamp,
) -> (bool, NextFrame, krui_host_api::PlatformOutput) {
    session.present_frame(now, |renderer, commit, dirty, shifts| {
        let input = krui_renderer::CompositorSceneInput {
            scene: &commit.scene,
            layers: &commit.layers,
            anims: &commit.anims,
            now,
        };
        if let Some(presenter) = presenter {
            // [Domain Why]: Hold the previous presented frame until device/surface recovery finishes (I7).
            if presenter.needs_prewarm() {
                presenter.prewarm();
                return (
                    false,
                    krui_renderer::ComposeOutcome {
                        presented_at: now,
                        readiness: krui_renderer::SurfaceReadiness::NeedsPrewarm,
                        status: krui_renderer::PresentStatus::Deferred,
                        ..krui_renderer::ComposeOutcome::default()
                    },
                );
            }
            #[cfg(feature = "gpu")]
            let is_softbuffer = presenter.is_softbuffer();
            #[cfg(feature = "gpu")]
            let present_start = Instant::now();
            let outcome = presenter.present_scene_with_anims_damaged(input, dirty, shifts);
            let presented = outcome.was_presented();
            #[cfg(feature = "gpu")]
            let upgrade = if presented && is_softbuffer {
                let present_us = present_start.elapsed().as_micros();
                renderer.observe_external_cpu_frame(&commit.scene, present_us);
                renderer.poll_gpu_upgrade()
            } else {
                false
            };
            #[cfg(not(feature = "gpu"))]
            let upgrade = {
                let _ = (presented, renderer);
                false
            };
            (upgrade, outcome)
        } else {
            let outcome = renderer.compose_scene_with_anims_damaged(input, dirty, shifts);
            (false, outcome)
        }
    })
}

pub(super) fn compose_only_and_check_upgrade<A: HostedApp>(
    session: &mut EngineSession<A>,
    presenter: &mut Option<DesktopWindowPresenter>,
    now: Timestamp,
) -> bool {
    session.compose_only_frame(now, |renderer, commit, ts| {
        let input = krui_renderer::CompositorSceneInput {
            scene: &commit.scene,
            layers: &commit.layers,
            anims: &commit.anims,
            now: ts,
        };
        if let Some(presenter) = presenter {
            if presenter.needs_prewarm() {
                presenter.prewarm();
                return (
                    false,
                    krui_renderer::ComposeOutcome {
                        presented_at: ts,
                        readiness: krui_renderer::SurfaceReadiness::NeedsPrewarm,
                        status: krui_renderer::PresentStatus::Deferred,
                        ..krui_renderer::ComposeOutcome::default()
                    },
                );
            }
            (
                false,
                presenter.present_scene_with_anims_damaged(input, &[], &[]),
            )
        } else {
            (
                false,
                renderer.compose_scene_with_anims_damaged(input, &[], &[]),
            )
        }
    })
}

pub(super) fn sync_a11y_tree_if_ready<A: HostedApp>(
    session: &mut EngineSession<A>,
    a11y_adapter: &mut Option<accesskit_winit::Adapter>,
    a11y_dirty: &mut bool,
    has_pending_resize: bool,
) {
    if let Some(adapter) = a11y_adapter
        && *a11y_dirty
        && !has_pending_resize
        && !session.last_platform.ime.state.has_preedit()
    {
        adapter.update_if_active(|| session.app_mut().semantics().into_accesskit_update());
        *a11y_dirty = false;
    }
}

pub(super) fn refresh_window_title<A: HostedApp, H: WindowEventHooks<A>>(
    hooks: &mut H,
    session: &EngineSession<A>,
    title_target: Option<(&Arc<Window>, &mut String)>,
    last_resize_event: Option<Instant>,
    (frame_us, reload_count): (u128, u64),
) {
    if last_resize_event.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(120)) {
        return;
    }
    if let Some(new_title) = hooks.on_after_frame(session, frame_us, reload_count)
        && let Some((win, last_title)) = title_target
        && new_title != *last_title
    {
        win.set_title(&new_title);
        *last_title = new_title;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_host_api::{
        FrameCommit, HostEnvPatch, HostInputEvent, ImeOutput, InputOutcome, PlatformOutput,
        PollOutcome,
    };
    use krui_renderer::{ComposeOutcome, SurfaceReadiness};
    use krui_scene::{
        DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GlyphResolve, PaintScene,
        PositionedGlyph, RenderBackendPreference,
    };
    use krui_style::{Affine2, Color};
    use krui_ui_types::{DamageRect, Size, UiWaker};

    #[derive(Debug)]
    struct TestMaskGlyphSource(Arc<[u8]>);

    impl DeferredGlyphSource for TestMaskGlyphSource {
        fn resolve_glyph(&self, _glyph_index: usize, _cache_key: u64) -> GlyphResolve {
            GlyphResolve::Ready(DecodedGlyphBitmap {
                alpha_mask: Arc::clone(&self.0),
                color_rgba: None,
                is_color: false,
            })
        }
    }

    struct StaticGlyphApp {
        scene: PaintScene,
        emitted: bool,
    }

    impl HostedApp for StaticGlyphApp {
        fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
        fn resize(&mut self, _size: Size, _scale: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _now: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
            InputOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
            if !self.emitted {
                self.emitted = true;
                slot.scene.copy_from_reusing_capacity(&self.scene);
                slot.damage.rects.clear();
                slot.damage.rects.push(DamageRect::new(0, 0, 480, 320));
                slot.damage.scroll_shift = None;
                slot.damage.full_repaint = true;
                slot.scene_unchanged = false;
            } else {
                slot.damage.rects.clear();
                slot.damage.scroll_shift = None;
                slot.damage.full_repaint = false;
                slot.scene_unchanged = true;
            }
            slot.next_frame = NextFrame::Idle;
            slot.platform = PlatformOutput::default();
        }
        fn semantics(&mut self) -> krui_a11y::AccessTree {
            krui_a11y::AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            ImeOutput::default()
        }
    }

    fn glyph_scene_600() -> PaintScene {
        let mut glyphs = Vec::with_capacity(600);
        for idx in 0..600_usize {
            glyphs.push(PositionedGlyph {
                x: (idx % 30) as f32 * 6.0 + 8.0,
                y: (idx / 30) as f32 * 6.0 + 8.0,
                width: 4,
                height: 4,
                cache_key: 80_000 + idx as u64,
                is_notdef: false,
                is_color: false,
                span_index: 0,
                char_start: idx as u32,
                char_end: (idx + 1) as u32,
                glyph_color: None,
            });
        }
        let mut scene = PaintScene::new(480, 320, Color::BLACK);
        scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: Arc::from(glyphs),
            glyph_source: Some(Arc::new(TestMaskGlyphSource(Arc::from(vec![255_u8; 16])))),
        });
        scene
    }

    #[test]
    fn headless_present_and_step_frame_track_pending_glyphs_to_convergence() {
        let scene = glyph_scene_600();
        let mut s1 = EngineSession::new(
            StaticGlyphApp {
                scene: scene.clone(),
                emitted: false,
            },
            480,
            320,
            RenderBackendPreference::ForceTinySkia,
        );
        drop(present_scene_and_check_upgrade(
            &mut s1,
            &mut None,
            Timestamp::from_micros(16_000),
        ));
        assert!(s1.last_compose.pending_glyphs);
        let max_partial_area = 480_u64 * 320 * 65 / 100;
        let _ = compose_only_and_check_upgrade(&mut s1, &mut None, Timestamp::from_micros(32_000));
        let d2 = s1.renderer.last_damage_summary();
        assert!(
            !d2.did_full_redraw
                && d2.rendered_area_px > 0
                && d2.rendered_area_px < max_partial_area,
            "compose_only frame 2 must drain via partial glyph damage, got {d2:?}"
        );
        assert!(s1.last_compose.pending_glyphs);
        let _ = compose_only_and_check_upgrade(&mut s1, &mut None, Timestamp::from_micros(48_000));
        let d3 = s1.renderer.last_damage_summary();
        assert!(
            !d3.did_full_redraw
                && d3.rendered_area_px > 0
                && d3.rendered_area_px < max_partial_area,
            "compose_only frame 3 must drain via partial glyph damage, got {d3:?}"
        );
        assert!(!s1.last_compose.pending_glyphs);

        let mut s2 = EngineSession::new(
            StaticGlyphApp {
                scene,
                emitted: false,
            },
            480,
            320,
            RenderBackendPreference::ForceTinySkia,
        );
        let _ = s2.step_frame(1.0 / 60.0);
        assert!(s2.last_compose.pending_glyphs);
        let _ = s2.step_frame(1.0 / 60.0);
        assert!(s2.last_compose.pending_glyphs);
        let _ = s2.step_frame(1.0 / 60.0);
        assert!(!s2.last_compose.pending_glyphs);
    }

    #[test]
    fn needs_prewarm_preserves_presented_at_and_flags_recovery() {
        let mut s = EngineSession::new(
            StaticGlyphApp {
                scene: PaintScene::new(64, 64, Color::BLACK),
                emitted: true,
            },
            64,
            64,
            RenderBackendPreference::ForceTinySkia,
        );
        let t1 = Timestamp::from_micros(10_000);
        let t2 = Timestamp::from_micros(20_000);
        let t3 = Timestamp::from_micros(30_000);
        let t4 = Timestamp::from_micros(40_000);
        drop(s.present_frame(t1, |_, _, _, _| {
            (
                (),
                ComposeOutcome {
                    presented_at: t1,
                    readiness: SurfaceReadiness::Ready,
                    ..ComposeOutcome::default()
                },
            )
        }));
        assert_eq!(s.last_compose.presented_at, t1);
        assert!(!s.last_compose.needs_prewarm());

        drop(s.present_frame(t2, |_, _, _, _| {
            (
                (),
                ComposeOutcome {
                    presented_at: t2,
                    readiness: SurfaceReadiness::NeedsPrewarm,
                    ..ComposeOutcome::default()
                },
            )
        }));
        assert_eq!(s.last_compose.presented_at, t1);
        assert!(s.last_compose.needs_prewarm());

        s.compose_only_frame(t3, |_, _, _| {
            (
                (),
                ComposeOutcome {
                    presented_at: t3,
                    readiness: SurfaceReadiness::NeedsPrewarm,
                    status: krui_renderer::PresentStatus::Deferred,
                    ..ComposeOutcome::default()
                },
            )
        });
        assert_eq!(s.last_compose.presented_at, t1);
        assert!(s.last_compose.needs_prewarm());
        assert!(s.last_compose.needs_retry());

        // Timeout / Occluded (Ready + Deferred) must also preserve presented_at and schedule retry.
        assert_eq!(
            s.retry_interval(std::time::Duration::from_millis(16)),
            std::time::Duration::from_millis(32)
        );
        s.compose_only_frame(t3, |_, _, _| {
            (
                (),
                ComposeOutcome {
                    presented_at: t3,
                    readiness: SurfaceReadiness::Ready,
                    status: krui_renderer::PresentStatus::Deferred,
                    ..ComposeOutcome::default()
                },
            )
        });
        assert_eq!(s.last_compose.presented_at, t1);
        assert!(!s.last_compose.was_presented());
        assert!(s.last_compose.needs_retry());
        assert_eq!(
            s.retry_interval(std::time::Duration::from_millis(16)),
            std::time::Duration::from_millis(64)
        );
        for _ in 0..4 {
            s.compose_only_frame(t3, |_, _, _| {
                (
                    (),
                    ComposeOutcome {
                        presented_at: t3,
                        readiness: SurfaceReadiness::Ready,
                        status: krui_renderer::PresentStatus::Deferred,
                        ..ComposeOutcome::default()
                    },
                )
            });
        }
        assert_eq!(
            s.retry_interval(std::time::Duration::from_millis(16)),
            std::time::Duration::from_millis(250)
        );

        s.compose_only_frame(t4, |_, _, _| {
            (
                (),
                ComposeOutcome {
                    presented_at: t4,
                    readiness: SurfaceReadiness::Ready,
                    status: krui_renderer::PresentStatus::Presented,
                    ..ComposeOutcome::default()
                },
            )
        });
        assert_eq!(s.last_compose.presented_at, t4);
        assert!(s.last_compose.was_presented());
        assert!(!s.last_compose.needs_retry());
        assert_eq!(
            s.retry_interval(std::time::Duration::from_millis(16)),
            std::time::Duration::from_millis(16)
        );
    }

    #[test]
    fn settled_compositor_anim_uses_partial_damage_without_snap_back() {
        struct SettledAnimApp {
            scene: PaintScene,
            emitted: bool,
        }
        impl HostedApp for SettledAnimApp {
            fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
            fn resize(&mut self, _size: Size, _scale: f32) {}
            fn configure(&mut self, _patch: HostEnvPatch) {}
            fn invalidate_damage(&mut self) {}
            fn trim_idle_memory(&mut self) {}
            fn poll(&mut self, _now: Timestamp) -> PollOutcome {
                PollOutcome::default()
            }
            fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
                InputOutcome::default()
            }
            fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
                slot.scene.copy_from_reusing_capacity(&self.scene);
                slot.layers = krui_scene::LayerPropsTable::default();
                slot.layers
                    .upsert(krui_scene::LayerProps::identity(krui_scene::LayerId(1)));
                slot.anims = krui_scene::CompositorAnimBatch::default();
                slot.anims.specs.push(krui_scene::CompositorAnimSpec {
                    layer_id: krui_scene::LayerId(1),
                    target: krui_scene::AnimTarget::TranslateX,
                    start_at: Timestamp::from_micros(0),
                    duration_us: 0,
                    from: 10.0,
                    to: 90.0,
                    curve: krui_scene::AnimCurve::Linear,
                });
                slot.damage.rects.clear();
                slot.damage.scroll_shift = None;
                slot.damage.full_repaint = !self.emitted;
                if !self.emitted {
                    slot.damage.rects.push(DamageRect::new(0, 0, 200, 120));
                    self.emitted = true;
                } else {
                    slot.damage.rects.push(DamageRect::new(10, 10, 20, 20));
                }
                slot.next_frame = NextFrame::Idle;
                slot.platform = PlatformOutput::default();
            }
            fn semantics(&mut self) -> krui_a11y::AccessTree {
                krui_a11y::AccessTree {
                    root_id: 1,
                    focus_id: 1,
                    nodes: Vec::new(),
                }
            }
            fn ime_output(&self) -> ImeOutput {
                ImeOutput::default()
            }
        }
        let mut scene = PaintScene::new(200, 120, Color::BLACK);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: krui_style::LayoutRect {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 30.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        });
        scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
        let mut s = EngineSession::new(
            SettledAnimApp {
                scene,
                emitted: false,
            },
            200,
            120,
            RenderBackendPreference::ForceTinySkia,
        );
        drop(present_scene_and_check_upgrade(
            &mut s,
            &mut None,
            Timestamp::from_micros(1_000),
        ));
        assert!(!s.last_compose.active_anims);
        drop(present_scene_and_check_upgrade(
            &mut s,
            &mut None,
            Timestamp::from_micros(16_000),
        ));
        let dmg = s.renderer.last_damage_summary();
        assert!(!dmg.did_full_redraw, "settled anim must use partial damage");
        let rgba = s.renderer.framebuffer_rgba().expect("framebuffer");
        let settled_px = ((35 * 200 + 115) * 4) as usize;
        let origin_px = ((35 * 200 + 25) * 4) as usize;
        assert_eq!(
            rgba[settled_px], 255,
            "layer must stay at settled x=100..130"
        );
        assert_eq!(rgba[origin_px], 0, "origin x=10..40 must remain cleared");
    }

    #[test]
    fn compose_only_updates_presented_timestamp_for_ime_and_a11y_bounds() {
        let mut tree = krui_core::ViewTree::new();
        let container =
            tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
        tree.set_inline_style(container, "width: 240px; height: 80px;");
        let input = tree.create_element_node(
            Some(container),
            "input",
            None,
            None,
            krui_core::ElementRoleFlags::INPUT,
        );
        tree.set_inline_style(input, "width: 100px; height: 28px;");
        assert!(tree.set_focus_to_node(input));
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(container.index),
            target: krui_scene::AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 1_000_000,
            from: 0.0,
            to: 100.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        let mut s = EngineSession::new(
            krui_core::CoreApp::from_tree(tree),
            320,
            120,
            RenderBackendPreference::ForceTinySkia,
        );
        let bounds_x = |session: &mut EngineSession<krui_core::CoreApp>| {
            let tree = session.app_mut().semantics();
            tree.nodes
                .iter()
                .find(|n| n.id == tree.focus_id)
                .map(|n| n.bounds.x)
                .expect("focused input a11y node")
        };

        drop(present_scene_and_check_upgrade(
            &mut s,
            &mut None,
            Timestamp(0),
        ));
        assert!(s.last_compose.active_anims);
        let base_ime_x = s.app().ime_output().cursor_area.expect("ime area").x;
        let base_a11y_x = bounds_x(&mut s);

        let _ = compose_only_and_check_upgrade(&mut s, &mut None, Timestamp::from_micros(500_000));
        let mid_ime_x = s.app().ime_output().cursor_area.expect("ime area").x;
        let mid_a11y_x = bounds_x(&mut s);
        assert!((mid_ime_x - (base_ime_x + 50.0)).abs() < 1.0);
        assert!((mid_a11y_x - (base_a11y_x + 50.0)).abs() < 1.0);

        let _ =
            compose_only_and_check_upgrade(&mut s, &mut None, Timestamp::from_micros(1_000_000));
        let end_ime_x = s.app().ime_output().cursor_area.expect("ime area").x;
        let end_a11y_x = bounds_x(&mut s);
        assert!((end_ime_x - (base_ime_x + 100.0)).abs() < 1.0);
        assert!((end_a11y_x - (base_a11y_x + 100.0)).abs() < 1.0);
    }

    #[test]
    fn present_frame_updates_note_presented_for_ime_and_a11y() {
        let mut tree = krui_core::ViewTree::new();
        let container =
            tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
        tree.set_inline_style(container, "width: 240px; height: 80px;");
        let input = tree.create_element_node(
            Some(container),
            "input",
            None,
            None,
            krui_core::ElementRoleFlags::INPUT,
        );
        tree.set_inline_style(input, "width: 100px; height: 28px;");
        assert!(tree.set_focus_to_node(input));
        let mut s = EngineSession::new(
            krui_core::CoreApp::from_tree(tree),
            320,
            120,
            RenderBackendPreference::ForceTinySkia,
        );
        let (_, _, base_platform) =
            present_scene_and_check_upgrade(&mut s, &mut None, Timestamp(0));
        let base_ime_x = base_platform.ime.cursor_area.expect("base ime").x;
        let base_tree_a11y = s.app_mut().semantics();
        let base_a11y_x = base_tree_a11y
            .nodes
            .iter()
            .find(|n| n.id == base_tree_a11y.focus_id)
            .map(|n| n.bounds.x)
            .expect("base input a11y");
        s.app_mut()
            .tree_mut()
            .start_compositor_anim(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(container.index),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: Timestamp(0),
                duration_us: 1_000_000,
                from: 0.0,
                to: 100.0,
                curve: krui_scene::AnimCurve::Linear,
            });
        let (_, _, platform) =
            present_scene_and_check_upgrade(&mut s, &mut None, Timestamp::from_micros(500_000));
        let mid_ime_x = platform.ime.cursor_area.expect("mid ime").x;
        let tree_a11y = s.app_mut().semantics();
        let mid_a11y_x = tree_a11y
            .nodes
            .iter()
            .find(|n| n.id == tree_a11y.focus_id)
            .map(|n| n.bounds.x)
            .expect("focused input a11y");
        assert!((mid_ime_x - (base_ime_x + 50.0)).abs() < 1.0);
        assert!((mid_a11y_x - (base_a11y_x + 50.0)).abs() < 1.0);
    }
}
