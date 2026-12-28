# ADR-0002: KRui Final Cross-Platform Architecture & Freeze

- **Date**: 2026-12-28
- **Status**: Accepted & Frozen (baseline `10c9dd5` -> Edition 2024 freeze)
- **Supersedes**: Partially supersedes [ADR-0001](0001-v3-1-tier-coexistence.md) (Stylo -> `krui-css-engine` with merged `layout` module over `taffy 0.15`; `.htmlx` + `ui-macros`; sanctioned-unsafe 2-shell policy). Supersedes [architecture-roadmap.md](../architecture-roadmap.md) §6.1.

## Context

KRui targets Desktop (Windows/macOS/Linux), 3D Engine in-pass HUD, Android/Wear OS, iOS (planned), Web (`wasm32`), and Linux DRM kiosk from one workspace while keeping:
1. Smallest possible WebAssembly payload and browser-native layout/text/IME performance.
2. Strict unidirectional DAG boundaries with zero cyclic crate or sibling-module dependencies.
3. Minimal `unsafe` surface isolated solely to mobile surface/JNI/FFI shells.
4. Low change-amplification (R1–R5 change-locality rules) and Rust Edition 2024 readiness.

## Decisions

### 1. Final 26-Member Layered Architecture

`krui-layout` has been merged into `krui-css-engine::layout` (`#[cfg(feature = "taffy")]`), leaving **26 workspace members** (root `krui`, `apps/showcase`, 24 `crates/*`), all `publish = false` (`publish.workspace = true`).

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

  subgraph SHELLS["Shells (HostedApp consumers, platform I/O)"]
    winit["krui-winit (Win/macOS/Linux)"]:::shell
    ehost["krui-engine-host (3D in-pass)"]:::shell
    kms["krui-kms (Linux kiosk)"]:::shell
    andr["krui-android-ffi (sanctioned-unsafe)"]:::shell
    ios["krui-shell-ios (planned, sanctioned-unsafe)"]:::planned
  end

  subgraph CONTROLS["Controls (User Controls, Sans-IO)"]
    charts["krui-charts"]:::ctrl
    bevy["krui-bevy (ECS inspector + viewport adapter)"]:::ctrl
  end

  subgraph BACKENDS["Backends / Adapters"]
    native["krui-native (ViewTreeBridge + NativeApp)"]:::front
    web["krui-web (WebDomTreeBridge, wasm)"]:::front
    renderer["krui-renderer (wgpu/tiny-skia + ExternalViewport)"]:::front
    assets["krui-assets"]:::front
  end

  subgraph FRONT["Frontend"]
    ui["ui (Prop/Emit/Job, UiTurnDriver)"]:::front
    macros["ui-macros"]:::front
  end

  subgraph ENGINE["Native Engine (Sans-IO)"]
    core["krui-core"]:::engine
    css["krui-css-engine (+ layout: taffy owner)"]:::engine
    text["krui-text (cosmic-text owner)"]:::engine
  end

  subgraph REACTIVE["Reactive Binding"]
    reactive["krui-ui-reactive"]:::contract
  end

  subgraph CONTRACTS["Contracts (Sans-IO, signals-free)"]
    hostapi["krui-host-api"]:::contract
    scene["krui-scene"]:::contract
    a11y["krui-a11y"]:::contract
    uitypes["krui-ui-types (pure)"]:::contract
  end

  subgraph FOUND["Foundation (zero-dep)"]
    signals["krui-signals"]:::found
    style["krui-style"]:::found
  end

  showcase --> krui
  showcase --> ui
  krui --> native
  krui --> web
  krui --> winit
  krui --> charts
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

### 2. Dependency Allowlist, R4 Reasons & Transitive Bans

Enforced by `crates/integration-tests/tests/architecture_dependency_gate.rs` (every `ALLOWED_INTERNAL_DEPS` entry carries a mandatory R4 `reason`: dependency direction, target/platform isolation, or optional heavy external dep isolation):

