# KRui Uncapped-FPS & Incremental Performance Architecture Design

- **Date**: 2026-12-01
- **Status**: Draft (Builder Check Resolved — Pending User Approval)
- **Scope**: Performance optimization only — CPU hot-path slimming, Stylo/Text caching, subtree retained paint + viewport culling, safe-`wgpu` persistent target partial repaint + scroll pixel shift, uncapped display-native frame pacing, and 4 real-world stress benchmark gates.
- **Explicitly Deferred (Separate Follow-Up Specs)**: `.krui` DSL / state-pattern consolidation, Android GPU / iOS mobile shells, Rust Edition 2024 / `wgpu` major-version upgrade.

---

## 1. Intent & Why

Modern users notice UI stutter immediately on 144Hz–360Hz displays and abandon frameworks that drop frames during scrolling, hovering, typing, or window resizing. KRui already has a strong foundation (Stylo 0.22 pure CSS with 229/229 Tailwind v4 conformance, Taffy 0.15, single-batch WGSL SDF GPU rendering, `TinySkia` CPU fallback, zero runtime parser in release, and native-grade CJK/Korean IME), and the user decided to **keep and optimize KRui** rather than switch to or fork `zgui`.

However, code inspection revealed six concrete bottlenecks holding KRui back on large UIs and high-refresh monitors:
1. Hardcoded `FRAME_PACE_120HZ` (`8,333 us`) caps animation/redraw pacing even on 144Hz/240Hz/360Hz displays (`crates/winit/src/window_helpers.rs`, `window_loop.rs`, `multi_window_runner.rs`).
2. `TextEngine` (`crates/text/src/lib.rs`, `cache.rs`) uses a `256`-entry LRU cache whose key includes `max_width_q` and locks a process-global `Mutex<FontContext>` (`SHARED_FONT_CONTEXT`). Screens with >256 text nodes thrash the cache and reshape every paragraph on every resize pixel.
3. `StyloStyleEngine` (`crates/stylo-bridge/src/engine.rs`) re-lowers `ComputedValues` per node without exploiting Stylo's shared `ServoArc<ComputedValues>` pointer equality and lacks a pre-Stylo selector dependency filter for unreferenced class/attribute/state mutations.
4. `ViewTree::build_paint_scene_into` (`crates/core/src/view_tree/paint_scene/paint.rs`, `stacking.rs`) runs a full-slab `O(N)` scan (`scan_scene_fast_flags`) and clears/re-emits the entire `PaintScene` every frame, even when a single button hovers or a scroll container translates by a few pixels.
5. `WindowSurfacePresenter` / `WgpuRenderer` (`crates/renderer/src/presenter.rs`, `wgpu_backend.rs`, `gpu_context.rs`) renders the full viewport to the swapchain every frame despite already having `DamageTracker` and `offscreen_target`, and uses `wgpu::MemoryHints::Performance` (reserving large ~192 MiB initial allocator blocks on integrated GPUs).
6. `krui-bench` (`src/bin/krui-bench.rs`) only measures a 2-card micro-scene at 120Hz rather than large-tree interaction, 10k-row scrolling, drag resize, and spreadsheet-style virtual grids.

This design absorbs the highest-ROI incremental techniques from `zgui`, `GPUI`, and `Frust` **without adding any `unsafe` code, without replacing Taffy 0.15, and without expanding KRui's 23-crate architecture**.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **No artificial software FPS cap**: Remove hardcoded 120Hz ceilings. Drive displays at their full native refresh rate (60 / 120 / 144 / 165 / 240 / 360 / 540Hz) in `DisplayNative`, minimize input-to-pixel latency in `LowLatency`, and support full hardware-limit benchmarking in `Uncapped`.
- **Sub-2ms sparse & scroll frames**: Reach `p99 <= 2,000 us` for 2,500-node sparse interactions (hover/click/Korean IME keystroke), 10,000-row virtual list scrolling, and 1,000×20 spreadsheet grid scrolling/editing, and `p99 <= 4,000 us` for 2,500-node drag resize (`reshapes == 0`).
- **Zero-`unsafe` GPU partial repaint & scroll pixel shift**: Reuse a persistent `wgpu::Texture` composed target (`LoadOp::Load` + damage scissor rects + `copy_texture_to_texture` scroll shift) strictly through safe `wgpu 23` APIs.
- **0% idle CPU preserved**: Static UIs and occluded/minimized windows perform zero frames and wake only on events or due timers (except when the caller explicitly selects `FramePacingMode::Uncapped`).
- **Pixel-exact parity**: Partial/retained GPU rendering must produce bit-identical pixels to full-frame rendering on all tested scenes.

