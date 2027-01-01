# KRui Architecture & Design Decisions

This document records the frozen architecture of **KRui** (**Rust Edition 2024**, **26 workspace members**: root `krui`, `apps/showcase`, and 24 `crates/*` packages, all `publish = false`) governed by [ADR-0002](docs/decisions/0002-final-architecture-freeze.md). KRui builds unidirectional UIs from compile-time `.htmlx` + co-located `.css` + `#[derive(Widget)]` / `#[derive(View)]` over dual trait boundaries: `krui_ui_types::RetainedTreeBridge` (`krui-native::ViewTreeBridge` / `krui-web::WebDomTreeBridge`) and `krui_host_api::HostedApp` (`krui-core::CoreApp` / `krui-native::NativeApp`).

---

## 1. Layered Architecture

```mermaid
flowchart TD
  classDef found fill:#f4f4f4,stroke:#777
  classDef contract fill:#e8f0ff,stroke:#46a
  classDef engine fill:#ffe,stroke:#995
  classDef front fill:#fef0e0,stroke:#c80
  classDef ctrl fill:#e6ffe6,stroke:#090,stroke-width:2px
  classDef shell fill:#efe,stroke:#575
  classDef planned fill:#fff,stroke:#999,stroke-dasharray:5 5
  classDef app fill:#eef,stroke:#557

  subgraph APPS["Apps / SDK"]
    krui["krui (facade + launch)"]:::app
    showcase["krui-showcase"]:::app
  end

  subgraph SHELLS["Shells (HostedApp consumers)"]
    winit["krui-winit"]:::shell
    ehost["krui-engine-host"]:::shell
    kms["krui-kms"]:::shell
    andr["krui-android-ffi"]:::shell
    ios["krui-shell-ios (planned)"]:::planned
  end

  subgraph CONTROLS["Controls (Sans-IO)"]
    charts["krui-charts"]:::ctrl
    controls["krui-controls"]:::ctrl
    bevy["krui-bevy"]:::ctrl
  end

  subgraph BACKENDS["Backends / Adapters"]
    native["krui-native"]:::front
    web["krui-web"]:::front
    renderer["krui-renderer (+ ExternalViewport)"]:::front
    assets["krui-assets"]:::front
  end

  subgraph FRONT["Frontend"]
    ui["ui"]:::front
    macros["ui-macros"]:::front
  end

  subgraph ENGINE["Native Engine (Sans-IO)"]
    core["krui-core"]:::engine
    css["krui-css-engine (+ layout)"]:::engine
    text["krui-text"]:::engine
  end

  subgraph REACTIVE["Reactive Binding"]
    reactive["krui-ui-reactive"]:::contract
  end

  subgraph CONTRACTS["Contracts (signals-free)"]
    hostapi["krui-host-api"]:::contract
    scene["krui-scene"]:::contract
    a11y["krui-a11y"]:::contract
    uitypes["krui-ui-types"]:::contract
  end

  subgraph FOUND["Foundation"]
    signals["krui-signals"]:::found
    style["krui-style"]:::found
  end

  showcase --> krui
  showcase --> ui
  krui --> native
  krui --> web
  krui --> winit
  krui --> charts
  krui --> controls
  krui --> assets
  winit --> hostapi
  winit --> renderer
  ehost --> hostapi
  ehost --> renderer
  kms --> hostapi
  kms --> renderer
  andr --> hostapi
  andr --> renderer
  ios -.-> hostapi
  ios -.-> renderer
  charts --> signals
  charts --> uitypes
  controls --> ui
  controls --> uitypes
  bevy --> signals
  bevy --> uitypes
  bevy -- "feature viewport" --> renderer
  bevy -- "feature viewport" --> hostapi
  native --> core
  native --> ui
  native --> hostapi
  web --> reactive
  ui --> uitypes
  ui --> macros
  macros --> css
  renderer --> scene
  assets --> uitypes
  core --> hostapi
  core --> reactive
  core --> css
  core --> text
  css --> style
  text --> style
  reactive --> uitypes
  reactive --> signals
  hostapi --> scene
  hostapi --> a11y
  hostapi --> uitypes
  scene --> uitypes
  a11y --> style
  uitypes --> style
```

---

