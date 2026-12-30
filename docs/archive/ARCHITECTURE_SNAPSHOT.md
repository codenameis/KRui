# KRui Workspace Architecture Snapshot (Read-Only)

- **수집 일시**: 2026-11-29 (KST)
- **워크스페이스 구성**: 총 23개 멤버 — 루트 파사드 `krui` (`.`), 쇼케이스 앱 `apps/showcase` (`krui-showcase`), 하위 크레이트 21개 (`crates/*`)
- **수집 방식**: 소스 수정 없이 실제 파일 및 `cargo tree` 실행 출력만을 기준으로 작성 (추측 배제)

---

## 1. 디렉토리 트리 및 500줄 초과 `.rs` 파일

### 1.1 루트 · `src/` · `crates/` 하위 구조
> `target/`, `.git/`, `pkg/`, `node_modules/` 제외. `crates/`와 `src/`는 깊이 4단계까지 전개하고, 기타 루트 보조 디렉터리(`docs/`, `tests/`, `tools/`, `web/`, `apps/showcase/views/`)는 가독성을 위해 요약 표기했습니다.

```text
.
├── .agents/
│   └── (1 entries)
├── .cargo/
│   └── (1 entries)
├── apps/
│   └── showcase/
│       ├── assets/
│       │   └── open_teapot.obj
│       ├── reference/
│       │   ├── m3_core_spec.json
│       │   └── README.md
│       ├── src/
│       │   ├── bin/ (2 entries)
│       │   ├── controller/ (8 entries)
│       │   ├── viewport3d/ (3 entries)
│       │   ├── desktop_tray.rs
│       │   ├── geometry_gates.rs
│       │   ├── interaction_gates.rs
│       │   ├── main.rs
│       │   ├── runner.rs
│       │   └── screenshots.rs
│       ├── tests/
│       │   └── gallery_studio_canvas_and_3d.rs
│       ├── tools/
│       │   └── m3_reference/ (2 entries)
│       ├── views/
│       │   └── (5 entries: components/, icons/, styles/, component_gallery.{krui,css})
│       ├── build.rs
│       └── Cargo.toml
├── assets/
│   └── (2 entries)
├── crates/
│   ├── a11y/
│   │   ├── src/
│   │   │   └── lib.rs
│   │   └── Cargo.toml
│   ├── android-ffi/
│   │   ├── kotlin/
│   │   │   └── dev/
│   │   │       └── krui/ (1 entries)
│   │   ├── src/
│   │   │   ├── ime_bridge.rs
│   │   │   ├── jni_entrypoints.rs
│   │   │   ├── lib.rs
│   │   │   ├── preview_client.rs
│   │   │   ├── session.rs
│   │   │   ├── wear_host.rs
│   │   │   └── widget_host.rs
│   │   ├── tests/
│   │   │   ├── android_vertical_slice.rs
│   │   │   └── android_widget_slice.rs
│   │   ├── Cargo.toml
│   │   └── README.md
│   ├── bevy/
│   │   ├── src/
│   │   │   ├── bevy_world.rs
│   │   │   ├── ecs_sync.rs
│   │   │   ├── lib.rs
│   │   │   ├── mode_a.rs
│   │   │   └── mode_b.rs
│   │   ├── tests/
│   │   │   └── bevy_modes_integration.rs
│   │   └── Cargo.toml
│   ├── cli/
│   │   ├── src/
│   │   │   ├── adb.rs
│   │   │   ├── args.rs
│   │   │   ├── lib.rs
│   │   │   ├── main.rs
│   │   │   ├── panel_bridge.rs
│   │   │   ├── panel_codec.rs
│   │   │   ├── panel_json.rs
│   │   │   └── process_stage.rs
│   │   └── Cargo.toml
│   ├── compiler/
│   │   ├── src/
│   │   │   ├── expr/
│   │   │   │   └── parser.rs
│   │   │   ├── codec.rs
│   │   │   ├── compile_nodes.rs
│   │   │   ├── component_slots.rs
│   │   │   ├── component_subst.rs
│   │   │   ├── components.rs
│   │   │   ├── control_attrs.rs
│   │   │   ├── css_collect_scan.rs
│   │   │   ├── css_collect.rs
│   │   │   ├── css_compact.rs
│   │   │   ├── css_media_rewrite.rs
│   │   │   ├── css_profile_lint.rs
│   │   │   ├── element_attrs.rs
│   │   │   ├── expr.rs
│   │   │   ├── html_control_flow.rs
│   │   │   ├── html_lexer.rs
│   │   │   ├── html.rs
│   │   │   ├── inline_style_slots.rs
│   │   │   ├── interpolation.rs
│   │   │   ├── ir.rs
│   │   │   ├── kit_loader.rs
│   │   │   ├── lib_tests.rs
│   │   │   ├── lib.rs
│   │   │   ├── media_attrs.rs
│   │   │   ├── pkg_resolver.rs
│   │   │   ├── rich_inline.rs
│   │   │   ├── source_loader.rs
│   │   │   ├── svg_compile.rs
│   │   │   ├── svg_path.rs
│   │   │   └── svg_shapes.rs
│   │   ├── tests/
│   │   │   ├── compiler_tests.rs
│   │   │   ├── media_svg_compile.rs
│   │   │   ├── phase2_compiler_features.rs
│   │   │   └── pkg_and_kit_tests.rs
│   │   └── Cargo.toml
│   ├── core/
│   │   ├── src/
│   │   │   ├── view_tree/
│   │   │   │   ├── controls/ (7 entries)
│   │   │   │   ├── dom/ (10 entries)
│   │   │   │   ├── ime/ (7 entries)
│   │   │   │   ├── input/ (14 entries)
│   │   │   │   ├── paint_scene/ (19 entries)
│   │   │   │   ├── style_bridge/ (14 entries)
│   │   │   │   ├── mod.rs
│   │   │   │   └── static_ir.rs
│   │   │   ├── app_widget.rs
│   │   │   ├── canvas_2d_draw.rs
│   │   │   ├── canvas_2d_extras.rs
│   │   │   ├── canvas_2d.rs
│   │   │   ├── lib.rs
│   │   │   ├── media.rs
│   │   │   ├── scene_snapshot.rs
│   │   │   └── scene.rs
│   │   ├── tests/
│   │   │   └── app_widget_contract.rs
│   │   └── Cargo.toml
│   ├── engine-host/
│   │   ├── src/
│   │   │   ├── lib.rs
│   │   │   ├── main.rs
│   │   │   └── raw_wgpu.rs
│   │   └── Cargo.toml
│   ├── kms/
│   │   ├── src/
│   │   │   ├── commit_planner.rs
│   │   │   ├── drm_sink.rs
│   │   │   ├── evdev_input.rs
│   │   │   ├── flush_worker.rs
│   │   │   ├── host.rs
│   │   │   ├── lib.rs
│   │   │   └── main.rs
│   │   └── Cargo.toml
│   ├── layout/
│   │   ├── src/
│   │   │   ├── host.rs
│   │   │   ├── lib.rs
│   │   │   └── measure.rs
│   │   ├── tests/
│   │   │   └── layout_tests.rs
│   │   └── Cargo.toml
│   ├── macros/
│   │   ├── src/
│   │   │   ├── view_model/
│   │   │   │   └── registry_codegen.rs
│   │   │   ├── codegen_control_flow.rs
│   │   │   ├── codegen_events.rs
│   │   │   ├── codegen_rich_text.rs
│   │   │   ├── codegen_slots.rs
│   │   │   ├── codegen.rs
│   │   │   ├── expr_vars.rs
│   │   │   ├── lib.rs
│   │   │   ├── media_codegen.rs
│   │   │   ├── select_bindings.rs
│   │   │   ├── static_codegen.rs
│   │   │   ├── svg_codegen.rs
│   │   │   └── view_model.rs
│   │   └── Cargo.toml
│   ├── patterns/
│   │   ├── src/
│   │   │   ├── lib.rs
│   │   │   ├── mvc.rs
│   │   │   ├── mvvm.rs
│   │   │   ├── store_preview.rs
│   │   │   └── store.rs
│   │   ├── tests/
│   │   │   ├── patterns_preview_unit.rs
│   │   │   └── patterns_unit.rs
│   │   └── Cargo.toml
│   ├── preview/
│   │   ├── src/
│   │   │   ├── device_frame.rs
│   │   │   ├── eval.rs
│   │   │   ├── frame_rle.rs
│   │   │   ├── lib.rs
│   │   │   ├── media_slots.rs
│   │   │   ├── overlay_draw.rs
│   │   │   ├── overlay.rs
│   │   │   ├── panel_wire.rs
│   │   │   ├── preflight.rs
│   │   │   ├── protocol.rs
│   │   │   ├── pseudo_mount.rs
│   │   │   ├── select_slots.rs
│   │   │   ├── slots_events.rs
│   │   │   ├── slots.rs
│   │   │   ├── style_patch.rs
│   │   │   ├── watcher_fs.rs
│   │   │   └── watcher.rs
│   │   └── Cargo.toml
│   ├── renderer/
│   │   ├── src/
│   │   │   ├── tiny_skia_backend/
│   │   │   │   ├── rgb565_dither.rs
│   │   │   │   ├── tiny_skia_blur.rs
│   │   │   │   ├── tiny_skia_canvas.rs
│   │   │   │   ├── tiny_skia_clip_cache.rs
│   │   │   │   ├── tiny_skia_conic.rs
│   │   │   │   ├── tiny_skia_damage.rs
│   │   │   │   ├── tiny_skia_effects.rs
│   │   │   │   ├── tiny_skia_filter.rs
│   │   │   │   ├── tiny_skia_glyphs.rs
│   │   │   │   ├── tiny_skia_images.rs
│   │   │   │   ├── tiny_skia_layer_bounds.rs
│   │   │   │   ├── tiny_skia_perspective.rs
│   │   │   │   ├── tiny_skia_radial.rs
│   │   │   │   ├── tiny_skia_shadow_cache.rs
│   │   │   │   └── tiny_skia_shapes.rs
│   │   │   ├── blur_pass.rs
│   │   │   ├── blur.wgsl
│   │   │   ├── canvas_cache.rs
│   │   │   ├── dual_atlas.rs
│   │   │   ├── gpu_context.rs
│   │   │   ├── gradient_lut_cache.rs
│   │   │   ├── image_cache.rs
│   │   │   ├── lib.rs
│   │   │   ├── presenter.rs
│   │   │   ├── radii.rs
│   │   │   ├── sdf_instance_aux.rs
│   │   │   ├── sdf_instance.rs
│   │   │   ├── shader.wgsl
│   │   │   ├── tessellate_aa.rs
│   │   │   ├── tessellate_canvas_grad.rs
│   │   │   ├── tessellate_primitives.rs
│   │   │   ├── tessellate.rs
│   │   │   ├── tiny_skia_backend.rs
│   │   │   ├── wgpu_backend.rs
│   │   │   ├── wgpu_compositor_emit.rs
│   │   │   ├── wgpu_compositor_exec.rs
│   │   │   ├── wgpu_compositor_media.rs
│   │   │   ├── wgpu_compositor_wave4.rs
│   │   │   ├── wgpu_compositor.rs
│   │   │   └── wgpu_pipeline.rs
│   │   ├── tests/
│   │   │   ├── media_svg_gpu/
│   │   │   │   └── aa_cases.rs
│   │   │   ├── media_svg_gpu_tests.rs
│   │   │   ├── phase4_blur_atlas_layers.rs
│   │   │   ├── phase4_sdf_and_effects.rs
│   │   │   └── renderer_tests.rs
│   │   └── Cargo.toml
│   ├── signals/
│   │   ├── src/
│   │   │   ├── arena_types.rs
│   │   │   ├── derived.rs
│   │   │   ├── frame_clock.rs
│   │   │   ├── lib.rs
│   │   │   ├── propagation.rs
│   │   │   ├── runtime.rs
│   │   │   ├── scope.rs
│   │   │   ├── session_hub.rs
│   │   │   ├── signal_ops.rs
│   │   │   ├── spring.rs
│   │   │   ├── template_scalar.rs
│   │   │   ├── tokio_bridge.rs
│   │   │   └── waker.rs
│   │   ├── tests/
│   │   │   ├── async_runtime_mode.rs
│   │   │   ├── signals_adversarial_regressions.rs
│   │   │   └── signals_unit.rs
│   │   └── Cargo.toml
│   ├── style/
│   │   ├── src/
│   │   │   ├── affine.rs
│   │   │   ├── box_edges.rs
│   │   │   ├── class_patch.rs
│   │   │   ├── clip_path.rs
│   │   │   ├── color.rs
│   │   │   ├── cursor.rs
│   │   │   ├── easing.rs
│   │   │   ├── filter.rs
│   │   │   ├── font_face.rs
│   │   │   ├── font.rs
│   │   │   ├── gradient_radial.rs
│   │   │   ├── gradient_stops.rs
│   │   │   ├── grid.rs
│   │   │   ├── homography3d.rs
│   │   │   ├── html_tag.rs
│   │   │   ├── keyframes.rs
│   │   │   ├── layout_rect.rs
│   │   │   ├── layout_types.rs
│   │   │   ├── lib.rs
│   │   │   ├── paint_types.rs
│   │   │   ├── profile.rs
│   │   │   ├── rich_span.rs
│   │   │   ├── shadow_stack.rs
│   │   │   ├── standalone_transform.rs
│   │   │   ├── transform3d.rs
│   │   │   ├── transition_clauses.rs
│   │   │   ├── transition_layout.rs
│   │   │   ├── transition_lerp.rs
│   │   │   ├── transition.rs
│   │   │   └── typography.rs
│   │   ├── tests/
│   │   │   └── style_unit.rs
│   │   └── Cargo.toml
│   ├── stylo-bridge/
│   │   ├── src/
│   │   │   ├── computed_to_clip_path.rs
│   │   │   ├── computed_to_gradient.rs
│   │   │   ├── computed_to_layout.rs
│   │   │   ├── computed_to_paint.rs
│   │   │   ├── computed_to_text.rs
│   │   │   ├── computed_to_transform.rs
│   │   │   ├── computed_to_transitions.rs
│   │   │   ├── container_queries.rs
│   │   │   ├── container_query_parse.rs
│   │   │   ├── device.rs
│   │   │   ├── dom_element.rs
│   │   │   ├── dom_mutations.rs
│   │   │   ├── dom_node.rs
│   │   │   ├── dom_store.rs
│   │   │   ├── engine_queries.rs
│   │   │   ├── engine.rs
│   │   │   ├── font_face_extract.rs
│   │   │   ├── hybrid_iter.rs
│   │   │   ├── hybrid_style.rs
│   │   │   ├── keyframes_extract.rs
│   │   │   ├── layout_to_taffy.rs
│   │   │   ├── lib.rs
│   │   │   ├── relative_invalidation.rs
│   │   │   ├── servo_ext.rs
│   │   │   └── taffy_conv.rs
│   │   ├── tests/
│   │   │   ├── bridge_basics.rs
│   │   │   ├── data_theme_switch.rs
│   │   │   ├── oof_leaf_sizing.rs
│   │   │   └── stylo_conformance.rs
│   │   ├── ua/
│   │   │   ├── ua_shared.css
│   │   │   └── unstyled.css
│   │   └── Cargo.toml
│   ├── text/
│   │   ├── src/
│   │   │   ├── cache.rs
│   │   │   ├── editor.rs
│   │   │   ├── fallback.rs
│   │   │   ├── font_metrics.rs
│   │   │   ├── font_presets.rs
│   │   │   ├── font_stacks.rs
│   │   │   ├── font_var_raster.rs
│   │   │   ├── grapheme_nav.rs
│   │   │   ├── ime_geometry.rs
│   │   │   ├── layout_types.rs
│   │   │   ├── lib.rs
│   │   │   ├── rasterize.rs
│   │   │   ├── rich_paragraph.rs
│   │   │   └── text_wrap_ellipsis.rs
│   │   ├── tests/
│   │   │   ├── phase3_text_upgrade.rs
│   │   │   └── text_tests.rs
│   │   └── Cargo.toml
│   ├── ui/
│   │   ├── assets/
│   │   │   └── fonts/
│   │   │       ├── OFL.txt
│   │   │       └── Roboto-Variable.ttf
│   │   ├── components/
│   │   │   ├── actions_base.css
│   │   │   ├── actions.krui
│   │   │   ├── communication.krui
│   │   │   ├── containment.krui
│   │   │   ├── navigation.krui
│   │   │   ├── selection.krui
│   │   │   └── text_inputs.krui
│   │   ├── src/
│   │   │   ├── widgets/
│   │   │   │   ├── editor/ (6 entries)
│   │   │   │   ├── carousel.rs
│   │   │   │   ├── date_picker.rs
│   │   │   │   ├── mod.rs
│   │   │   │   ├── snackbar.rs
│   │   │   │   ├── time_picker.rs
│   │   │   │   └── virtual_keyboard.rs
│   │   │   └── lib.rs
│   │   ├── tests/
│   │   │   └── ui_kit_and_controllers.rs
│   │   ├── themes/
│   │   │   ├── material.css
│   │   │   ├── micl.css
│   │   │   └── tailwind.css
│   │   ├── Cargo.toml
│   │   └── kit.krui
│   ├── ui-types/
│   │   ├── src/
│   │   │   ├── registry/
│   │   │   │   ├── conversions.rs
│   │   │   │   └── mod.rs
│   │   │   ├── asset_loader.rs
│   │   │   ├── canvas_2d_dash.rs
│   │   │   ├── canvas_2d_draw.rs
│   │   │   ├── canvas_2d_extras.rs
│   │   │   ├── canvas_2d_types.rs
│   │   │   ├── canvas_2d.rs
│   │   │   ├── events.rs
│   │   │   ├── hangul_automaton.rs
│   │   │   ├── lib.rs
│   │   │   ├── media.rs
│   │   │   ├── static_ir.rs
│   │   │   ├── svg_codec.rs
│   │   │   ├── svg_runtime_parse.rs
│   │   │   ├── svg_runtime_path.rs
│   │   │   └── svg_runtime_xml.rs
│   │   ├── tests/
│   │   │   └── ui_types_tests.rs
│   │   └── Cargo.toml
│   ├── web-dom/
│   │   ├── src/
│   │   │   ├── backend.rs
│   │   │   ├── bindings_paint_layout.rs
│   │   │   ├── bindings.rs
│   │   │   ├── browser_backend.rs
│   │   │   ├── browser_canvas2d.rs
│   │   │   ├── browser_events.rs
│   │   │   ├── browser_svg_fetch.rs
│   │   │   ├── browser_svg.rs
│   │   │   ├── control_flow.rs
│   │   │   ├── events.rs
│   │   │   ├── lib.rs
│   │   │   ├── mock_backend.rs
│   │   │   ├── mock_dispatch.rs
│   │   │   ├── slots.rs
│   │   │   ├── static_ir.rs
│   │   │   ├── tree.rs
│   │   │   └── ua_css.rs
│   │   ├── tests/
│   │   │   └── web_dom_tests.rs
│   │   └── Cargo.toml
│   └── winit/
│       ├── src/
│       │   ├── app_icon.rs
│       │   ├── clipboard.rs
│       │   ├── cursor_routing.rs
│       │   ├── embed_panel_input.rs
│       │   ├── embed_panel.rs
│       │   ├── ime_adapter.rs
│       │   ├── launch.rs
│       │   ├── lib.rs
│       │   ├── multi_window_runner.rs
│       │   ├── multi_window.rs
│       │   ├── preview.rs
│       │   ├── session.rs
│       │   ├── softbuffer_presenter.rs
│       │   ├── tray_host.rs
│       │   ├── tray.rs
│       │   ├── window_helpers.rs
│       │   └── window_loop.rs
│       ├── tests/
│       │   ├── app_icon_and_tray.rs
│       │   └── winit_host_unit.rs
│       └── Cargo.toml
├── docs/
│   └── (10 entries)
├── editors/
│   └── (1 entries)
├── src/
│   ├── bin/
│   │   └── krui-bench.rs
│   ├── http_asset_loader.rs
│   └── lib.rs
├── tests/
│   └── (68 entries)
├── tools/
│   └── (9 entries)
├── web/
│   └── (4 entries)
├── .gitignore
├── AGENTS.md
├── ARCHITECTURE.md
├── Cargo.lock
├── Cargo.toml
├── CHANGELOG.md
├── clippy.toml
├── deny.toml
├── LICENSE-APACHE
├── LICENSE-MIT
└── README.md
```