### Non-Goals
- Replacing `taffy 0.15.1` with a custom incremental layout engine (e.g., `cephal`).
- Writing custom `unsafe` DXGI (`IDXGISwapChain1::Present1`) or Vulkan (`VK_KHR_incremental_present`) swapchains outside `wgpu`.
- Changing `.krui` DSL syntax, `krui-patterns` APIs, or adding mobile GPU shells in this wave.
- Upgrading Rust `edition = "2024"` or bumping `wgpu` from `23.0.1` to `30.x`.

### Anti-Goals (Failure Conditions Even If Benchmarks Pass)
- Breaking `#![forbid(unsafe_code)]` in `krui-core`, `krui-text`, `krui-renderer`, `krui-winit`, or increasing `unsafe` counts in `krui-stylo-bridge` / `krui-android-ffi`.
- Causing visual corruption (stale pixels, smeared scroll trails, broken `backdrop-filter` / `box-shadow` / `opacity` groups) under partial repaint.
- Spinning CPU/GPU at 100% during idle or caret-blinking when `DisplayNative` or `LowLatency` is active.
- Regressing Tailwind v4 CSS conformance (229/229), CJK/Korean IME pinning, M3 1.00px showcase parity, or `TinySkiaRenderer` CPU fallback.
- Achieving benchmark numbers via fake shortcuts (e.g., skipping actual GPU submission, measuring without `device.poll(Wait)` in `krui-bench`, or hardcoding benchmark node IDs).

---

## 3. Constraints

1. **Safety & Lint Discipline**: `#![forbid(unsafe_code)]` across all crates touched except `krui-stylo-bridge` (`#![deny(unsafe_code)]`, 0 `unsafe {}` blocks). Zero `unwrap`/`expect`/`panic!` in production paths. Workspace `clippy.toml` and `[workspace.lints.clippy]` limits untouched; file ≤ 500 lines (hard 560), function ≤ 60 lines (hard 80).
2. **Existing Dependency Pins**: Must compile on `wgpu = "23.0.1"`, `taffy = "0.15"`, `stylo = "0.22.0"`, `cosmic-text = "0.12.1"`, `winit = "0.30.8"`.
3. **Dual Backend & Engine Host Compatibility**: `TinySkiaRenderer`, `WgpuRenderer`, `WindowSurfacePresenter`, `krui-engine-host` (shared external `wgpu::Device`/`Queue`), and `krui-web` must all continue building and passing tests cleanly.
4. **Release Binary Purity**: `krui-compiler` and `krui-preview` remain completely absent from default/release builds.

---

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **Option 1: CPU-only slimming + uncapped pacing** | Fix text cache, Stylo pointer cache, subtree paint cache, viewport culling, dynamic pacing; keep full-viewport GPU redraw every frame. | Lowest renderer complexity, but 4K/large viewports still re-rasterize full screen on 1px caret blink or scroll. | Rejected (leaves GPU bandwidth on the table when `offscreen_target` + `DamageTracker` already exist) |
| **Option 2: CPU slimming + Safe-`wgpu` Persistent Target & Scroll Shift (Chosen)** | Option 1 + persistent offscreen composed texture (`LoadOp::Load` + damage scissor + `copy_texture_to_texture` scroll shift + single fullscreen blit) + 4 real-world stress gates. | Adds 1 persistent viewport texture (+ lazy scroll scratch) and requires strict damage-parity tests; keeps `#![forbid(unsafe_code)]`, 23 crates, and absorbs ~90% of `zgui`'s end-to-end incremental performance. | **Selected** |
| **Option 3: Full `zgui`-class rewrite / fork** | Custom `unsafe` DXGI/Vulkan swapchains + custom incremental layout engine (`cephal`) + `Parley`, or forking `zgui`. | Huge maintenance burden (65 crates or heavy `unsafe`), stalls DSL/mobile progress, or loses HTML/Tailwind/hot-reload/CPU fallback. | Rejected |