## 2. Platform Matrix

| Platform | Shell | Render | IME Owner | Status |
|---|---|---|---|---|
| Windows / macOS / Linux | `krui-winit` | `wgpu` (DX12/Vulkan/Metal), `tiny-skia` fallback | winit `Ime` | Primary |
| 3D Engine HUD | `krui-engine-host` | Shared engine `wgpu::Device` (`WgpuRenderer`) | Engine input forwarding | Primary |
| Android / Wear OS | `krui-android-ffi` (sanctioned-unsafe) | CPU `ARGB_8888` copy (target: `ANativeWindow` -> `wgpu`) | Kotlin `InputConnection` | Experimental |
| iOS | `krui-shell-ios` (planned, sanctioned-unsafe) | Target: `CAMetalLayer` -> `wgpu` Metal | Swift `UITextInput` | Planned |
| Web (`wasm32`) | `krui::launch` + `krui-web` | Browser DOM + native CSS + canvas islands | Browser native | Experimental |
| Linux kiosk | `krui-kms` | DRM dumb buffer (CPU) | `evdev` | Experimental |

---

## 3. Workspace Layout (30 Workspace Members)

Dependencies flow strictly downward per `ALLOWED_INTERNAL_DEPS` and `FORBIDDEN_TRANSITIVE_DEPS` in [`crates/integration-tests/tests/architecture_dependency_gate.rs`](crates/integration-tests/tests/architecture_dependency_gate.rs). Every manifest is `publish = false`.