- **Direct `ALLOWED_INTERNAL_DEPS`**:
  - `krui-style`: `[]`
  - `krui-signals`: `[]`
  - `krui-ui-types`: `["krui-style"]`
  - `krui-ui-reactive`: `["krui-ui-types", "krui-signals", "krui-style"]`
  - `krui-css-engine`: `["krui-style"]` (`taffy` and `slotmap` gated behind `feature = "taffy"`)
  - `krui-text`: `["krui-style"]` (`system-fonts` OS I/O feature-gated)
  - `krui-a11y`: `["krui-style"]`
  - `ui-macros`: `["krui-css-engine"]` (zero `taffy`/`slotmap`)
  - `krui-scene`: `["krui-ui-types", "krui-style"]`
  - `krui-charts`: `["krui-ui-types", "krui-signals", "krui-style"]` (Sans-IO)
  - `krui-web`: `["krui-ui-reactive", "krui-ui-types", "krui-signals", "krui-style"]`
  - `krui-assets`: `["krui-ui-types"]`
  - `ui`: `["ui-macros", "krui-ui-types"]`
  - `krui-host-api`: `["krui-scene", "krui-a11y", "krui-ui-types", "krui-style"]`
  - `krui-renderer`: `["krui-scene", "krui-ui-types", "krui-style"]`
  - `krui-core`: `["krui-host-api", "krui-scene", "krui-css-engine", "krui-text", "krui-a11y", "krui-ui-reactive", "krui-ui-types", "krui-signals", "krui-style"]` (Sans-IO)
  - Shells (`krui-winit`, `krui-android-ffi`, `krui-kms`, `krui-engine-host`): `["krui-host-api", "krui-scene", "krui-a11y", "krui-renderer", "krui-ui-types", "krui-style"]`
  - `krui-native`: `["ui", "krui-core", "krui-host-api", "krui-scene", "krui-a11y", "krui-ui-types", "krui-style"]`
  - `krui-bevy`: `["krui-host-api", "krui-renderer", "krui-signals", "krui-ui-types"]` (Sans-IO; `krui-renderer`, `krui-host-api`, and `wgpu` gated behind `feature = "viewport"`)
  - `krui`: facade (`ui`, `krui-signals`, `krui-style`, `krui-ui-reactive`, `krui-ui-types`, `krui-charts`, `krui-native`, `krui-host-api`, `krui-scene`, `krui-winit`, `krui-assets`, `krui-web`)
  - `krui-showcase`: `["krui", "ui"]`
  - `krui-bench`, `krui-integration-tests`: verification/benchmark crates (`VERIFY_TOOL_DEPS`)
- **Transitive Reachability Bans (`FORBIDDEN_TRANSITIVE_DEPS`)**:
  - `krui-ui-types` -/-> `krui-signals`
  - Shells (`krui-winit`, `krui-engine-host`, `krui-kms`, `krui-android-ffi`), `krui-host-api`, `krui-renderer`, `krui-scene`, `krui-assets` -/-> `krui-signals`, `krui-ui-reactive`, `krui-core`, `ui`, `krui-native`, `krui-web`
  - `ui` -/-> `krui-signals`, `krui-ui-reactive`, `krui-core`, `krui-winit`
  - `krui-charts` -/-> `krui-core`, `krui-native`, `krui-css-engine`
  - `krui-bevy` -/-> `krui-core`, `krui-native`, `krui-engine-host`, `krui-winit`
- **Canonical `UiWaker` & `WakeCallback`**: `krui_ui_types::UiWaker` is the sole trait definition; zero-dep `krui-signals` accepts `WakeCallback = Arc<dyn Fn() + Send + Sync + 'static>` bridged at assembly points (`core`, `native`, `ui`, `web`).

### 3. Controls Tier & `ExternalViewport`

- `krui-charts` and `krui-bevy` are **Sans-IO user controls** (`SANS_IO_CRATES` enforced).
- GPU viewport allocation, MSAA resolve, depth attachment, 120ms resize throttling (`ResizeThrottleState`), and external texture registration live in `krui-renderer::ExternalViewport` (`#[cfg(feature = "gpu")]`), decoupled from `krui-host-api`.
- `krui-bevy::BevyViewportControl` consumes `ExternalViewport` under default feature `viewport`; `krui-engine-host` handles in-pass HUD integration tests (`crates/engine-host/tests/in_pass_hud_integration.rs`).

### 4. Mobile Hybrid Architecture & Sanctioned-Unsafe Policy

- Mobile shells follow the **hybrid** model: Kotlin `InputConnection` / Swift `UITextInput` owns native IME, while Rust `wgpu` renders into the provided surface (`ANativeWindow` / `CAMetalLayer`). Full mobile GPU shell implementations are out of scope for this freeze.
- All workspace crates and bin roots declare `#![forbid(unsafe_code)]`, with only **2 sanctioned-unsafe shells** defined in `SANCTIONED_UNSAFE_SHELLS`:
  - `android-ffi` (max `unsafe` blocks/items: `0`, max exported symbols: `10`; currently `0` `unsafe {}` blocks and `7` `#[unsafe(no_mangle)]` attributes in `crates/android-ffi/src/jni_entrypoints.rs`)
  - `shell-ios` (planned; max `unsafe` blocks/items: `0`, max exported symbols: `10`)
- Sanctioned crates declare `#![deny(unsafe_code)]`, forbid multi-op/undocumented unsafe blocks, require `// SAFETY:` on every future `unsafe` block, and are audited by `crates/integration-tests/tests/probe_and_bench_gates.rs` and `crates/integration-tests/tests/bench_and_lint_gates.rs`.

### 5. Web DOM Primary + Canvas Island & WASM Budget