### 1.2 500줄을 초과하는 `.rs` 파일 목록 (전체 43개)
> 워크스페이스 전역 기준: `crates/` 29개, `apps/` 4개, `tests/` 10개, `src/` 0개. (최대 559줄 — `AGENTS.md` 하드 상한 560줄 초과 파일 0개)

| 순위 | 줄 수 | 파일 경로 | 영역 |
|---:|---:|---|---|
| 1 | 559 | `crates/style/src/paint_types.rs` | `style` |
| 2 | 558 | `apps/showcase/src/controller/mod.rs` | `apps` |
| 3 | 558 | `crates/core/src/view_tree/input/events.rs` | `core` |
| 4 | 557 | `crates/renderer/src/wgpu_compositor_exec.rs` | `renderer` |
| 5 | 555 | `crates/preview/src/preflight.rs` | `preview` |
| 6 | 555 | `tests/m0_integration_and_budget.rs` | `tests` |
| 7 | 554 | `apps/showcase/src/runner.rs` | `apps` |
| 8 | 553 | `crates/style/src/layout_types.rs` | `style` |
| 9 | 550 | `crates/core/src/view_tree/paint_scene/paint.rs` | `core` |
| 10 | 550 | `crates/stylo-bridge/src/dom_mutations.rs` | `stylo-bridge` |
| 11 | 546 | `crates/compiler/src/element_attrs.rs` | `compiler` |
| 12 | 546 | `crates/core/src/view_tree/input/pointer_capture.rs` | `core` |
| 13 | 546 | `crates/text/src/lib.rs` | `text` |
| 14 | 544 | `crates/core/src/view_tree/dom/bindings.rs` | `core` |
| 15 | 544 | `tests/typography_metrics_and_ime_alignment.rs` | `tests` |
| 16 | 543 | `crates/core/src/view_tree/paint_scene/stacking_hit.rs` | `core` |
| 17 | 540 | `crates/core/src/view_tree/mod.rs` | `core` |
| 18 | 540 | `crates/text/src/rasterize.rs` | `text` |
| 19 | 538 | `crates/compiler/src/inline_style_slots.rs` | `compiler` |
| 20 | 537 | `crates/core/src/view_tree/paint_scene/paint_canvas.rs` | `core` |
| 21 | 536 | `crates/core/src/view_tree/input/scroll.rs` | `core` |
| 22 | 536 | `crates/signals/src/lib.rs` | `signals` |
| 23 | 535 | `crates/macros/src/static_codegen.rs` | `macros` |
| 24 | 535 | `tests/wave1_m3_ripple_and_pseudo_e2e.rs` | `tests` |
| 25 | 533 | `crates/stylo-bridge/src/taffy_conv.rs` | `stylo-bridge` |
| 26 | 531 | `crates/renderer/src/wgpu_compositor_emit.rs` | `renderer` |
| 27 | 530 | `crates/core/src/view_tree/style_bridge/restyle_sync.rs` | `core` |
| 28 | 529 | `crates/style/src/transform3d.rs` | `style` |
| 29 | 524 | `tests/css_compositor_transitions.rs` | `tests` |
| 30 | 524 | `tests/panel_live_preview_e2e.rs` | `tests` |
| 31 | 517 | `apps/showcase/src/bin/wasm_showcase/web_viewport3d_gpu.rs` | `apps` |
| 32 | 515 | `crates/stylo-bridge/src/computed_to_paint.rs` | `stylo-bridge` |
| 33 | 514 | `crates/core/src/view_tree/controls/forms.rs` | `core` |
| 34 | 514 | `crates/text/src/font_stacks.rs` | `text` |
| 35 | 512 | `apps/showcase/src/controller/canvas_studio.rs` | `apps` |
| 36 | 511 | `crates/cli/src/panel_bridge.rs` | `cli` |
| 37 | 509 | `crates/core/src/view_tree/controls/form_submit.rs` | `core` |
| 38 | 509 | `tests/c5_select_form_a11y.rs` | `tests` |
| 39 | 507 | `tests/phase5_dom_select_scroll_waker.rs` | `tests` |
| 40 | 505 | `crates/stylo-bridge/src/engine.rs` | `stylo-bridge` |
| 41 | 504 | `crates/preview/src/lib.rs` | `preview` |
| 42 | 502 | `crates/renderer/src/wgpu_compositor.rs` | `renderer` |
| 43 | 502 | `crates/style/src/transition_lerp.rs` | `style` |