| Member Path | Crate Name | Domain Capability | `unsafe` Policy |
|---|---|---|---|
| [`.`](src/lib.rs) | `krui` | Slim umbrella SDK facade & unified desktop/`wasm32` launcher (`krui::launch`, sole `KRUI_*` env parser) with additive features (`desktop`, `desktop-lite`, `native`, `tray`, `http-assets`, `charts`, `tokio`, `web`, `web-dom`) | `#![forbid(unsafe_code)]` |
| [`apps/showcase`](apps/showcase/src/main.rs) | `krui-showcase` | Reference `.htmlx` desktop/WASM showcase (depends only on `krui` and `ui`) | `#![forbid(unsafe_code)]` |
| [`crates/signals`](crates/signals/src/lib.rs) | `krui-signals` | Zero-dep session-isolated `!Send + !Sync` reactive primitives (`Signal`, `Computed`, `Effect`, `Resource`, `Scope`, `FrameClock`, `WakeCallback`) | `#![forbid(unsafe_code)]` |
| [`crates/style`](crates/style/src/lib.rs) | `krui-style` | Zero-dep pure CSS value/geometry model (`LayoutRect`, `Color`, `Affine2`, `DamageRect`, easing, animations, transitions) | `#![forbid(unsafe_code)]` |
| [`crates/ui-types`](crates/ui-types/src/lib.rs) | `krui-ui-types` | Pure host-neutral contract crate depending only on `krui-style` (`NodeId`, `RetainedTreeBridge`, canonical `UiWaker`, `Hangul2BulsikAutomaton`, `InputKind`, `CanvasCommand`, `AssetLoader`, SVG codec) | `#![forbid(unsafe_code)]` |
| [`crates/ui-reactive`](crates/ui-reactive/src/lib.rs) | `krui-ui-reactive` | Orphan-rule reactive binding crate (`control_flow`, `for_reconcile`, `*Target`/`ClickBinding` adapters, `shake_transform`/`nudge_transform`, `set_ui_waker`) | `#![forbid(unsafe_code)]` |
| [`crates/assets`](crates/assets/src/lib.rs) | `krui-assets` | Local `FsAssetLoader` + `CompositeAssetLoader` and opt-in `feature = "http"` `HttpAssetLoader` | `#![forbid(unsafe_code)]` |
| [`crates/css-engine`](crates/css-engine/src/lib.rs) | `krui-css-engine` | **Sole CSS & Layout owner**: `cssparser` cascade, selectors, variables, `@layer`/`@media`/`@supports`/`@keyframes`, plus merged `layout` module owning `taffy 0.15` (`feature = "taffy"`) | `#![forbid(unsafe_code)]` |
| [`crates/text`](crates/text/src/lib.rs) | `krui-text` | Sans-IO `cosmic-text` shaping core, Unicode BiDi, glyph rasterization, `TextEditBuffer`, opt-in `system-fonts` | `#![forbid(unsafe_code)]` |
| [`crates/a11y`](crates/a11y/src/lib.rs) | `krui-a11y` | Neutral `AccessTree` / `A11yActionRequest` semantic builder (secret masking, focus order) with optional `accesskit` | `#![forbid(unsafe_code)]` |
| [`crates/scene`](crates/scene/src/lib.rs) | `krui-scene` | Pure display-list contract (`PaintScene`, `DrawPrimitive`, `PaintScenePool`, `DynamicSlotBuffer`, `FrameDamageOutput`, `ScrollShiftHint`, `DeferredGlyphSource`) | `#![forbid(unsafe_code)]` |
| [`crates/host-api`](crates/host-api/src/lib.rs) | `krui-host-api` | Platform-neutral shell contract (`HostedApp`, `EngineHudExt`, `WidgetSnapshotApp`, `Frame`, `#[non_exhaustive] NextFrame`/`ImeSessionState`/`PointerInteractionState`/`ClipboardRequest`) | `#![forbid(unsafe_code)]` |
| [`crates/charts`](crates/charts/src/lib.rs) | `krui-charts` | Optional Sans-IO 2D/3D chart user control (`SANS_IO_CRATES`) | `#![forbid(unsafe_code)]` |
| [`crates/controls`](crates/controls/src/lib.rs) | `krui-controls` | Reusable Sans-IO `.htmlx` standard widgets and 3 normalized pure-CSS built-in themes (`SANS_IO_CRATES`) | `#![forbid(unsafe_code)]` |
| [`crates/bevy`](crates/bevy/src/lib.rs) | `krui-bevy` | Optional Sans-IO Bevy ECS inspector and `BevyViewportControl` adapter (`feature = "viewport"` gates `krui-renderer`, `krui-host-api`, `wgpu`) | `#![forbid(unsafe_code)]` |
| [`crates/core`](crates/core/src/lib.rs) | `krui-core` | 100% Sans-IO `ViewTree` (`ViewTreeInner` <= 8 fields), `CoreApp` (`impl HostedApp + EngineHudExt`), `CoreWidgetApp` (`impl WidgetSnapshotApp`) | `#![forbid(unsafe_code)]` |
| [`crates/native`](crates/native/src/lib.rs) | `krui-native` | Sole composition root wiring `ui` and `krui-core` (`NativeApp::builder()`, `ViewTreeBridge`, opt-in `tokio`/`system-fonts`/`accesskit`/`test-harness`) | `#![forbid(unsafe_code)]` |
| [`crates/renderer`](crates/renderer/src/lib.rs) | `krui-renderer` | `WgpuRenderer`, `TinySkiaRenderer`, and `ExternalViewport` (`#[cfg(feature = "gpu")]`, zero `krui-core`/`std::env`/`krui-text` deps) | `#![forbid(unsafe_code)]` |
| [`crates/winit`](crates/winit/src/lib.rs) | `krui-winit` | **Primary Production Shell**: Desktop single/multi-window `winit` loop with unified `input_translate.rs` | `#![forbid(unsafe_code)]` |
| [`crates/engine-host`](crates/engine-host/src/lib.rs) | `krui-engine-host` | **Primary Production Shell**: In-pass 3D engine UI host over shared `wgpu::Device`/`Queue` via `WgpuRenderer` | `#![forbid(unsafe_code)]` |
| [`crates/kms`](crates/kms/src/lib.rs) | `krui-kms` | **Experimental Preview Shell**: Linux DRM DumbBuffer + `DIRTYFB` planner and `evdev` kiosk router | `#![forbid(unsafe_code)]` |
| [`crates/android-ffi`](crates/android-ffi/src/lib.rs) | `krui-android-ffi` | **Experimental Preview Shell (Sanctioned-Unsafe)**: Android JNI boundary (`0` `unsafe {}` blocks, `7` `#[unsafe(no_mangle)]` exports, unified `input_translate.rs`) | `#![deny(unsafe_code)]` |
| [`crates/web-dom`](crates/web-dom/src/lib.rs) | `krui-web` | **Experimental Preview Backend**: Browser DOM + native CSS + canvas islands (`WebDomTreeBridge`, `MockDomBackend`) | `#![forbid(unsafe_code)]` |
| [`crates/ui-macros`](crates/ui-macros/src/lib.rs) | `ui-macros` | Proc-macro crate for `#[derive(Widget)]` / `#[derive(View)]`, `.htmlx`, `css_scope` (zero `taffy`/`slotmap`) | `#![forbid(unsafe_code)]` |
| [`crates/htmlx-parser`](crates/htmlx-parser/src/lib.rs) | `krui-htmlx-parser` | Zero-dep shared `.htmlx` AST, UTF-16 source spans, expression parser, and `d:*` design attributes | `#![forbid(unsafe_code)]` |
| [`crates/preview`](crates/preview/src/lib.rs) | `krui-preview` | Standalone `.htmlx` live preview studio engine, CSS fast-patch, inspector overlays, and `"KRFR"` encoder (dev-only) | `#![forbid(unsafe_code)]` |
| [`crates/cli`](crates/cli/src/main.rs) | `krui-cli` | Developer CLI server (`krui serve --panel --studio`) streaming frames to `editors/vscode-krui` | `#![forbid(unsafe_code)]` |
| [`crates/ui`](crates/ui/src/lib.rs) | `ui` | Backend-neutral unidirectional runtime (`Prop`, `Emit`, `Use`, `Provide`, `Async`, `CancelFlag`, `Job`, `UiTurnDriver`; zero `signals`/`core`/`web` deps) | `#![forbid(unsafe_code)]` |
| [`crates/integration-tests`](crates/integration-tests/Cargo.toml) | `krui-integration-tests` | Isolated CI gates (`architecture_dependency_gate`, `change_locality_gate`, `wasm_footprint_gate`, `probe_and_bench_gates`, `bench_and_lint_gates`, `htmlx_compile_fail_guards`, E2E suites) | `#![forbid(unsafe_code)]` |
| [`crates/bench`](crates/bench/src/main.rs) | `krui-bench` | Controlled 120/144Hz performance and CSS stress benchmark binary | `#![forbid(unsafe_code)]` |