- **Browser DOM + native CSS** remains the primary `wasm32` backend (`krui-web`). Heavy 2D/3D graphics render inside canvas island slots rather than shipping `krui-css-engine`, `taffy`, `cosmic-text`, `tiny-skia`, `wgpu`, `krui-core`, `krui-text`, or `krui-renderer` in WASM.
- Enforced by `crates/integration-tests/tests/wasm_footprint_gate.rs` (using `-e normal,no-proc-macro` for wasm targets, plus a `ui-macros` check ensuring zero `taffy`/`slotmap`).
- **WASM +5% Size Budget** (from P0 baselines):
  - Raw `wasm-release` (`target/wasm32-unknown-unknown/wasm-release/krui-showcase-wasm.wasm`): P0 baseline **`1,172,501` B** -> ceiling **`1,231,127` B** (enforced by `just targets`; P6 measured **`1,172,446` B**).
  - Optimized `tools/build_release.ps1 -Target wasm` (`web/pkg/krui_showcase_wasm_bg.wasm`): P0 baseline **`248,621` B** -> ceiling **`261,053` B** (P7 measured **`248,709` B**, gzip `114,493` B, brotli `97,337` B; hygiene PASS).

### 6. Contract Evolution Policy & Facade-Only Re-Exports

- **`#[non_exhaustive]`** is applied strictly to shell-consumed output/state enums so shells degrade gracefully via `_ =>`:
  - `krui_host_api::{NextFrame, ImeSessionState, PointerInteractionState, ClipboardRequest}`
  - `krui_ui_types::InputKind`
- **Closed enums** (exhaustive matching required; no `#[non_exhaustive]`): `HostInputEvent`, `HostImeCommand`, `DrawPrimitive`, `CanvasCommand`, `UiDomEventKind`, `EditorActionKind`.
- **Structs**: no `#[non_exhaustive]` (preserves struct literal construction across crates).
- **Traits**: new methods on contract traits require default implementations.
- **Facade-only re-exports**: `pub use krui_*` inside `crates/*/src/**/*.rs` is banned by `only_facade_reexports_workspace_crates` in `crates/integration-tests/tests/change_locality_gate.rs`. Allowed exceptions: root `src/lib.rs`, `crates/ui/src/lib.rs` `pub use ui_macros::{View, Widget};`, and `crates/ui/src/lib.rs` `#[doc(hidden)] pub mod __private`.

### 7. Change-Locality Rules (R1–R5)

Enforced by `crates/integration-tests/tests/change_locality_gate.rs` and `architecture_dependency_gate.rs`:
- **R1**: Zero `_ =>` wildcards in production `match` on `DrawPrimitive`, `CanvasCommand`, `HostInputEvent`, `HostImeCommand`, `UiDomEventKind`, plus `DrawPrimitive` match-file ceilings (`core <= 4`, `renderer <= 12`, `scene <= 2`).
- **R2**: Each shell crate constructs `HostInputEvent::` in at most 1 production file (`input_translate.rs`).
- **R3**: Single-owner crates for heavy external libraries (`taffy`/`cssparser` -> `krui-css-engine`, `cosmic_text` -> `krui-text`, `tiny_skia` -> `krui-renderer`, `wgpu` -> `krui-renderer` + shells/bevy viewport).
- **R4**: Every crate in `ALLOWED_INTERNAL_DEPS` documents a non-empty existence reason.
- **R5**: Hard ban on `_aux`, `_ext`, `_misc`, `_part\d*`, `_wave\d*`, `_round\d*` source suffixes, plus exact ratchets for 13 legacy `*_ops.rs` files and 27 history-named test files.

### 8. Rust Edition 2024 & Workspace Packaging

- `[workspace.package]` sets `edition = "2024"` (`rust-version = "1.91"`) and `publish = false`; all 26 member manifests inherit `publish.workspace = true` or declare `publish = false`.
- All `r#gen` / `gen` identifiers were renamed to `generation`; all 7 JNI exports use `#[unsafe(no_mangle)]`.

### 9. Unfreeze Procedure

Any change that alters a frozen layer boundary, allowlist edge, transitive ban, sanctioned-unsafe shell budget, WASM forbidden crate list, or contract evolution rule requires:
1. A new ADR under `docs/decisions/` stating the rationale, alternatives rejected, and blast radius.
2. The minimal allowlist / gate constant update (e.g., 1 line in `ALLOWED_INTERNAL_DEPS`, `SANCTIONED_UNSAFE_SHELLS`, or `WASM_FORBIDDEN_CRATES`).
3. Green `just verify`, `just targets`, and `just merge-gate` with zero new `#[allow(...)]` or weakened assertions.

## Consequences

- `krui-ui-types`, `krui-scene`, `krui-host-api`, `krui-renderer`, `krui-assets`, `ui`, and all shells cannot pull in `krui-signals` or `krui-ui-reactive` transitively.
- Adding a new `DrawPrimitive` or `CanvasCommand` variant produces compile errors everywhere handling is missing (R1).
- Mobile shells share one `input_translate.rs` pattern (R2) and pre-wired `SANCTIONED_UNSAFE_SHELLS` AST gates.
- Post-freeze follow-up (non-blocking): progressively lower R1 `DrawPrimitive` match-file ceilings (`renderer` `12` -> `<= 5`) by moving bounds/damage helpers onto `krui-scene`.