---

## 5. Detailed Design

The optimization spans **6 cohesive tracks**, ordered so each track can be built, verified with before/after telemetry, and merged independently.

### Track 1: Uncapped Display-Native Frame Pacing & Resize Coalescing (`krui-winit`, `krui-renderer`)

1. **Frame Pacing Policy (`FramePacingMode`)** — exposed in both `krui_winit::WindowOptions` and `krui_winit::WindowSpec` (with `WindowSpec::with_pacing_mode(...)`, default: `DisplayNative`) and re-exported at `krui::FramePacingMode`:
   - `DisplayNative` (default): No software FPS ceiling. Queries active monitor refresh period via `window.current_monitor().and_then(|m| m.refresh_rate_millihertz())` (fallback 60Hz only if OS reports `None`). Uses `wgpu::PresentMode::AutoVsync` (or `Fifo`). During animations, wakes at the monitor's exact refresh interval (e.g., `6,944 us` at 144Hz, `4,167 us` at 240Hz, `2,778 us` at 360Hz, `1,852 us` at 540Hz) — never clamped to 120Hz. When `!has_active_animations && !paint_dirty`, parks with `ControlFlow::Wait` (**0% CPU**).
   - `LowLatency`: Selects `wgpu::PresentMode::Mailbox` (fallback `AutoVsync`). On user input or animation tick, requests redraw immediately without waiting for a software timer, while still parking (`ControlFlow::Wait`) when idle/occluded (**0% idle CPU**).
   - `Uncapped`: Selects `wgpu::PresentMode::Immediate` (fallback `Mailbox` → `AutoNoVsync` → `AutoVsync`) and uses `ControlFlow::Poll` whenever the window is visible (not hidden or minimized) — including static UIs, so callers opting into `Uncapped` can measure peak hardware FPS/throughput continuously; hidden/minimized windows still park with `ControlFlow::Wait`.
   - **API Compatibility (`window_helpers.rs`)**: Introduce `compute_paced_idle_control_flow(..., pacing: FramePacingMode, monitor_interval: Duration, now: Instant) -> ControlFlow` for `StandardWindowHost`, `MultiWindowRunner`, and `embed_panel` (removing `FRAME_PACE_120HZ` from all active event loops). Keep `FRAME_PACE_120HZ`, `compute_idle_control_flow`, and `compute_window_idle_control_flow` intact (optionally `#[deprecated]`) so existing external callers and unit tests asserting 120Hz helper behavior remain unbroken.
2. **Dynamic `FrameTelemetry` Budgets (`crates/winit/src/session.rs`)**:
   - Add `BUDGET_144FPS_US = 6_944`, `BUDGET_240FPS_US = 4_167`, and `meets_budget_us(budget_us: u64) -> bool` alongside existing helpers.
3. **OS Resize Storm Coalescing (`window_loop.rs`, `multi_window_runner.rs`)**:
   - Rapid `WindowEvent::Resized` events record `pending_resize: Option<(u32, u32)>` without synchronously running full layout + GPU swapchain reconfigure on every event.
   - Surface reconfigure + relayout + paint execute at most once per display refresh interval (or immediately on `RedrawRequested` when `now - last_resize_frame >= monitor_interval`), always applying the latest dimensions.
4. **Cosmetic Caret Blink Isolation**:
   - Keep the 500ms caret blink timer completely separate from `has_active_animations` so an idle focused input never wakes at 144–540Hz, and mark only the caret node/rect dirty on blink toggle.

