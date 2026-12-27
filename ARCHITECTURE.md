# KRui Architecture & Design Decisions

This document records the architecture of **KRui** across all **22 workspace members** (root `krui`, `apps/showcase`, and 20 `crates/*` packages) using the compile-time `.htmlx` + co-located `.css` + `#[derive(Widget)]` / `#[derive(View)]` pipeline over `RetainedTreeBridge` (`krui-core::ViewTree` and `krui-web::WebDomTree`).

---

## 1. Workspace Layout (22 Workspace Members)

Dependencies flow strictly downward from hosts/frontends into core/CSS/layout/style/signals crates. `krui-css-engine` is the **sole CSS owner**.

| Member Path | Crate Name | Domain Capability | `unsafe` Policy |
|---|---|---|---|
| [`.`](src/lib.rs) | `krui` | Public facade crate with optional `charts`, `tokio`, `native-engine`, `desktop`, `desktop-lite`, `tray`, `http-assets`, `web-dom`, `web-gpu-3d`, `bevy`, `kiosk` features | `#![forbid(unsafe_code)]` |
| [`apps/showcase`](apps/showcase/src/main.rs) | `krui-showcase` | Reference `.htmlx` desktop/WASM showcase exercising pure CSS benchmarks and cancellable `Async::new_cancellable` jobs | `#![forbid(unsafe_code)]` |
| [`crates/signals`](crates/signals/src/lib.rs) | `krui-signals` | Session-isolated `!Send + !Sync` `Copy` reactive primitives (`Signal`, `Computed`, `Effect`, `Resource`, `Scope`, `FrameClock`, `tokio_bridge`, `runtime/{propagation,scope,session_hub}`) over acyclic `arena_types` | `#![forbid(unsafe_code)]` |
| [`crates/style`](crates/style/src/lib.rs) | `krui-style` | Pure CSS data model (`layout_types/box_primitives`, `easing`, `animation_spec`, `transition/clauses`, `paint_types`, `ColorScheme`, `Affine2`, text sanitization) | `#![forbid(unsafe_code)]` |
| [`crates/ui-types`](crates/ui-types/src/lib.rs) | `krui-ui-types` | Shared host-neutral types (`Hangul2BulsikAutomaton`, SVG template parser/data URI decoder, `CanvasCommand`, `AssetLoader`, input/gesture events) | `#![forbid(unsafe_code)]` |
| [`crates/css-engine`](crates/css-engine/src/lib.rs) | `krui-css-engine` | **Sole CSS owner**: `cssparser` + `taffy 0.15` cascade, selectors, custom properties, `@layer`, `@media`, `@supports`, `@keyframes`, container queries, and transitions | `#![forbid(unsafe_code)]` |
| [`crates/layout`](crates/layout/src/lib.rs) | `krui-layout` | Taffy (`0.15`) Flexbox, CSS Grid, and block layout solver | `#![forbid(unsafe_code)]` |
| [`crates/text`](crates/text/src/lib.rs) | `krui-text` | `cosmic-text` shaping, Unicode BiDi, CJK/Korean fallback, glyph rasterization (`rasterize/glyph_decode`), and `TextEditBuffer` | `#![forbid(unsafe_code)]` |
| [`crates/a11y`](crates/a11y/src/lib.rs) | `krui-a11y` | `accesskit` semantic tree builder (`Role`, `Action`, focus order, password masking) | `#![forbid(unsafe_code)]` |
| [`crates/charts`](crates/charts/src/lib.rs) | `krui-charts` | Optional chart rendering helpers (gated behind `krui/charts`) | `#![forbid(unsafe_code)]` |
| [`crates/core`](crates/core/src/lib.rs) | `krui-core` | Platform-neutral `ViewTree` (`ViewTreeInner` <= 8 fields; submodules `view_tree/{dom,style_bridge,input,ime,controls,paint_scene}`), `PaintScene`, `DrawPrimitive`, `ElementNodeInit`, semantic DOM attrs (`dom/dom_attrs`), and optional `tokio` feature | `#![forbid(unsafe_code)]` |
| [`crates/renderer`](crates/renderer/src/lib.rs) | `krui-renderer` | `WgpuRenderer` (`wgpu_compositor_exec/pass_encode`, `AuxBlitSpec`, SDF quads, blur, LRU texture cache) and `TinySkiaRenderer` CPU fallback | `#![forbid(unsafe_code)]` |
| [`crates/winit`](crates/winit/src/lib.rs) | `krui-winit` | **Primary Production Host**: Desktop single/multi-window `winit` loop, `window_helpers/hooks`, IME/AccessKit bridges, async task draining after input/focus/action events | `#![forbid(unsafe_code)]` |
| [`crates/engine-host`](crates/engine-host/src/lib.rs) | `krui-engine-host` | **Primary Production Host**: In-pass 3D engine UI host sharing external `wgpu::Device`/`Queue` and ping-pong `PaintScenePool` | `#![forbid(unsafe_code)]` |
| [`crates/kms`](crates/kms/src/lib.rs) | `krui-kms` | **Experimental Preview**: Linux DRM DumbBuffer + `DIRTYFB` union-bbox commit planner and `evdev` kiosk router | `#![forbid(unsafe_code)]` |
| [`crates/bevy`](crates/bevy/src/lib.rs) | `krui-bevy` | **Experimental Preview**: Optional Bevy ECS host integration (gated behind `krui/bevy`) | `#![forbid(unsafe_code)]` |
| [`crates/android-ffi`](crates/android-ffi/src/lib.rs) | `krui-android-ffi` | **Experimental Preview**: Safe Android JNI boundary (`0` `unsafe {}` blocks, `7` `#[no_mangle]` exports, `unsafe_op_in_unsafe_fn` + `missing_safety_doc` lints) | `#![deny(unsafe_code)]` |
| [`crates/web-dom`](crates/web-dom/src/lib.rs) | `krui-web` | **Experimental Preview**: Standalone browser DOM + native CSS + `<canvas>` slot backend with `retained_ops` and `MockDomBackend` | `#![forbid(unsafe_code)]` |
| [`crates/ui-macros`](crates/ui-macros/src/lib.rs) | `ui-macros` | Compile-time proc-macro crate for `#[derive(Widget)]` / `#[derive(View)]`, `.htmlx` parser/validator, `css_scope`, `struct_analyze`, and `const _: () = { ... };` codegen | `#![forbid(unsafe_code)]` |
| [`crates/ui`](crates/ui/src/lib.rs) | `ui` | Unidirectional runtime (`Prop`, `Emit`, `Use`, `Provide`, `Async`, `CancelFlag`, `Job`, `AnyListKey`, `KeyedListState`, `IntoHtmlAttr`, sealed `PortAccessToken`), `RetainedTreeBridge`, `UiTurnDriver`, `ViewTreeBridge`, optional `desktop` (`try_launch_with_title`) & `web-dom` (`WebDomTreeBridge`), and `TestHarness` | `#![forbid(unsafe_code)]` |
| [`crates/integration-tests`](crates/integration-tests/Cargo.toml) | `krui-integration-tests` | Isolated workspace verification crate (`publish = false`): compile-fail guards, E2E UI/IME/transition/scoping suites, and pure-Rust architecture/anti-hardcode gates | `#![forbid(unsafe_code)]` |
| [`crates/bench`](crates/bench/src/main.rs) | `krui-bench` | Controlled 120/144Hz performance and CSS stress benchmark binary (`publish = false`) | `#![forbid(unsafe_code)]` |