---

## 2. 워크스페이스 및 크레이트별 `Cargo.toml` 핵심 내용

### 2.1 루트 `Cargo.toml` 전체

```toml
[package]
name = "krui"
version.workspace = true
edition.workspace = true
license.workspace = true
description = "KRui — A free, performance-first, cross-platform Rust GUI framework with compile-time HTML+CSS"

[lints]
workspace = true

[[bin]]
name = "krui-bench"
path = "src/bin/krui-bench.rs"
required-features = ["desktop"]

[features]
default = ["native-engine", "desktop", "tray", "http-assets"]
native-engine = [
    "dep:krui-core",
    "dep:krui-layout",
    "dep:krui-text",
    "dep:krui-a11y",
    "dep:krui-renderer",
    "dep:accesskit",
    "dep:image",
    "krui-ui-types/image-decode",
]
http-assets = ["native-engine", "dep:ureq"]
web-dom = ["dep:krui-web"]
web-gpu-3d = ["web-dom"]
desktop = ["native-engine", "krui-renderer/gpu", "dep:krui-winit", "dep:krui-engine-host", "dep:krui-bevy", "dep:pollster", "dep:wgpu", "dep:winit"]
tray = ["desktop", "krui-winit/tray"]
kiosk = ["native-engine"]
preview = ["desktop", "dep:krui-preview", "krui-winit/preview", "krui-core/preview", "krui-patterns/preview", "krui-macros/preview", "krui-style/preview", "krui-ui-types/preview"]

[dependencies]
krui-ui-types = { workspace = true }
krui-core = { workspace = true, optional = true }
krui-web = { workspace = true, optional = true }
krui-winit = { workspace = true, optional = true }
krui-patterns = { workspace = true }
krui-signals = { workspace = true }
krui-style = { workspace = true }
krui-macros = { workspace = true }
krui-layout = { workspace = true, optional = true }
krui-text = { workspace = true, optional = true }
krui-a11y = { workspace = true, optional = true }
krui-renderer = { workspace = true, optional = true }
krui-engine-host = { workspace = true, optional = true }
krui-bevy = { workspace = true, features = ["bevy-ecs"], optional = true }
krui-preview = { workspace = true, optional = true }
accesskit = { workspace = true, optional = true }
pollster = { workspace = true, optional = true }
wgpu = { workspace = true, optional = true }
winit = { workspace = true, optional = true }
image = { workspace = true, optional = true }

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
tokio = { workspace = true }
ureq = { workspace = true, optional = true }

[dev-dependencies]
krui-cli = { workspace = true }
krui-compiler = { workspace = true }
krui-engine-host = { workspace = true }
krui-preview = { workspace = true }
krui-ui = { workspace = true }
syn = { workspace = true }

[workspace]
resolver = "2"
members = [
    ".",
    "apps/showcase",
    "crates/signals",
    "crates/style",
    "crates/ui-types",
    "crates/ui",
    "crates/stylo-bridge",
    "crates/compiler",
    "crates/macros",
    "crates/layout",
    "crates/text",
    "crates/a11y",
    "crates/core",
    "crates/renderer",
    "crates/winit",
    "crates/patterns",
    "crates/preview",
    "crates/cli",
    "crates/android-ffi",
    "crates/kms",
    "crates/engine-host",
    "crates/bevy",
    "crates/web-dom",
]

[workspace.package]
version = "0.1.0"
edition = "2021"
license = "MIT OR Apache-2.0"
authors = ["KRui Contributors"]
repository = "https://github.com/krui-rs/krui"
rust-version = "1.91"

[workspace.dependencies]
krui-signals = { path = "crates/signals" }
krui-style = { path = "crates/style" }
krui-ui-types = { path = "crates/ui-types" }
krui-stylo-bridge = { path = "crates/stylo-bridge" }
krui-compiler = { path = "crates/compiler" }
krui-macros = { path = "crates/macros" }
krui-layout = { path = "crates/layout" }
krui-text = { path = "crates/text" }
krui-a11y = { path = "crates/a11y" }
krui-core = { path = "crates/core" }
krui-renderer = { path = "crates/renderer", default-features = false }
krui-winit = { path = "crates/winit" }
krui-patterns = { path = "crates/patterns" }
krui-preview = { path = "crates/preview" }
krui-cli = { path = "crates/cli" }
krui-kms = { path = "crates/kms" }
krui-engine-host = { path = "crates/engine-host" }
krui-bevy = { path = "crates/bevy" }
krui-web = { path = "crates/web-dom" }
krui-ui = { path = "crates/ui" }
krui = { path = "." }

# External pinned dependencies (Section 6: minimal, auditable, pure-Rust preferred)
taffy = { version = "0.15", default-features = false, features = ["std", "taffy_tree", "flexbox", "flexbox_balance", "grid", "block_layout", "content_size", "calc", "detailed_layout_info"] }
cosmic-text = "0.12.1"
swash = "0.1.19"
accesskit = "0.17.1"
tiny-skia = "0.11.4"
lyon_tessellation = "1.0.15"
lyon_path = "1.0.6"
wgpu = "23.0.1"
winit = "0.30.8"
pollster = "0.4.0"
bytemuck = { version = "1.21.0", features = ["derive"] }
proc-macro2 = "1.0.92"
quote = "1.0.38"
syn = { version = "2.0.90", features = ["full", "extra-traits", "visit"] }
unicode-bidi = "0.3.18"
unicode-segmentation = "1.12.0"
arboard = "3.4.1"
serde = { version = "1.0", features = ["derive"] }
postcard = { version = "1.1", features = ["use-std"] }
cssparser = "0.37.0"
softbuffer = "0.4.8"
accesskit_winit = "0.23.1"
slotmap = "1.0"
tokio = { version = "1.53", features = ["rt-multi-thread", "sync", "time", "net", "io-util"] }
image = { version = "0.25", default-features = false, features = ["png", "jpeg", "webp"] }
svgtypes = "0.15"
jni = "0.21"
tray-icon = { version = "0.26", default-features = false }
ureq = { version = "3", default-features = false, features = ["rustls"] }
winresource = "0.1"
toml = "1"

[profile.dev]
debug = "line-tables-only"

[profile.dev.package."*"]
opt-level = 2
debug = 0

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = "symbols"

[profile.kiosk]
inherits = "release"
opt-level = "z"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "symbols"

[profile.wasm-release]
inherits = "release"
opt-level = "z"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "symbols"

[workspace.lints.clippy]
# Debug & unfinished-code guardrails (production unwrap/expect/panic denied via crate-root cfg_attr)
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"

# Complexity, size, nesting, and boolean-flag guardrails (thresholds in root clippy.toml)
cognitive_complexity = "deny"
too_many_lines = "deny"
too_many_arguments = "deny"
excessive_nesting = "deny"
struct_excessive_bools = "deny"
fn_params_excessive_bools = "deny"

# Control-flow & attribute discipline
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
manual_let_else = "deny"
collapsible_if = "deny"
collapsible_match = "deny"
```

### 2.2 `crates/*/Cargo.toml` (`[package]` 이름 · `[features]` · `[dependencies]` · `[target.*.dependencies]`)

### `crates/a11y/Cargo.toml`
```toml
[package]
name = "krui-a11y"
[dependencies]
accesskit = { workspace = true }
krui-layout = { workspace = true }
```

### `crates/android-ffi/Cargo.toml`
```toml
[package]
name = "krui-android-ffi"
[dependencies]
krui-signals = { workspace = true }
krui-style = { workspace = true }
krui-core = { workspace = true }
krui-renderer = { workspace = true }
jni = { workspace = true }
krui-preview = { workspace = true, optional = true }
krui-compiler = { workspace = true, optional = true }

[features]
default = []
preview = ["krui-core/preview", "dep:krui-preview", "dep:krui-compiler"]
```

### `crates/bevy/Cargo.toml`
```toml
[package]
name = "krui-bevy"
[features]
default = []
bevy-ecs = ["dep:bevy_ecs", "dep:bevy_app"]

[dependencies]
krui-core = { workspace = true }
krui-engine-host = { workspace = true }
krui-renderer = { workspace = true, features = ["gpu"] }
krui-signals = { workspace = true }
krui-style = { workspace = true }
tokio = { workspace = true }
wgpu = { workspace = true }
bevy_ecs = { version = "0.15", optional = true }
bevy_app = { version = "0.15", optional = true }
```

### `crates/cli/Cargo.toml`
```toml
[package]
name = "krui-cli"
[dependencies]
krui-compiler = { workspace = true, features = ["preview"] }
krui-core = { workspace = true, features = ["preview"] }
krui-preview = { workspace = true }
krui-renderer = { workspace = true }
krui-signals = { workspace = true }
krui-style = { workspace = true, features = ["preview"] }
krui-text = { workspace = true }
```

### `crates/compiler/Cargo.toml`
```toml
[package]
name = "krui-compiler"
[features]
default = []
preview = ["krui-style/preview", "dep:serde", "dep:postcard"]

[dependencies]
krui-style = { workspace = true }
svgtypes = { workspace = true }
toml = { workspace = true }
serde = { workspace = true, optional = true }
postcard = { workspace = true, optional = true }
```

### `crates/core/Cargo.toml`
```toml
[package]
name = "krui-core"
[features]
default = []
preview = ["krui-ui-types/preview"]

[dependencies]
krui-signals = { workspace = true }
krui-style = { workspace = true }
krui-ui-types = { workspace = true, features = ["image-decode", "svg-runtime"] }
krui-stylo-bridge = { workspace = true }
krui-layout = { workspace = true }
krui-text = { workspace = true }
krui-a11y = { workspace = true }
image = { workspace = true }
accesskit = { workspace = true }
taffy = { workspace = true }
unicode-segmentation = { workspace = true }
slotmap = { workspace = true }
```