### Track 2: Width-Independent Text Shaping & Cache Overhaul (`krui-text`)

1. **Split Cache Architecture (`crates/text/src/cache.rs`, `lib.rs`)**:
   - **L1 Shaping Cache (`ShapedRunCache`)**: Keyed by `(spans_text_and_style, white_space_norm_flavor, font_size_q, line_height_q, letter_spacing_q, scale_pct, font_face_epoch)` — **explicitly excluding `max_width_q` and `text_align`**. Stores normalized-text shaped glyph runs, per-grapheme/word advance widths, UAX #14 break opportunities, `has_rtl` flag, intrinsic single-line `(width, height)`, and pre-shaped ellipsis glyph metrics for that font style. Capacity raised from `256` to **`4,096`** (configurable via `TextEngine::with_cache_capacity`).
   - **L2 Wrapped Layout Cache (`WrappedLayoutCache`)**: Keyed by `(ShapingKeyHash, max_width_q, text_align, white_space, word_break, overflow_wrap, ellipsis, line_clamp)` with capacity **`4,096`**.
   - **Resize Fast-Path & BiDi Correctness Boundary**:
     - If `max_width` is `None` or `max_width >= intrinsic_single_line_width` (or `WhiteSpaceMode::NoWrap` without ellipsis truncation), return the L1 single-line layout directly (applying `text_align` offsets arithmetically) with **0 `cosmic-text` calls and 0 lock acquisitions**.
     - For multi-line wrapping of LTR text (`!has_rtl`, covering Korean/CJK/Latin/numbers), perform pure arithmetic line-breaking (and cached ellipsis truncation if enabled) over the cached L1 glyph/word runs with **`shape_calls == 0`**.
     - **Wrapped BiDi Fallback**: When `has_rtl == true` and multi-line wrapping occurs (`max_width < intrinsic_single_line_width`), fall back to `cosmic-text` to guarantee 100% bit-identical UAX #9 Rule L2 per-line visual reordering and IME caret offsets rather than re-implementing UAX #9 L2 manually.
     - Expose counters on `TextEngine` (`shape_calls`, `wrap_calls`, `cache_hits`) so `krui-bench` and tests can assert `shape_calls == 0` during LTR/CJK width resize.
2. **Eliminate Per-Call Global Mutex Contention**:
   - When reading from L1/L2 caches in `TextEngine`, check the local `TextEngine` caches **before** touching `SHARED_FONT_CONTEXT`. Cache `font_face_epoch` via an `AtomicU64` (`FONT_FACE_EPOCH`) instead of acquiring `SHARED_FONT_CONTEXT.lock()` on every `current_epoch()` check.

### Track 3: Stylo Selector Pre-Filter & `ComputedValues` Pointer Deduplication (`krui-stylo-bridge`)

1. **Pre-Stylo Selector Dependency Index (`crates/stylo-bridge/src/selector_filter.rs`)**:
   - When stylesheets are added, replaced, or removed (`add_stylesheet` / `replace_stylesheet` / `remove_stylesheet`), scan the parsed Stylo rules once to build a compact `SelectorDepIndex`:
     - `referenced_classes: HashSet<Atom>` (or sorted Vec for small sheets)
     - `referenced_attrs: HashSet<Atom>`
     - `referenced_states: ElementState` bitmask (e.g., whether any selector uses `:hover`, `:focus`, `:active`, `:disabled`, `:checked`, `:focus-within`)
   - In `StyloStyleEngine::apply_mutation`:
     - If a class toggle adds/removes a class not in `referenced_classes`, update the DOM node's class list silently **without** taking a Stylo snapshot or marking restyle dirty.
     - Same for unreferenced attribute updates and unreferenced `ElementState` bit changes (note: `style` attribute and structural mutations always proceed normally).
   - Fallback safety: If any stylesheet contains universal attribute/`:has()` patterns that cannot be safely filtered, set conservative bypass flags (`filter_classes_conservative`, `filter_attrs_conservative`) so correctness is never compromised.