---

## 4. Key Architectural Invariants

1. **Dual Trait Boundaries & Transitive Isolation**: `ui::UiTurnDriver` drives `ViewTreeBridge` / `WebDomTreeBridge` via `krui_ui_types::RetainedTreeBridge`; shells consume `HostedApp` without direct or transitive reachability to `krui-signals`, `krui-ui-reactive`, `krui-core`, `ui`, `krui-native`, or `krui-web`.
2. **Facade-Only Re-Exports & Contract Evolution**: Intermediate crates do not `pub use krui_*` (`only_facade_reexports_workspace_crates`). Shell-consumed output/state enums (`NextFrame`, `ImeSessionState`, `PointerInteractionState`, `ClipboardRequest`, `InputKind`) carry `#[non_exhaustive]`; input/draw enums remain closed for exhaustive compiler checks.
3. **Change-Locality Rules (R1–R5)**: Zero wildcard `_ =>` on contract enums, single `input_translate.rs` per shell, single-owner external engine crates, mandatory R4 crate justification, and banned chunk suffixes (`change_locality_gate.rs`).
4. **WASM DOM-Primary & Size Budget**: `wasm_footprint_gate.rs` keeps native engine/GPU crates out of `wasm32` builds and keeps `taffy`/`slotmap` out of `ui-macros`. `just targets` enforces raw `wasm-release <= 1,231,127` bytes (P0 baseline `1,172,501` B + 5%).
5. **Sanctioned-Unsafe 2-Shell Policy**: Only `android-ffi` and planned `shell-ios` may declare `#![deny(unsafe_code)]` (`SANCTIONED_UNSAFE_SHELLS`, currently capped at `0` `unsafe {}` blocks and `<= 10` exports). Every other crate and binary declares `#![forbid(unsafe_code)]`.
6. **Edition 2024 & Zero-Deception Gates**: Workspace targets Rust Edition 2024 with `[lints] workspace = true`, zero `#[allow(...)]`, zero non-sanctioned `#[expect(...)]`, and `<= 800` total lines per `.rs` file.