### `crates/engine-host/Cargo.toml`
```toml
[package]
name = "krui-engine-host"
[dependencies]
krui-core = { workspace = true }
krui-renderer = { workspace = true, features = ["gpu"] }
krui-signals = { workspace = true }
krui-style = { workspace = true }
tokio = { workspace = true }
wgpu = { workspace = true }
```

### `crates/kms/Cargo.toml`
```toml
[package]
name = "krui-kms"
[dependencies]
krui-core = { workspace = true }
krui-renderer = { workspace = true }
krui-signals = { workspace = true }
krui-style = { workspace = true }
```

### `crates/layout/Cargo.toml`
```toml
[package]
name = "krui-layout"
[dependencies]
krui-style = { workspace = true }
krui-stylo-bridge = { workspace = true }
slotmap = { workspace = true }
taffy = { workspace = true }
```

### `crates/macros/Cargo.toml`
```toml
[package]
name = "krui-macros"
[features]
default = []
preview = []

[dependencies]
image = { workspace = true }
krui-compiler = { workspace = true }
krui-style = { workspace = true }
krui-ui-types = { workspace = true }
proc-macro2 = { workspace = true }
quote = { workspace = true }
syn = { workspace = true }
```

### `crates/patterns/Cargo.toml`
```toml
[package]
name = "krui-patterns"
[features]
default = []
preview = ["krui-ui-types/preview", "krui-macros/preview"]

[dependencies]
krui-signals = { workspace = true }
krui-ui-types = { workspace = true }
krui-macros = { workspace = true }

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
tokio = { workspace = true }
```

### `crates/preview/Cargo.toml`
```toml
[package]
name = "krui-preview"
[dependencies]
krui-compiler = { workspace = true, features = ["preview"] }
krui-core = { workspace = true, features = ["preview"] }
krui-layout = { workspace = true }
krui-signals = { workspace = true }
krui-style = { workspace = true, features = ["preview"] }
krui-text = { workspace = true }
krui-ui-types = { workspace = true, features = ["svg-runtime"] }
serde = { workspace = true }
postcard = { workspace = true }
```

### `crates/renderer/Cargo.toml`
```toml
[package]
name = "krui-renderer"
[features]
default = ["gpu"]
gpu = ["dep:bytemuck", "dep:lyon_tessellation", "dep:lyon_path", "dep:pollster", "dep:wgpu"]

[dependencies]
krui-core = { workspace = true }
krui-style = { workspace = true }
krui-layout = { workspace = true }
krui-text = { workspace = true }
tiny-skia = { workspace = true }
bytemuck = { workspace = true, optional = true }
lyon_tessellation = { workspace = true, optional = true }
lyon_path = { workspace = true, optional = true }
wgpu = { workspace = true, optional = true }
pollster = { workspace = true, optional = true }
```

### `crates/signals/Cargo.toml`
```toml
[package]
name = "krui-signals"
[dependencies]
slotmap = { workspace = true }

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
tokio = { workspace = true }
```

### `crates/style/Cargo.toml`
```toml
[package]
name = "krui-style"
[features]
default = []
preview = ["dep:serde"]

[dependencies]
krui-signals = { workspace = true }
serde = { workspace = true, optional = true }
```

### `crates/stylo-bridge/Cargo.toml`
```toml
[package]
name = "krui-stylo-bridge"
[dependencies]
krui-style = { workspace = true }
style = { package = "stylo", version = "0.22.0" }
stylo_atoms = "0.22.0"
stylo_dom = "0.22.0"
stylo_static_prefs = "0.22.0"
stylo_taffy = "0.3.0-beta.4"
stylo_traits = "0.22.0"
selectors = "0.41.0"
web_atoms = "0.3.0"
taffy = { workspace = true }
cssparser = "0.38"
euclid = "0.22"
app_units = "0.7"
url = "2.5"
```

### `crates/text/Cargo.toml`
```toml
[package]
name = "krui-text"
[dependencies]
krui-style = { workspace = true }
cosmic-text = { workspace = true }
swash = { workspace = true }
unicode-bidi = { workspace = true }
unicode-segmentation = { workspace = true }
```

### `crates/ui/Cargo.toml`
```toml
[package]
name = "krui-ui"
[features]
default = []
preview = ["krui-ui-types/preview", "krui-patterns/preview"]

[dependencies]
krui-signals = { workspace = true }
krui-patterns = { workspace = true }
krui-style = { workspace = true }
krui-ui-types = { workspace = true }
```

### `crates/ui-types/Cargo.toml`
```toml
[package]
name = "krui-ui-types"
[features]
default = []
preview = []
image-decode = ["dep:image"]
svg-runtime = ["dep:svgtypes"]

[dependencies]
krui-signals = { workspace = true }
krui-style = { workspace = true }
image = { workspace = true, optional = true }
svgtypes = { workspace = true, optional = true }
```

### `crates/web-dom/Cargo.toml`
```toml
[package]
name = "krui-web"
[dependencies]
krui-signals = { workspace = true }
krui-style = { workspace = true }
krui-ui-types = { workspace = true }

[target.'cfg(target_arch = "wasm32")'.dependencies]
wasm-bindgen = "=0.2.130"
wasm-bindgen-futures = "0.4"
js-sys = "0.3"
web-sys = { version = "0.3", features = [
    "AddEventListenerOptions",
    "Attr",
    "Blob",
    "BlobPropertyBag",
    "CanvasGradient",
    "CanvasRenderingContext2d",
    "CanvasWindingRule",
    "Comment",
    "CompositionEvent",
    "CssStyleDeclaration",
    "console",
    "Document",
    "DomParser",
    "DomRect",
    "DomTokenList",
    "Element",
    "Event",
    "EventTarget",
    "FocusEvent",
    "HtmlButtonElement",
    "HtmlCanvasElement",
    "HtmlElement",
    "HtmlHeadElement",
    "HtmlImageElement",
    "HtmlInputElement",
    "HtmlOptionElement",
    "HtmlSelectElement",
    "HtmlStyleElement",
    "HtmlTextAreaElement",
    "ImageData",
    "InputEvent",
    "KeyboardEvent",
    "MediaQueryList",
    "MouseEvent",
    "NamedNodeMap",
    "Node",
    "PointerEvent",
    "ResizeObserver",
    "ResizeObserverEntry",
    "Response",
    "SupportedType",
    "SvgElement",
    "Text",
    "Url",
    "WheelEvent",
    "Window",
] }
```

### `crates/winit/Cargo.toml`
```toml
[package]
name = "krui-winit"
[features]
default = ["gpu"]
gpu = ["krui-renderer/gpu", "dep:wgpu"]
tray = ["dep:tray-icon"]
preview = ["dep:krui-preview", "krui-core/preview", "krui-style/preview"]

[dependencies]
krui-core = { workspace = true }
krui-a11y = { workspace = true }
krui-signals = { workspace = true }
krui-style = { workspace = true }
krui-renderer = { workspace = true }
krui-preview = { workspace = true, optional = true }
accesskit = { workspace = true }
accesskit_winit = { workspace = true }
arboard = { workspace = true }
image = { workspace = true }
softbuffer = { workspace = true }
tray-icon = { workspace = true, optional = true }
wgpu = { workspace = true, optional = true }
winit = { workspace = true }

[target.'cfg(target_os = "linux")'.dependencies]
tray-icon = { version = "0.26", default-features = false, features = ["ksni"], optional = true }
```

---

## 3. 실제 의존성 트리 검증 (`cargo tree`)

### 3.1 `cargo tree --target wasm32-unknown-unknown --no-default-features --features web-dom -p krui`

#### (a) 전체 줄 수 및 금지 후보 grep (`stylo|taffy|cosmic-text|tiny-skia|krui-core|image`)
> 참고: 기본 `cargo tree`는 루트 `krui`의 `[dev-dependencies]`(`krui-cli`, `krui-engine-host`, `krui-preview`)와 호스트 `proc-macro`(`krui-macros -> image`)를 함께 표시합니다. 이 때문에 기본 출력에서는 `35`건이 매칭되며, `[dev-dependencies]`의 `krui-core`가 `krui-ui-types/image-decode` 피처를 통일(unify)시켜 `krui-patterns -> krui-ui-types` 아래에 `image`가 노출됩니다.

```text
WASM_FULL_LINES=668
WASM_FORBIDDEN_GREP_COUNT=35
│   ├── image v0.25.10
│   │   ├── image-webp v0.2.4
│       ├── image v0.25.10
│       │   ├── image-webp v0.2.4
│   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core)
│   │   ├── image v0.25.10 (*)
│   │   │       ├── krui-stylo-bridge v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\stylo-bridge)
│   │   │       │   ├── stylo v0.22.0
│   │   │       │   │   ├── stylo_atoms v0.22.0
│   │   │       │   │   ├── stylo_derive v0.22.0 (proc-macro)
│   │   │       │   │   ├── stylo_dom v0.22.0
│   │   │       │   │   │   └── stylo_malloc_size_of v0.22.0
│   │   │       │   │   ├── stylo_malloc_size_of v0.22.0 (*)
│   │   │       │   │   ├── stylo_static_prefs v0.22.0
│   │   │       │   │   ├── stylo_traits v0.22.0
│   │   │       │   │   │   ├── stylo_atoms v0.22.0 (*)
│   │   │       │   │   │   ├── stylo_malloc_size_of v0.22.0 (*)
│   │   │       │   ├── stylo_atoms v0.22.0 (*)
│   │   │       │   ├── stylo_dom v0.22.0 (*)
│   │   │       │   ├── stylo_static_prefs v0.22.0 (*)
│   │   │       │   ├── stylo_taffy v0.3.0-beta.4
│   │   │       │   │   ├── stylo v0.22.0 (*)
│   │   │       │   │   ├── stylo_atoms v0.22.0 (*)
│   │   │       │   │   └── taffy v0.15.1
│   │   │       │   ├── stylo_traits v0.22.0 (*)
│   │   │       │   ├── taffy v0.15.1 (*)
│   │   │       └── taffy v0.15.1 (*)
│   │   ├── krui-stylo-bridge v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\stylo-bridge) (*)
│   │   │   ├── cosmic-text v0.12.1
│   │   ├── taffy v0.15.1 (*)
│   │   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
│   │   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
│   │   ├── tiny-skia v0.11.4
│   │   │   └── tiny-skia-path v0.11.4
│   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
```

#### (b) `--depth 3` 출력 (기본 엣지 포함)