2. **Epoch-Scoped `ComputedValues` Lowering Cache (`crates/stylo-bridge/src/lowering_cache.rs`)**:
   - During `restyle` / `sync_styles`, Stylo's style-sharing cache assigns identical `ServoArc<ComputedValues>` pointers to sibling elements with matching styles (e.g., 1,000 list rows or table cells).
   - Cache lowered `(PaintStyle, TextStyle, BoxMeta)` keyed by `Arc::as_ptr(&cv) as usize` (safe integer key, **zero `unsafe`**, cleared/invalidated at `restyle` end so no pointer-reuse ABA hazard across frames).
   - On cache hit, clone the pre-lowered structs directly instead of re-converting dozens of CSS properties per node.
   - Track `restyle_skipped_by_filter` and `lowering_cache_hits` counters for benchmark verification.

### Track 4: `O(1)` Stacking Flags, Viewport Culling, Subtree Retained Paint & `PaintSlot` Fast-Patch (`krui-core`)

1. **`O(1)` Scene Flags (`crates/core/src/view_tree/paint_scene/stacking.rs`)**:
   - Replace `scan_scene_fast_flags`'s per-frame `for n in &inner.nodes` loop with maintained counters (`live_dialog_count: u32`, `live_neg_z_count: u32`) updated on node creation/disposal and style change.