---

## 2. Key Architectural Invariants

1. **Dual-Backend `RetainedTreeBridge`**: `ui::UiTurnDriver` drives both `krui_core::ViewTree` (via `ViewTreeBridge`) and `krui_web::WebDomTree` (via `WebDomTreeBridge` under `ui/web-dom`) through the same 8-event `UiDomEventKind` interface (`Click`, `Input`, `Change`, `KeyDown`, `Focus`, `Blur`, `Submit`, `Reset`).
2. **Sealed Unidirectional Ports & Component Hygiene**: `#[derive(Widget)]` prohibits `Use<S>` and nested `View` components; `#[derive(View)]` isolates generated `impl ComponentInstance` inside `const _: () = { ... };`. Generated `__ui_set_prop_*` / `__ui_drain_emit_*` helpers require sealed `PortAccessToken`, and `UiTurnDriver` clears residual emit queues when `MAX_EMIT_DRAIN_PASSES` (32) is hit.
3. **Single CSS Owner & Scoped Styles**: `krui-css-engine` owns all CSS parsing/cascade/variables in pure safe Rust (`#![forbid(unsafe_code)]`). `ui-macros::css_scope` scopes component `.css` rules across statement at-rules (`@layer`, `@import`), functional pseudos (`:is`, `:where`, `:not`, `:has`), `:host`, and `data-host-c`/`data-tag`-anchored `::part()`.
4. **Tier-1 Zero-Relayout Fast Path**: `opacity` and `transform` transitions interpolate without invoking Taffy layout (`0` relayouts over 120 frames). `DrawPrimitive::opacity` and `DrawPrimitive::is_layer_boundary` expose compositing metadata directly on `PaintScene`.
5. **Acyclic Crates & Cohesive Modules**: `krui-style` and `krui-signals` have zero internal SCC cycles; `StyleSyncState` groups 27 prior fields into 10 cohesive sub-structs (`prefs`, `assets`, `viewport`, `sheets`, ...); `ElementNode::new_element` consumes `ElementNodeInit`; `krui-renderer` encodes aux blits via `AuxBlitSpec`.
6. **OS-Owned IME & Cancellable Async**: `ime_target` stays pinned across mid-composition focus changes; password fields disable IME (`InputKind::Password`). `Async::new_cancellable` passes a cooperative `CancelFlag` cancelled immediately on `Job` supersede or component unmount.