```text
krui v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui)
├── krui-macros v0.1.0 (proc-macro) (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\macros)
│   ├── image v0.25.10
│   │   ├── bytemuck v1.25.2
│   │   ├── byteorder-lite v0.1.0
│   │   ├── image-webp v0.2.4
│   │   ├── moxcms v0.8.1
│   │   ├── num-traits v0.2.19
│   │   │   [build-dependencies]
│   │   ├── png v0.18.1
│   │   ├── zune-core v0.5.3
│   │   └── zune-jpeg v0.5.15
│   ├── krui-compiler v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\compiler)
│   │   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style)
│   │   ├── svgtypes v0.15.3
│   │   └── toml v1.2.2+spec-1.1.0
│   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   ├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types)
│   │   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals)
│   │   └── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   ├── proc-macro2 v1.0.107
│   │   └── unicode-ident v1.0.27
│   ├── quote v1.0.47
│   │   └── proc-macro2 v1.0.107 (*)
│   └── syn v2.0.119
│       ├── proc-macro2 v1.0.107 (*)
│       ├── quote v1.0.47 (*)
│       └── unicode-ident v1.0.27
├── krui-patterns v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\patterns)
│   ├── krui-macros v0.1.0 (proc-macro) (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\macros) (*)
│   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals)
│   │   └── slotmap v1.1.1
│   │       [build-dependencies]
│   └── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types)
│       ├── image v0.25.10
│       ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│       ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style)
│       └── svgtypes v0.15.3
├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
└── krui-web v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\web-dom)
    ├── js-sys v0.3.107
    │   ├── cfg-if v1.0.5
    │   ├── futures-util v0.3.34
    │   └── wasm-bindgen v0.2.130
    │       [build-dependencies]
    ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
    ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
    ├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
    ├── wasm-bindgen v0.2.130 (*)
    ├── wasm-bindgen-futures v0.4.80
    │   ├── js-sys v0.3.107 (*)
    │   └── wasm-bindgen v0.2.130 (*)
    └── web-sys v0.3.107
        ├── js-sys v0.3.107 (*)
        └── wasm-bindgen v0.2.130 (*)
[dev-dependencies]
├── krui-cli v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\cli)
│   ├── krui-compiler v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\compiler)
│   │   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   │   ├── postcard v1.1.3
│   │   ├── serde v1.0.229
│   │   ├── svgtypes v0.15.3 (*)
│   │   └── toml v1.2.2+spec-1.1.0
│   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core)
│   │   ├── accesskit v0.17.1
│   │   ├── image v0.25.10 (*)
│   │   ├── krui-a11y v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\a11y)
│   │   ├── krui-layout v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\layout)
│   │   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│   │   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   │   ├── krui-stylo-bridge v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\stylo-bridge)
│   │   ├── krui-text v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\text)
│   │   ├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
│   │   ├── slotmap v1.1.1 (*)
│   │   ├── taffy v0.15.1
│   │   └── unicode-segmentation v1.13.3
│   ├── krui-preview v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\preview)
│   │   ├── krui-compiler v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\compiler) (*)
│   │   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
│   │   ├── krui-layout v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\layout) (*)
│   │   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│   │   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   │   ├── krui-text v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\text) (*)
│   │   ├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
│   │   ├── postcard v1.1.3 (*)
│   │   └── serde v1.0.229 (*)
│   ├── krui-renderer v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\renderer)
│   │   ├── bytemuck v1.25.2
│   │   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
│   │   ├── krui-layout v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\layout) (*)
│   │   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   │   ├── krui-text v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\text) (*)
│   │   ├── lyon_path v1.0.19
│   │   ├── lyon_tessellation v1.0.23
│   │   ├── pollster v0.4.0
│   │   ├── tiny-skia v0.11.4
│   │   └── wgpu v23.0.1
│   │       [build-dependencies]
│   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   └── krui-text v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\text) (*)
├── krui-compiler v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\compiler) (*)
├── krui-engine-host v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\engine-host)
│   ├── krui-core v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\core) (*)
│   ├── krui-renderer v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\renderer) (*)
│   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   ├── tokio v1.54.1
│   │   ├── bytes v1.12.1
│   │   ├── mio v1.2.5
│   │   └── pin-project-lite v0.2.17
│   └── wgpu v23.0.1 (*)
├── krui-preview v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\preview) (*)
├── krui-ui v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui)
│   ├── krui-patterns v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\patterns) (*)
│   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│   ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
│   └── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
└── syn v2.0.119
    ├── proc-macro2 v1.0.107
    │   └── unicode-ident v1.0.27
    ├── quote v1.0.47
    │   └── proc-macro2 v1.0.107 (*)
    └── unicode-ident v1.0.27
```

#### (c) 참고 검증: 순수 WASM 런타임 타깃 그래프 (`-e normal,no-proc-macro`)
> 실제 WASM 바이너리에 링크되는 런타임 의존성만 확인한 결과, `stylo|taffy|cosmic-text|tiny-skia|krui-core|image` 매칭은 **0건**입니다.

```text
krui v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui)
├── krui-patterns v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\patterns)
│   ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals)
│   │   └── slotmap v1.1.1
│   └── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types)
│       ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
│       └── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style)
│           └── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
└── krui-web v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\web-dom)
    ├── js-sys v0.3.107
    │   ├── cfg-if v1.0.5
    │   ├── futures-util v0.3.34
    │   │   ├── futures-core v0.3.34
    │   │   ├── futures-task v0.3.34
    │   │   ├── pin-project-lite v0.2.17
    │   │   └── slab v0.4.12
    │   └── wasm-bindgen v0.2.130
    │       ├── cfg-if v1.0.5
    │       └── wasm-bindgen-shared v0.2.130
    │           └── unicode-ident v1.0.27
    ├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
    ├── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style) (*)
    ├── krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types) (*)
    ├── wasm-bindgen v0.2.130 (*)
    ├── wasm-bindgen-futures v0.4.80
    │   ├── js-sys v0.3.107 (*)
    │   └── wasm-bindgen v0.2.130 (*)
    └── web-sys v0.3.107
        ├── js-sys v0.3.107 (*)
        └── wasm-bindgen v0.2.130 (*)
```

### 3.2 `cargo tree -p krui-style --depth 2`

```text
krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style)
└── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals)
    ├── slotmap v1.1.1
    │   [build-dependencies]
    └── tokio v1.54.1
```

### 3.3 `cargo tree -p krui-ui-types --depth 2`

```text
krui-ui-types v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\ui-types)
├── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals)
│   ├── slotmap v1.1.1
│   │   [build-dependencies]
│   └── tokio v1.54.1
└── krui-style v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\style)
    └── krui-signals v0.1.0 (C:\Users\Kim Bohyun\Desktop\Projects\KRui\crates\signals) (*)
```

---

## 4. 모듈 경계 및 공개 API 표면 (구현 본문 제외)

### 4.1 루트 `src/lib.rs` (`#[cfg(feature = ...)]` 분기 · `pub use` · 타입 별칭 · `__private`)
> 구현 본문(`KruiBindableSignal`의 각 `impl` 블록)은 생략하고 선언·재내보내기·피처 분기만 원문 그대로 발췌했습니다.

```rust
#[cfg(all(feature = "native-engine", feature = "web-dom"))]
compile_error!("Features `native-engine` and `web-dom` are mutually exclusive.");

#[cfg(not(any(feature = "native-engine", feature = "web-dom")))]
compile_error!("Enable either `native-engine` (default) or `web-dom`.");

extern crate self as krui;

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
pub mod http_asset_loader;

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
pub use http_asset_loader::HttpAssetLoader;
pub use krui_ui_types::{decode_svg_data_uri, is_data_uri, is_remote_url, AssetLoader};

pub use krui_ui_types::{
    prevent_default_key, prevent_default_wheel, ButtonKind, CanvasCommand, CanvasContext2D,
    CanvasDraw, CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasRedrawMode, CanvasTextAlign, ClickBinding, ClickTarget, DecodedImage, ExternalTextureId,
    ImageId, ImageSource, InputKind, InputTarget, KeydownOutcome, LayoutRect, Mods, PathSegment,
    PointerButton, PointerEvent, PointerHandler, PointerTarget, Size, SvgColor, SvgVectorOp,
    SvgVectorTemplate, WheelEvent, WheelHandler, WheelTarget,
};

#[cfg(feature = "native-engine")]
pub use krui_a11y::{A11yNodeDescriptor, AccessibilityEngine, SemanticRole};
#[cfg(feature = "native-engine")]
pub use krui_core::{
    caret_rect, collect_widget_hotspots, key_name_for_keydown, next_spatial_focus, route_key,
    route_key_with_repeat, utf16_to_utf8_offset, utf16_to_utf8_range, utf8_to_utf16_offset,
    utf8_to_utf16_range, validate_external_file_path, A11yId, ActiveBackendKind, BranchMountFn,
    CalibrationPair, DrawPrimitive, DynamicSlotBuffer, DynamicSlotOverride, EditingState,
    EditorActionKind, ExtensibleEvent, FocusOrigin, FocusState, FocusableCandidate,
    FrameRenderStats, GpuResourceLimits, Hangul2BulsikAutomaton, HangulStep, HoveredCursorKind,
    ImeEvent, ImeState, KeyAction, KeyInfo, NodeId, PaintScene, PaintScenePool,
    RenderBackendPreference, SpatialNavDirection, TextEditSnapshot, TextInputHost,
    TouchCalibrationMatrix, TouchPhaseKind, ViewFragment, ViewTree, ViewportInsets,
    WidgetActionBinding, WidgetHotspot, WidgetRenderConfig, WidgetSizeClass, WidgetSnapshot,
    A11Y_ID_OFFSET, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE, TOUCH_SLOP_PX,
};
#[cfg(all(feature = "native-engine", feature = "preview"))]
pub use krui_core::{
    normalize_preview_path_key, CallError, DynCommand, DynInputHandler, DynSignal,
    InspectedNodeInfo, IntoRegistryValue, PreviewSavedNodes, Registry, RegistryFieldExt,
    RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef, SavedPreviewNode,
    ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value,
};
#[cfg(feature = "native-engine")]
pub use krui_layout::{LayoutEngine, TextContext};
pub use krui_macros::{controller, include_krui, krui, store_msg};
#[cfg(feature = "preview")]
pub use krui_patterns::StoreMsgRegistry;
pub use krui_patterns::{
    view_model, AppStateExt, AsyncCommandDone, ClickActionResult, Command, EffectDoneCallback,
    Effects, FromAppState, InputCommand, Store,
};
#[cfg(feature = "native-engine")]
pub use krui_renderer::convert_rgba8_to_rgb565_le_dithered;
#[cfg(all(feature = "native-engine", feature = "desktop"))]
pub use krui_renderer::{
    AdaptiveRenderer, DualGlyphAtlas, GpuContext, RendererBackend, TinySkiaRenderer, WgpuRenderer,
    WindowSurfacePresenter,
};
#[cfg(all(feature = "native-engine", not(feature = "desktop")))]
pub use krui_renderer::{AdaptiveRenderer, RendererBackend, TinySkiaRenderer};
pub use krui_signals::{
    batch, current_runtime_id, current_wake_handle, debug_stats, poll_async_tasks,
    register_async_poller, reset_reactive_runtime, set_ui_waker, step_analytical_spring,
    total_subscriber_executions, untracked, wake_ui_loop, Computed, ComputedId, Effect, EffectId,
    FastPathTransform, FrameClock, FrameTick, IntoKruiTemplateScalar, KruiBoolCondition,
    KruiIterableSource, KruiLoopItem, KruiTemplateScalar, ReactiveSession, RuntimeId, RuntimeStats,
    Scope, ScopeId, SessionWakeHandle, Signal, SignalId, SubscriberId, UiWaker,
};
#[cfg(not(target_arch = "wasm32"))]
pub use krui_signals::{
    init_async_runtime_mode, spawn_tokio_interval, spawn_tokio_stream, spawn_tokio_task,
    spawn_tokio_task_with_status, tokio_handle, tokio_runtime, AsyncRuntimeMode, AsyncTaskHandle,
    StreamSink,
};
pub use krui_style::{
    is_bidi_control_char, sanitize_untrusted_text, Affine2, AlignItems, AnimationDirection,
    AnimationFillMode, AnimationSpec, BoxShadow, Color, ColorDepthBits, ColorScheme,
    ColorSchemePreference, CompiledStyle, CornerRadii, CssFilterEffect, CursorStyle, DamageRect,
    DamageTrackingMode, Dimension, DisplayMode, DisplayShape, DynamicSlotId, Edges, FlexDirection,
    FontFamilyStack, GridTrack, GridTrackList, InheritedTextProps, InsetEdges, JustifyContent,
    KeyframeStop, KeyframesDef, LayoutPatchOp, LayoutStyle, LinearGradient, ObjectFit,
    OverflowMode, PaintPatchOp, PaintStyle, PositionMode, ReducedMotionPreference,
    RootProfileAttrs, TextAlign, TextDirection, TextPatchOp, TextStyle, TierProfile, Transform2D,
    TransitionCurve, TransitionMask, TransitionSpec, UserSelect, MAX_GRID_TRACKS,
};
#[cfg(feature = "native-engine")]
pub use krui_text::{
    compute_ime_visuals, DecodedGlyphBitmap, ImeUnderlineSegment, ImeVisualGeometry,
    RasterizedGlyph, RichTextSpan, ShapedTextLayout, TextEditBuffer, TextEngine, TextLineMetrics,
};
#[cfg(feature = "web-dom")]
pub use krui_web::{
    DomBackend, DomMutation, DomNodeId as NodeId, MockDomBackend,
    WebBranchMountFn as BranchMountFn, WebDomTree as ViewTree, WebMount,
    WebViewFragment as ViewFragment,
};
#[cfg(feature = "preview")]
pub use krui_winit::preview;
#[cfg(feature = "preview")]
pub use krui_winit::preview as dev_hot_reload;
#[cfg(feature = "desktop")]
pub use krui_winit::{
    apply_key_action, compute_idle_control_flow, compute_tray_aware_idle_control_flow,
    compute_window_idle_control_flow, get_clipboard_text, ime_event_from_winit,
    is_dev_hot_reload_enabled, key_info_from_logical_key, key_info_from_winit,
    pack_premultiplied_rgba_to_softbuffer_u32, resolve_close_request_command, run_app_window,
    run_app_window_with_hooks, run_app_window_with_options, set_clipboard_text,
    sync_window_ime_cursor_area, touch_phase_from_winit, AppIcon, AppIconError, CloseBehavior,
    EngineSession, FrameTelemetry, KruiMultiWindowEvent, KruiWinitEvent, MultiWindowApp,
    SoftbufferPresenter, TrayClickButton, TrayConfig, TrayEvent, TrayIdleState, TrayMenuItem,
    WindowCommand, WindowEventHooks, WindowOptions, WindowSpec, WinitTextInputHost,
    CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ,
};
#[cfg(not(target_arch = "wasm32"))]
pub use tokio;

/// Two-way `bind:value` conversion helper supporting `Signal<String>` as well as numeric/bool `Signal<T>`.
pub trait KruiBindableSignal {
    /// Parses `raw` and updates the underlying signal if parsing succeeds.
    fn set_from_krui_input(&self, raw: String);
}
/// Internal crate namespace reserved for procedural macro code generation (`krui-macros`).
///
/// Application code must not depend on `__private` directly; prefer top-level `krui::*` types.
#[doc(hidden)]
pub mod __private {
    #[cfg(feature = "native-engine")]
    pub use krui_a11y as a11y;
    #[cfg(feature = "native-engine")]
    pub use krui_core as core;
    #[cfg(feature = "native-engine")]
    pub use krui_layout as layout;
    pub use krui_patterns as patterns;
    #[cfg(feature = "native-engine")]
    pub use krui_renderer as renderer;
    pub use krui_signals as signals;
    pub use krui_style as style;
    #[cfg(feature = "native-engine")]
    pub use krui_text as text;
    #[cfg(feature = "web-dom")]
    pub use krui_web as core;
    #[cfg(feature = "desktop")]
    pub use krui_winit as winit;
    #[cfg(not(target_arch = "wasm32"))]
    pub use tokio;
}

/// Mounts a static local `<svg src="..."/>` resource (`include_bytes!` on native, `fetch()` on web).
#[cfg(feature = "native-engine")]
#[macro_export]
#[doc(hidden)]
macro_rules! __krui_mount_static_svg {
    ($tree:expr, $node_id:expr, $abs_path:expr, $_rel_path:expr) => {
        $crate::__private::core::static_ir::mount_static_svg_bytes(
            $tree,
            $node_id,
            include_bytes!($abs_path),
        )
    };
}

/// Mounts a static local `<svg src="..."/>` resource (`include_bytes!` on native, `fetch()` on web).
#[cfg(feature = "web-dom")]
#[macro_export]
#[doc(hidden)]
macro_rules! __krui_mount_static_svg {
    ($tree:expr, $node_id:expr, $_abs_path:expr, $rel_path:expr) => {
        $tree.set_node_svg_src($node_id, $rel_path)
    };
}
```