2. **Viewport & Clip Culling During Stacking Walk**:
   - Maintain an active world-space `cull_rect: LayoutRect` (initialized to viewport `(0, 0, viewport_w, viewport_h)`, intersected with every clipping container's world rect).
   - Before emitting a node or recursing into its children: if the node clips overflow (or has no out-of-flow/overflowing descendants — tracked by a `subtree_visual_bounds: LayoutRect` computed lazily during layout) and its `subtree_visual_bounds` is disjoint from `cull_rect`, **skip the entire subtree in `O(1)`**.
   - Preserve sticky/fixed/top-layer correctness: nodes with `has_fixed_or_top_layer_descendant` bit are never culled by an intermediate scroll clip.
3. **Subtree Retained `DrawPrimitive` Cache + Scroll Delta Metadata**:
   - Attach an optional `RetainedPaintCache { dirty: bool, local_primitives: Vec<DrawPrimitive>, origin_offset: (f32, f32) }` on stacking contexts and scroll containers (`overflow: scroll | auto | hidden`).
   - When a node's paint/layout changes, bubble `paint_cache_dirty = true` up to the nearest caching ancestor (not the whole tree).
   - On emit, an unchanged cached subtree replays its stored primitives with simple translation offset adjustment (skipping text shaping queries, box layer computation, and stacking sorts).
   - Define `FrameDamageOutput { did_relayout: bool, dirty_rects: Vec<DamageRect>, scroll_shifts: Vec<ScrollShiftHint> }` returned by a new `ViewTree::build_paint_scene_with_damage_into(...)` helper (keeping `build_paint_scene` and `build_paint_scene_into` unchanged for existing callers, and keeping `PaintScene::PartialEq` clean of transient per-frame damage metadata). Record `scroll_shifts` (`{ clip_rect, dx_px, dy_px }`) when a single scroll container's `scroll_x`/`scroll_y` changed without layout/content invalidation.
4. **GPU-Direct `PaintSlot` Fast-Patch (Zero `PaintScene` Rebuild on Compositor Ticks)**:
   - When **only** Tier-1 compositor `PaintSlot`s (`transform`, `opacity`, `background_color`) changed since the previous frame (no DOM, layout, text, or structural change):
     - Reuse the previous frame's `PaintScene` and patch only the affected primitive slot indices via a compact `SlotPatchMap` (node → primitive index ranges), marking only the union of old+new bounds as `DamageRect`s.
     - Zero tree walk, zero stacking sort, zero text re-emission.

### Track 5: Safe-`wgpu` Persistent Composed Target, Damage Scissor & Scroll Pixel Shift (`krui-renderer`)

1. **Damage Contract & `DamageTrackingMode` Opt-In (`krui-core`, `krui-renderer`, `krui-winit`)**:
   - Keep `DamageTrackingMode::DirtyFlagOnly` as `#[default]` on `ViewTree::new()` so `krui-engine-host`, `VulkanWgpu`, and raw unit tests remain unaffected. Enable `DamageTrackingMode::BoundingRects` automatically in `EngineSession::new*`, `StandardWindowHost`, and `MultiWindowApp` (with a sensible default `max_rects_per_commit = 32`).
   - Keep `RendererBackend::render_scene(&mut self, scene: &PaintScene)` and `WindowSurfacePresenter::present_scene(&mut self, scene: &PaintScene)` as full-frame paths for backward compatibility.
   - Add `RendererBackend::render_scene_damaged(&mut self, scene: &PaintScene, dirty: &[DamageRect], scroll_shifts: &[ScrollShiftHint]) -> FrameRenderStats` (defaulting to `self.render_scene(scene)` on backends without damage support, implemented on `TinySkiaRenderer` and `WgpuRenderer`, forwarded by `AdaptiveRenderer`) and `WindowSurfacePresenter::present_scene_damaged(...)`, and wire `EngineSession::step_frame_internal` and `StandardWindowHost`/`MultiWindowRunner` to use them.
2. **GPU Allocator & Pipeline Hygiene (`crates/renderer/src/gpu_context.rs`)**:
   - Replace `memory_hints: wgpu::MemoryHints::Performance` with `wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (8 << 20)..(256 << 20) }` to cut idle VRAM reservation from ~192 MiB to ~12 MiB on integrated GPUs.
   - Pre-warm the swapchain surface format's `FormatPipelines` once at configure time and keep `EncoderSegment` buffers persistently allocated with geometric growth (no per-frame `Vec` reallocation).
3. **Persistent Composed Target & Partial Damage Rendering (`wgpu_backend.rs`, `presenter.rs`, `wgpu_compositor.rs`, `wgpu_compositor_exec.rs`)**:
   - Both `WgpuRenderer` and `WindowSurfacePresenter` maintain a persistent offscreen texture (`composed_target`, `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC | COPY_DST`) sized to physical `(width, height)`.
   - **Three-Way Render Dispatch in `*_damaged(...)`**:
     - **Case A — No-Op Redraw (`dirty.is_empty() && scroll_shifts.is_empty()` while `composed_target` is valid)**: Skip re-rendering `composed_target` completely (`0` primitives emitted/drawn); on `WindowSurfacePresenter`, only blit/copy the already valid `composed_target` to the swapchain if a present was explicitly requested.
     - **Case B — Full-Frame Render (`LoadOp::Clear`)**: Triggered whenever `composed_target` is invalid/newly resized/format-changed, `damage_coverage >= 65%`, `scene.clear_color` changed, or any active `backdrop-filter` / full-surface CSS filter intersects outside the expanded damage region (when `backdrop-filter` is present inside a damage rect, expand the damage rect by `ceil(blur_radius * 2.5)` px).
     - **Case C — Partial-Damage Incremental Render**:
       1. **Scroll Pixel Shift (`ShiftScratch`)**: If `scroll_shifts` contains a clean integer-pixel translation `(dx, dy)` inside a non-overlapping opaque scroll clip without `position: fixed`/`sticky` children overlapping the shifted region, allocate a lazy `ShiftScratch` texture (`COPY_SRC | COPY_DST`) and issue two `encoder.copy_texture_to_texture` calls (`composed -> scratch -> composed`) to shift surviving pixels, restricting the redraw damage rect to the newly uncovered strip.
       2. **Damage-Culled Pass Execution**: For each clamped physical `DamageRect`, filter `DrawPrimitive`s to those overlapping the damage rect (preserving `PushLayer`/`PopLayer` balance and expanding for `box-shadow` spread/blur), encode only those instances, and execute the render pass on `composed_target` with **`LoadOp::Load`** and **`render_pass.set_scissor_rect(x, y, w, h)`** (clearing only the damaged rect first via an opaque background SDF quad of `scene.clear_color` inside the scissor).
       3. **Present to Swapchain**: Present `composed_target` to the acquired swapchain texture via `encoder.copy_texture_to_texture` (when formats match and swapchain supports `COPY_DST`) or a single 3-vertex fullscreen textured blit pass (~0.05ms).
   - **Bit-Exact Verification Mode**: Add a test helper and optional debug env `KRUI_VERIFY_DAMAGE_PARITY=1` that renders the same scene both incrementally (`*_damaged`) and full-frame (`render_scene`) on `WgpuRenderer` and asserts max channel diff `== 0`.
   - **External Engine Host (`krui-engine-host`) Safety**: In-pass 3D engine hosts (`DirtyFlagOnly` mode, rendering directly onto the engine's swapchain) bypass persistent offscreen composition and keep direct single-pass submission unchanged.

### Track 6: Real-World 144Hz+ Benchmark & Regression Gate Suite (`src/bin/krui-bench.rs` + `crates/integration-tests`)

Upgrade `krui-bench` while **preserving default CLI behavior** (`krui-bench` with no suite flag runs the exact existing 2-card `[TinySkia]` + `[Wgpu]` benchmark and stdout format so `probe_and_bench_gates.rs` and existing regex checks remain 100% compatible). Add `--suite <core|stress|all>` (default `core`), where `--suite stress` runs **4 controlled `Wgpu` Release scenarios** (30 warmup frames, 200+ measured frames, `device.poll(Wait)`, reporting `p50`, `p95`, `p99`, `max`, plus deterministic structural counters; `TinySkia` is skipped on large-UI stress suites, and `--allow-missing-wgpu` permits clean `SKIPPED` exit on GPU-less CI runners):

| Scenario | Workload | Primary Budgets (`Wgpu` Release) | Structural Invariants (0-tolerance) |
|---|---|---|---|
| `sparse_2500_interaction` | 2,500-node gallery: button hover, click class/data toggle, Korean IME preedit/commit | `p99 <= 2,000 us` | `relayouts == 0` (hover/color), `reshapes <= 1` (keystroke), `damage_coverage < 10%` |
| `virtual_list_10k_scroll` | 10,000-row virtualized list (windowed slice + scroll container), 120 scroll steps | `p99 <= 2,000 us` | `restyles == 0` & `relayouts == 0` on sub-row pixel shift, culled primitives > 0 |
| `resize_2500_drag` | 2,500-node responsive flex/grid layout dragged across 32 width steps | `p99 <= 4,000 us` | `shape_calls == 0` (width-independent L1 shaping hits), coalesced resize steps bounded |
| `excel_grid_1000x20` | 1,000×20 spreadsheet grid (virtualized DOM header + `<canvas>` or virtualized cell window) scroll + single cell edit | `p99 <= 2,000 us` | `relayouts == 0` on cell value edit/scroll, `damage_coverage < 15%` |

- `probe_krui.ps1` runs both `krui-bench` (`core`) and `krui-bench --suite stress` (enforcing `Wgpu` budgets when a hardware adapter is present).
*(No new `.krui` DSL syntax is needed for the virtualized list/grid: the benchmark and reusable helper use standard `Signal<Vec<VisibleRow>>` windowed by scroll offset + spacer height or `<canvas>` grid drawing, proving real app patterns work today.)*

---

## 6. Verification Plan & Risk Mitigations

1. **Before/After Baseline Capture**: Before Track 1 code lands, build and run the new 4-scenario `krui-bench` harness on unmodified `main` and record exact `p50`/`p99` + structural counts as the baseline.
2. **Per-Track Correctness Gates**:
   - Track 1: Unit tests for `FramePacingMode` control-flow decisions (0% idle CPU, monitor refresh calculation, resize coalescing cap).
   - Track 2: Text layout equivalence tests verifying L1/L2 split cache produces identical `ShapedTextLayout` / IME caret geometry across Korean/CJK/BiDi/ellipsis/multiline cases, `shape_calls == 0` on LTR/CJK width resize, and clean fallback for wrapped multi-line BiDi (`has_rtl`).
   - Track 3: Stylo selector filter tests (including `:has()`, attribute selectors, dynamic stylesheet replacement invalidating filter) + pointer lowering cache parity against unfiltered restyle; full Tailwind v4 229/229 conformance gate must stay 100%.
   - Track 4: Retained paint & viewport culling tests asserting emitted `PaintScene` renders bit-identically to uncached full walk across `z-index`, `position: fixed/sticky`, `backdrop-filter`, `clip-path`, and `opacity` groups.
   - Track 5: `WgpuRenderer` pixel-for-pixel parity tests (`partial + scroll shift == full render`, 0-channel diff) across rounded clips, shadows, blur layers, scroll edges, and rapid resize.
3. **Full Workspace Gate**: `probe_krui.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `wasm32` check, `cargo test --workspace`, `cargo tree` release purity check, M3 showcase headless parity, IME scenarios).

---

## 7. Decisions Left to the Builder

- Exact internal data structures (`FxHashMap` vs `HashMap`, slab vs `Vec`) for `ShapedRunCache`, `SelectorDepIndex`, and `SlotPatchMap` (as long as no new unvetted crates are introduced without approval and `#![forbid(unsafe_code)]` holds).
- Internal module file splits to stay under KRui's 500-line file and 60-line function guardrails.
- Exact `ShiftScratch` texture size-class rounding policy (e.g., 64px or power-of-2 buckets) to avoid reallocations on small window resizes.
- Exact scroll-shift eligibility heuristic for `sticky`/`fixed` children inside a scroll container (must default to conservative full-scroll-rect redraw whenever uncertain).

---

## 8. Builder-Check Calls Made (Pending User Confirmation)

During the independent builder check, four boundary questions were settled as explicit design calls rather than leaving ambiguity for implementation planning:
1. **Explicit `*_damaged` API & `DirtyFlagOnly` Core Default (Design Call)**: `RendererBackend::render_scene` / `WindowSurfacePresenter::present_scene` remain full-frame; incremental GPU damage and `scroll_shifts` flow through new `*_damaged` methods and `FrameDamageOutput` (keeping `PaintScene::PartialEq` pure). `ViewTree::new()` keeps `DirtyFlagOnly`, while `EngineSession`, `StandardWindowHost`, and `MultiWindowApp` enable `DamageTrackingMode::BoundingRects` automatically. A `0`-damage redraw skips `composed_target` re-rendering when valid instead of triggering a full-frame clear.
2. **Wrapped Multi-Line BiDi Fallback (Design Call)**: Width-independent L1 shaping + pure arithmetic L2 line-breaking (`shape_calls == 0`) handles single-line and LTR/Korean/CJK multi-line text; multi-line wrapped BiDi (`has_rtl == true`) falls back cleanly to `cosmic-text` to preserve bit-identical UAX #9 Rule L2 visual reordering and IME caret offsets.
3. **`krui-bench --suite <core|stress|all>` Compatibility (Design Call)**: Default `krui-bench` retains the exact existing 2-card `[TinySkia]` + `[Wgpu]` output/exit contract for `probe_and_bench_gates.rs`; `--suite stress` adds the 4 `Wgpu`-only stress benchmarks (`TinySkia` skipped on 2.5k–10k nodes, `--allow-missing-wgpu` skips cleanly in GPU-less CI).
4. **`Uncapped` Mode & Legacy `120Hz` Helpers (Design Call)**: `FramePacingMode::Uncapped` uses `ControlFlow::Poll` whenever visible (even on static UIs, while hidden/minimized windows still park with `ControlFlow::Wait`) and extends to `WindowSpec` in `MultiWindowApp`; legacy `compute_idle_control_flow` / `compute_window_idle_control_flow` remain intact for compatibility alongside the new `compute_paced_idle_control_flow`.