### 4.2 `crates/ui-types/src/lib.rs` 공개 모듈 · 재내보내기 및 핵심 선언부

#### `crates/ui-types/src/lib.rs` 전문
```rust
//! # `krui-ui-types`
//!
//! Lightweight, `#![forbid(unsafe_code)]` shared types used by both the native KRui engine
//! (`krui-core`) and the browser native DOM backend (`krui-web`), plus `krui-patterns`.
//!
//! Contains zero heavy dependencies (`stylo`, `taffy`, `cosmic-text`, `tiny-skia`, `wgpu`).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod asset_loader;
pub mod canvas_2d;
pub mod canvas_2d_dash;
pub mod canvas_2d_draw;
pub mod canvas_2d_extras;
pub mod canvas_2d_types;
pub mod events;
pub mod hangul_automaton;
pub mod media;
#[cfg(feature = "preview")]
pub mod registry;
pub mod static_ir;
pub mod svg_codec;
#[cfg(feature = "svg-runtime")]
pub mod svg_runtime_parse;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_path;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_xml;

pub use asset_loader::{
    decode_svg_data_uri, is_data_uri, is_remote_url, AssetLoader, MAX_SVG_ASSET_BYTES,
};
pub use canvas_2d::{
    CanvasCommand, CanvasContext2D, CanvasDraw, CanvasFillRule, CanvasLineCap, CanvasLineJoin,
    CanvasRedrawMode, PathSegment, Size,
};
pub use canvas_2d_extras::{CanvasGradient, CanvasGradientStop, CanvasTextAlign};
pub use events::{
    clear_prevent_default_key, clear_prevent_default_wheel, prevent_default_key,
    prevent_default_wheel, take_prevent_default_key, take_prevent_default_wheel, ButtonKind,
    ClickBinding, ClickTarget, InputKind, InputTarget, KeydownOutcome, Mods, PointerButton,
    PointerEvent, PointerHandler, PointerTarget, WheelEvent, WheelHandler, WheelTarget,
};
pub use hangul_automaton::{Hangul2BulsikAutomaton, HangulStep};
pub use krui_style::LayoutRect;
pub use media::{
    compute_object_fit_placement, DecodedImage, ExternalTextureId, ImageId, ImageSource, SvgColor,
    SvgVectorOp, SvgVectorTemplate,
};
#[cfg(feature = "preview")]
pub use registry::{
    CallError, DynCommand, DynInputHandler, DynSignal, IntoRegistryValue, Registry,
    RegistryFieldExt, RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef,
    ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value,
};
pub use static_ir::{
    StaticAttrDesc, StaticButtonKind, StaticDocumentDesc, StaticInputKind, StaticNodeDesc,
    StaticNodeKind, StaticSelectOptDesc,
};
pub use svg_codec::{decode_svg_template_compact, encode_svg_template_compact};
#[cfg(feature = "svg-runtime")]
pub use svg_runtime_parse::parse_svg_markup_to_template;
```

#### `crates/ui-types/src/` 내 공개 `trait` / `struct` / `enum` / `type` 선언부 (57개)
| 파일 | 줄 | 선언부 |
|---|---:|---|
| `crates/ui-types/src/asset_loader.rs` | 7 | `pub trait AssetLoader: Send + Sync { ... }` |
| `crates/ui-types/src/canvas_2d.rs` | 14 | `pub struct CanvasContext2D { ... }` |
| `crates/ui-types/src/canvas_2d_extras.rs` | 11 | `pub struct CanvasGradientStop { ... }` |
| `crates/ui-types/src/canvas_2d_extras.rs` | 20 | `pub enum CanvasGradient { ... }` |
| `crates/ui-types/src/canvas_2d_extras.rs` | 214 | `pub enum CanvasTextAlign { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 11 | `pub struct Size { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 29 | `pub struct CanvasDraw { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 56 | `pub enum CanvasRedrawMode { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 65 | `pub enum PathSegment { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 119 | `pub enum CanvasLineCap { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 131 | `pub enum CanvasLineJoin { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 143 | `pub enum CanvasFillRule { ... }` |
| `crates/ui-types/src/canvas_2d_types.rs` | 153 | `pub enum CanvasCommand { ... }` |
| `crates/ui-types/src/events.rs` | 44 | `pub trait KeydownOutcome { ... }` |
| `crates/ui-types/src/events.rs` | 63 | `pub enum ButtonKind { ... }` |
| `crates/ui-types/src/events.rs` | 77 | `pub enum InputKind { ... }` |
| `crates/ui-types/src/events.rs` | 93 | `pub struct Mods { ... }` |
| `crates/ui-types/src/events.rs` | 118 | `pub enum PointerButton { ... }` |
| `crates/ui-types/src/events.rs` | 161 | `pub struct PointerEvent { ... }` |
| `crates/ui-types/src/events.rs` | 188 | `pub struct WheelEvent { ... }` |
| `crates/ui-types/src/events.rs` | 207 | `pub struct PointerHandler(pub Rc<dyn Fn(PointerEvent)>);` |
| `crates/ui-types/src/events.rs` | 223 | `pub struct WheelHandler(pub Rc<dyn Fn(WheelEvent) -> bool>);` |
| `crates/ui-types/src/events.rs` | 242 | `pub trait ClickTarget { ... }` |
| `crates/ui-types/src/events.rs` | 269 | `pub struct ClickBinding { ... }` |
| `crates/ui-types/src/events.rs` | 288 | `pub trait InputTarget { ... }` |
| `crates/ui-types/src/events.rs` | 314 | `pub trait PointerTarget { ... }` |
| `crates/ui-types/src/events.rs` | 347 | `pub trait WheelTarget { ... }` |
| `crates/ui-types/src/hangul_automaton.rs` | 21 | `pub struct HangulStep { ... }` |
| `crates/ui-types/src/hangul_automaton.rs` | 36 | `pub struct Hangul2BulsikAutomaton { ... }` |
| `crates/ui-types/src/media.rs` | 15 | `pub struct ImageId(pub u64);` |
| `crates/ui-types/src/media.rs` | 19 | `pub struct ExternalTextureId(pub u32);` |
| `crates/ui-types/src/media.rs` | 23 | `pub struct DecodedImage { ... }` |
| `crates/ui-types/src/media.rs` | 79 | `pub enum ImageSource { ... }` |
| `crates/ui-types/src/media.rs` | 111 | `pub enum SvgColor { ... }` |
| `crates/ui-types/src/media.rs` | 130 | `pub enum SvgVectorOp { ... }` |
| `crates/ui-types/src/media.rs` | 211 | `pub struct SvgVectorTemplate { ... }` |
| `crates/ui-types/src/registry/conversions.rs` | 101 | `pub trait IntoRegistryValue: Sized { ... }` |
| `crates/ui-types/src/registry/conversions.rs` | 112 | `pub trait TryFromRegistryValue: Sized { ... }` |
| `crates/ui-types/src/registry/conversions.rs` | 120 | `pub trait RegistryFieldExt { ... }` |
| `crates/ui-types/src/registry/conversions.rs` | 132 | `pub trait RegistryMethodDispatchFallback { ... }` |
| `crates/ui-types/src/registry/conversions.rs` | 156 | `pub struct ScopeFieldProbe<'a, T>(pub &'a T);` |
| `crates/ui-types/src/registry/conversions.rs` | 166 | `pub trait RegistryFieldFallback { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 23 | `pub type RegistryRef = Rc<dyn Registry>;` |
| `crates/ui-types/src/registry/mod.rs` | 27 | `pub struct DynCommand { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 67 | `pub struct DynInputHandler(pub Rc<dyn Fn(String)>);` |
| `crates/ui-types/src/registry/mod.rs` | 110 | `pub enum Value { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 141 | `pub enum CallError { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 197 | `pub struct DynSignal { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 307 | `pub trait Registry { ... }` |
| `crates/ui-types/src/registry/mod.rs` | 331 | `pub struct ScopeRegistry { ... }` |
| `crates/ui-types/src/static_ir.rs` | 6 | `pub enum StaticNodeKind { ... }` |
| `crates/ui-types/src/static_ir.rs` | 15 | `pub enum StaticButtonKind { ... }` |
| `crates/ui-types/src/static_ir.rs` | 28 | `pub enum StaticInputKind { ... }` |
| `crates/ui-types/src/static_ir.rs` | 51 | `pub struct StaticAttrDesc { ... }` |
| `crates/ui-types/src/static_ir.rs` | 60 | `pub struct StaticSelectOptDesc { ... }` |
| `crates/ui-types/src/static_ir.rs` | 75 | `pub struct StaticNodeDesc { ... }` |
| `crates/ui-types/src/static_ir.rs` | 180 | `pub struct StaticDocumentDesc { ... }` |


### 4.3 `crates/web-dom/src/lib.rs` 공개 모듈 · 재내보내기 및 핵심 선언부

#### `crates/web-dom/src/lib.rs` 전문
```rust
//! # `krui-web`
//!
//! Native browser DOM + pure CSS + `<canvas>` slot backend for KRui.
//! Mounts the exact same compiled `.krui` UI fragments and reactive signals onto real browser
//! elements so OS fonts, IME composition, accessibility, smooth scrolling, and 60/120Hz animations
//! run directly inside the browser engine with zero software frame buffer copies.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod backend;
pub mod bindings;
mod bindings_paint_layout;
#[cfg(target_arch = "wasm32")]
pub mod browser_backend;
#[cfg(target_arch = "wasm32")]
mod browser_canvas2d;
#[cfg(target_arch = "wasm32")]
mod browser_events;
#[cfg(target_arch = "wasm32")]
mod browser_svg;
#[cfg(target_arch = "wasm32")]
mod browser_svg_fetch;
pub mod control_flow;
pub mod events;
pub mod mock_backend;
mod mock_dispatch;
pub mod slots;
pub mod static_ir;
pub mod tree;
pub mod ua_css;

pub use backend::{DomBackend, DomEventCallback, DomEventKind, DomMutation, DomNodeId, ListenerId};
#[cfg(target_arch = "wasm32")]
pub use browser_backend::BrowserDomBackend;
pub use krui_ui_types::{CanvasFillRule, CanvasLineCap, CanvasLineJoin};
pub use mock_backend::{MockDomBackend, MockDomNode};
pub use tree::{WebBranchMountFn, WebDomTree, WebMount, WebViewFragment};
```

#### `crates/web-dom/src/` 내 공개 `trait` / `struct` / `enum` / `type` 선언부 (13개)
| 파일 | 줄 | 선언부 |
|---|---:|---|
| `crates/web-dom/src/backend.rs` | 9 | `pub struct DomNodeId(pub u32);` |
| `crates/web-dom/src/backend.rs` | 13 | `pub struct ListenerId(pub u64);` |
| `crates/web-dom/src/backend.rs` | 17 | `pub enum DomMutation { ... }` |
| `crates/web-dom/src/backend.rs` | 97 | `pub enum DomEventKind { ... }` |
| `crates/web-dom/src/backend.rs` | 130 | `pub enum DomEventCallback { ... }` |
| `crates/web-dom/src/backend.rs` | 144 | `pub trait DomBackend { ... }` |
| `crates/web-dom/src/browser_backend.rs` | 35 | `pub struct BrowserDomBackend { ... }` |
| `crates/web-dom/src/mock_backend.rs` | 12 | `pub struct MockDomNode { ... }` |
| `crates/web-dom/src/mock_backend.rs` | 52 | `pub struct MockDomBackend { ... }` |
| `crates/web-dom/src/tree.rs` | 14 | `pub type WebBranchMountFn = std::rc::Rc<dyn Fn(&mut WebDomTree, Option<DomNodeId>) -> Vec<DomNodeId>>;` |
| `crates/web-dom/src/tree.rs` | 20 | `pub struct WebViewFragment { ... }` |
| `crates/web-dom/src/tree.rs` | 41 | `pub struct WebMount { ... }` |
| `crates/web-dom/src/tree.rs` | 105 | `pub struct WebDomTree { ... }` |


### 4.4 `crates/core/src/lib.rs` 공개 모듈 · 재내보내기 및 핵심 선언부

#### `crates/core/src/lib.rs` 전문
```rust
//! # `krui-core`
//!
//! Platform-agnostic core of KRui (`ViewTree`, layout integration, pointer/keyboard/IME event
//! dispatch, accessibility tree updates, and `PaintScene` assembly).
//!
//! Has **zero dependencies on `winit` or `wgpu`** so game engines, VR hosts, and mobile shells
//! can embed KRui directly by feeding input events and consuming `PaintScene`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod app_widget;
pub mod canvas_2d;
pub mod canvas_2d_draw;
pub mod canvas_2d_extras;
pub mod media;
#[cfg(feature = "preview")]
pub use krui_ui_types::registry;
pub mod scene;
pub mod scene_snapshot;
pub use crate::view_tree::static_ir;
pub mod view_tree;

pub use accesskit;
pub use app_widget::{
    collect_widget_hotspots, WidgetActionBinding, WidgetHotspot, WidgetRenderConfig,
    WidgetSizeClass, WidgetSnapshot, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE,
};
pub use krui_layout::LayoutRect;
pub use krui_ui_types::{decode_svg_data_uri, is_remote_url, AssetLoader};
pub use media::{
    compute_object_fit_placement, DecodedImage, ExternalTextureId, ImageId, ImageSource, SvgColor,
    SvgVectorOp, SvgVectorTemplate,
};
#[cfg(feature = "preview")]
pub use registry::{
    CallError, DynCommand, DynInputHandler, DynSignal, IntoRegistryValue, Registry,
    RegistryFieldExt, RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef,
    ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value,
};
pub use scene::{
    validate_external_file_path, ActiveBackendKind, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasRedrawMode, CanvasTextAlign, DrawPrimitive, ExtensibleEvent, FrameRenderStats,
    GpuResourceLimits, PaintScene, PathSegment, RenderBackendPreference, ResolvedClipPath,
    ResolvedConicGradient, ResolvedRadialGradient, Size,
};
pub use scene_snapshot::{DynamicSlotBuffer, DynamicSlotOverride, PaintScenePool};
pub use view_tree::{
    caret_rect, key_name_for_keydown, next_spatial_focus, prevent_default_key,
    prevent_default_wheel, route_key, route_key_with_repeat, utf16_to_utf8_offset,
    utf16_to_utf8_range, utf8_to_utf16_offset, utf8_to_utf16_range, A11yId, BranchMountFn,
    ButtonKind, CalibrationPair, ClickBinding, ClickTarget, EditingState, EditorActionKind,
    FocusOrigin, FocusState, FocusableCandidate, Hangul2BulsikAutomaton, HangulStep,
    HoveredCursorKind, ImeEvent, ImeState, InputKind, InputTarget, KeyAction, KeyInfo,
    KeydownOutcome, Mods, NodeId, PointerButton, PointerEvent, PointerHandler, PointerTarget,
    SpatialNavDirection, TextEditSnapshot, TextInputHost, TouchCalibrationMatrix, TouchPhaseKind,
    ViewFragment, ViewTree, ViewportInsets, WheelEvent, WheelHandler, WheelTarget, A11Y_ID_OFFSET,
    TOUCH_SLOP_PX,
};
#[cfg(feature = "preview")]
pub use view_tree::{
    normalize_preview_path_key, InspectedNodeInfo, PreviewSavedNodes, SavedPreviewNode,
};
```

#### `crates/core/src/` 내 공개 `trait` / `struct` / `enum` / `type` 선언부 (44개)
| 파일 | 줄 | 선언부 |
|---|---:|---|
| `crates/core/src/app_widget.rs` | 18 | `pub enum WidgetSizeClass { ... }` |
| `crates/core/src/app_widget.rs` | 58 | `pub struct WidgetRenderConfig { ... }` |
| `crates/core/src/app_widget.rs` | 150 | `pub struct WidgetHotspot { ... }` |
| `crates/core/src/app_widget.rs` | 189 | `pub struct WidgetActionBinding { ... }` |
| `crates/core/src/app_widget.rs` | 198 | `pub struct WidgetSnapshot { ... }` |
| `crates/core/src/scene.rs` | 13 | `pub struct GpuResourceLimits { ... }` |
| `crates/core/src/scene.rs` | 51 | `pub enum ExtensibleEvent<CustomPayload = ()> { ... }` |
| `crates/core/src/scene.rs` | 62 | `pub struct ResolvedRadialGradient { ... }` |
| `crates/core/src/scene.rs` | 87 | `pub struct ResolvedClipPath { ... }` |
| `crates/core/src/scene.rs` | 98 | `pub struct ResolvedConicGradient { ... }` |
| `crates/core/src/scene.rs` | 114 | `pub enum DrawPrimitive { ... }` |
| `crates/core/src/scene.rs` | 201 | `pub struct PaintScene { ... }` |
| `crates/core/src/scene.rs` | 224 | `pub struct FrameRenderStats { ... }` |
| `crates/core/src/scene.rs` | 234 | `pub enum ActiveBackendKind { ... }` |
| `crates/core/src/scene.rs` | 242 | `pub enum RenderBackendPreference { ... }` |
| `crates/core/src/scene_snapshot.rs` | 10 | `pub struct PaintScenePool { ... }` |
| `crates/core/src/scene_snapshot.rs` | 71 | `pub struct DynamicSlotOverride { ... }` |
| `crates/core/src/scene_snapshot.rs` | 79 | `pub struct DynamicSlotBuffer { ... }` |
| `crates/core/src/view_tree/controls/a11y.rs` | 27 | `pub struct A11yId(pub u64);` |
| `crates/core/src/view_tree/dom/control_flow.rs` | 14 | `pub type BranchMountFn = Rc<dyn Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;` |
| `crates/core/src/view_tree/dom/node.rs` | 67 | `pub struct ImeState { ... }` |
| `crates/core/src/view_tree/dom/node.rs` | 83 | `pub struct NodeId { ... }` |
| `crates/core/src/view_tree/dom/node.rs` | 97 | `pub enum HoveredCursorKind { ... }` |
| `crates/core/src/view_tree/dom/node.rs` | 163 | `pub struct ViewFragment { ... }` |
| `crates/core/src/view_tree/dom/node.rs` | 450 | `pub enum FocusOrigin { ... }` |
| `crates/core/src/view_tree/dom/preview_inspect.rs` | 8 | `pub struct InspectedNodeInfo { ... }` |
| `crates/core/src/view_tree/dom/preview_remount.rs` | 16 | `pub struct SavedPreviewNode { ... }` |
| `crates/core/src/view_tree/dom/preview_remount.rs` | 47 | `pub struct PreviewSavedNodes { ... }` |
| `crates/core/src/view_tree/ime/grapheme.rs` | 17 | `pub struct TextEditSnapshot { ... }` |
| `crates/core/src/view_tree/ime/ime_host.rs` | 19 | `pub enum EditorActionKind { ... }` |
| `crates/core/src/view_tree/ime/ime_host.rs` | 41 | `pub struct EditingState { ... }` |
| `crates/core/src/view_tree/ime/ime_host.rs` | 62 | `pub enum ImeEvent { ... }` |
| `crates/core/src/view_tree/ime/ime_host.rs` | 102 | `pub trait TextInputHost { ... }` |
| `crates/core/src/view_tree/input/key_routing.rs` | 112 | `pub enum KeyInfo { ... }` |
| `crates/core/src/view_tree/input/key_routing.rs` | 136 | `pub struct FocusState { ... }` |
| `crates/core/src/view_tree/input/key_routing.rs` | 144 | `pub enum KeyAction { ... }` |
| `crates/core/src/view_tree/input/spatial_focus.rs` | 8 | `pub enum SpatialNavDirection { ... }` |
| `crates/core/src/view_tree/input/spatial_focus.rs` | 25 | `pub struct FocusableCandidate { ... }` |
| `crates/core/src/view_tree/input/touch.rs` | 20 | `pub enum TouchPhaseKind { ... }` |
| `crates/core/src/view_tree/input/touch_calib.rs` | 5 | `pub struct CalibrationPair { ... }` |
| `crates/core/src/view_tree/input/touch_calib.rs` | 14 | `pub struct TouchCalibrationMatrix { ... }` |
| `crates/core/src/view_tree/mod.rs` | 174 | `pub struct ViewTree { ... }` |
| `crates/core/src/view_tree/paint_scene/damage_tracker.rs` | 18 | `pub struct DamageTracker { ... }` |
| `crates/core/src/view_tree/style_bridge/insets.rs` | 11 | `pub struct ViewportInsets { ... }` |


### 4.5 `crates/macros` 생성 코드가 호출하는 `ViewTree` / `static_ir` 인터페이스 요약
> `krui-macros`가 확장하는 코드는 `::krui::ViewTree`(피처에 따라 `krui_core::ViewTree` 또는 `krui_web::WebDomTree`)와 `::krui::__private::core::static_ir::*`를 **동일한 메서드 시그니처 계약**으로 호출합니다.

#### (a) `::krui::__private::core::static_ir` 참조 항목
- **디스크립터 타입** (`crates/macros/src/static_codegen.rs`):
  - `StaticDocumentDesc`, `StaticNodeDesc` (`::ANCHOR`, `::BLANK`), `StaticAttrDesc`, `StaticButtonKind`, `StaticInputKind`, `StaticSelectOptDesc`
- **마운트 함수**:
  - `mount_static_document(__tree, __parent, &__KRUI_DOC, __is_top_mount)` (`static_codegen.rs`)
  - `mount_static_nodes(__tree, __parent, __KRUI_SUB_NODES)` (`static_codegen.rs`)
  - `mount_static_image_bytes(__tree, __node_id, include_bytes!(...))` (`media_codegen.rs`)
  - `mount_static_svg_compact(__tree, __node_id, b"...")` (`svg_codegen.rs`)
  - `mount_static_svg_bytes(...)` — `::krui::__krui_mount_static_svg!` 매크로를 통해 `native-engine`에서만 호출 (`web-dom`에서는 `__tree.set_node_svg_src`로 분기)

#### (b) `__tree.*` (`ViewTree` / `WebDomTree`) 메서드 호출 목록 (카테고리별)
| 카테고리 | 생성 코드가 호출하는 메서드 | 발행 소스 |
|---|---|---|
| **마운트 배치 · 폰트 · 프리뷰** | `begin_mount_batch`, `end_mount_batch`, `register_embedded_font`, `set_node_preview_path_key`, `set_preview_registry` | `static_codegen.rs`, `codegen.rs` |
| **제어 흐름 (`<if>` / `<for>`)** | `mount_if`, `attach_if_to_anchor`, `mount_for`, `attach_for_to_anchor` | `codegen_control_flow.rs` |
| **텍스트 · 리치텍스트 · 속성 · 클래스 · 인라인 스타일** | `set_static_text`, `bind_dynamic_text`, `set_placeholder`, `bind_dynamic_placeholder`, `set_aria_label`, `bind_dynamic_aria_label`, `set_title`, `bind_dynamic_title`, `set_rich_spans`, `bind_dynamic_rich_spans`, `set_element_classes`, `bind_dynamic_class`, `set_node_attr`, `bind_dynamic_attr`, `set_custom_tag`, `set_inline_style`, `bind_dynamic_inline_style` | `static_codegen.rs`, `codegen_control_flow.rs`, `codegen_slots.rs`, `codegen_rich_text.rs` |
| **Paint Fast-Path 슬롯** | `bind_paint_eval`, `bind_paint_translate_x`, `bind_paint_translate_y`, `bind_paint_scale_x`, `bind_paint_scale_y`, `bind_paint_scale_uniform`, `bind_paint_rotate_deg`, `bind_paint_opacity`, `bind_paint_fast_transform` | `codegen_slots.rs` |
| **Layout 슬롯** | `bind_layout_eval`, `bind_layout_width_px`, `bind_layout_height_px`, `bind_layout_top_px`, `bind_layout_left_px`, `bind_layout_right_px`, `bind_layout_bottom_px`, `bind_layout_margin_px`, `bind_layout_padding_px`, `bind_layout_gap_px` | `codegen_slots.rs` |
| **미디어 · SVG · 링크 · Canvas** | `bind_dynamic_image_src`, `bind_dynamic_image_src_in_dir`, `set_node_svg_src`, `bind_dynamic_svg_src`, `bind_dynamic_svg_src_in_dir`, `set_link_href`, `bind_dynamic_link_href`, `set_canvas_draw` | `media_codegen.rs`, `svg_codegen.rs`, `codegen_events.rs` |
| **폼 상태 · `<select>` · 이벤트** | `set_disabled`, `bind_disabled`, `set_required`, `bind_required`, `set_checked`, `bind_checked`, `set_on_checked_change`, `set_on_input`, `set_on_change`, `set_on_keydown`, `bind_click`, `set_on_click`, `set_on_focus`, `set_on_blur`, `set_on_pointer_down`, `set_on_pointer_up`, `set_on_pointer_move`, `set_on_context_menu`, `set_on_wheel`, `set_on_scroll`, `set_on_submit`, `set_on_reset`, `bind_select_options` | `codegen_events.rs`, `select_bindings.rs` |

---

## 5. 구조적 냄새(Smell) 자동 스캔 수치 (`crates/` 대상)

> 각 셀은 **`src/` 하위(`crates/<crate>/src/**/*.rs`) / 크레이트 전체(`src/` + `tests/`)** 기준입니다.
> `unsafe`는 단순 부분문자열(`#![forbid(unsafe_code)]`·주석·`#[expect(unsafe_code)]` 포함)과 **실제 Rust `unsafe` 키워드**(주석·`unsafe_code` 린트 속성·문자열 리터럴 제외)를 분리해 표시했습니다.

| 크레이트 | `src/` 파일 | `Rc<RefCell` (src / all) | `Arc<Mutex` (src / all) | `Box<dyn` (src / all) | `.unwrap()` (src / all) | `unsafe` 키워드 (src) | `unsafe` 문자열 전체 (src / all) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `a11y` | 1 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 1 |
| `android-ffi` | 7 | 0 / 0 | 0 / 0 | 1 / 1 | 0 / 4 | 0 | 17 / 20 |
| `bevy` | 5 | 0 / 0 | 2 / 2 | 0 / 0 | 0 / 4 | 0 | 1 / 2 |
| `cli` | 8 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 2 / 2 |
| `compiler` | 30 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 3 / 7 |
| `core` | 81 | 6 / 6 | 0 / 0 | 1 / 1 | 0 / 0 | 0 | 2 / 3 |
| `engine-host` | 3 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 2 / 2 |
| `kms` | 7 | 0 / 0 | 2 / 2 | 0 / 0 | 4 / 4 | 0 | 2 / 2 |
| `layout` | 3 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 2 |
| `macros` | 13 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 1 |
| `patterns` | 5 | 0 / 0 | 2 / 2 | 5 / 5 | 0 / 0 | 0 | 1 / 3 |
| `preview` | 17 | 7 / 7 | 2 / 2 | 2 / 2 | 1 / 1 | 0 | 1 / 1 |
| `renderer` | 38 | 0 / 0 | 0 / 0 | 3 / 3 | 0 / 5 | 0 | 1 / 5 |
| `signals` | 13 | 2 / 2 | 2 / 2 | 6 / 6 | 0 / 1 | 0 | 1 / 4 |
| `style` | 30 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 2 |
| `stylo-bridge` | 25 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 9 | 5 | 19 / 23 |
| `text` | 14 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 3 |
| `ui` | 13 | 2 / 2 | 0 / 0 | 0 / 0 | 0 / 0 | 0 | 1 / 2 |
| `ui-types` | 17 | 0 / 0 | 0 / 0 | 0 / 0 | 4 / 4 | 0 | 2 / 3 |
| `web-dom` | 17 | 12 / 13 | 0 / 0 | 14 / 14 | 0 / 7 | 0 | 1 / 2 |
| `winit` | 17 | 0 / 0 | 0 / 0 | 2 / 2 | 0 / 1 | 0 | 1 / 3 |
| **합계 (21 crates)** | **364** | **29 / 30** | **10 / 10** | **34 / 34** | **9 / 40** | **5** | **62 / 93** |


### 스캔 수치 상세 주석 (실제 파일 확인)
1. **`.unwrap()` 프로덕션 경로 0건**:
   - `crates/*/src/**/*.rs`의 `.unwrap()` 9건은 **전부 `#[cfg(test)]` 블록 내부**에 있습니다:
     - `crates/kms/src/host.rs`: 313, 324(2회), 332 (4건, 모두 `#[cfg(test)]`)
     - `crates/preview/src/frame_rle.rs`: 102 (1건, `#[cfg(test)]`)
     - `crates/ui-types/src/hangul_automaton.rs`: 412, 413, 414, 415 (4건, 모두 `#[cfg(test)]`)
   - 나머지 31건은 `crates/*/tests/` 통합 테스트 파일 내부입니다.
2. **`unsafe` 상세 (`unsafe {}` 블록 0줄)**:
   - `crates/stylo-bridge/src/dom_element.rs`: Stylo `TElement` 트레이트 계약상 필수인 `unsafe fn` 시그니처 **5건** (`L294`, `L301`, `L308`, `L326`, `L333`, `#![deny(unsafe_code)]` + `#[expect(unsafe_code, ...)]`, 직접 작성 `unsafe {}` 블록 0줄).
   - `crates/android-ffi/src/jni_entrypoints.rs`: `#[no_mangle]` C-ABI 진입점 속성 **7건** (`#![deny(unsafe_code)]` + `#[expect(unsafe_code, ...)]`, `unsafe fn` 및 `unsafe {}` 블록 0줄).
   - 그 외 19개 크레이트 전체: `#![forbid(unsafe_code)]` 적용, 실제 `unsafe` 키워드 **0건**.
