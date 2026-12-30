# KRui Uncapped-FPS & Incremental Performance Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate KRui's artificial 120Hz frame ceiling and CPU/GPU full-frame bottlenecks so 2,500-node sparse UIs, 10,000-row virtual lists, and 1,000×20 virtual grids achieve `p99 <= 2,000 us` (drag resize `<= 4,000 us`) with bit-exact rendering parity and `0` added `unsafe` code.

**Architecture:** Six incremental optimization tracks layered across existing crates: (1) monitor-native uncapped `FramePacingMode` + resize coalescing (`krui-renderer`, `krui-winit`), (2) split L1/L2 width-independent text shaping cache + lock-free font epoch (`krui-text`), (3) pre-Stylo `SelectorDepIndex` + epoch-scoped `ComputedValues` lowering cache (`krui-stylo-bridge`), (4) `O(1)` scene flags + viewport culling + subtree retained `DrawPrimitive` cache + `PaintSlot` fast-patch (`krui-core`), (5) safe-`wgpu` persistent `composed_target` + damage scissor + `ShiftScratch` scroll pixel blit (`krui-renderer`, `krui-winit`), and (6) 4 real-world release stress benchmark gates (`krui-bench --suite stress` + `probe_krui.ps1`).

**Tech Stack:** Rust (`1.100.1`), `wgpu 23.0.1`, `taffy 0.15`, `stylo 0.22.0`, `cosmic-text 0.12.1`, `winit 0.30.8`, `tiny-skia 0.11.4`.

**Spec:** [2026-12-01-krui-uncapped-incremental-perf-design.md](file:///c:/Users/Kim%20Bohyun/Desktop/Projects/KRui/docs/superpowers/specs/2026-12-01-krui-uncapped-incremental-perf-design.md)

## Global Constraints

- `#![forbid(unsafe_code)]` across all crates touched except `krui-stylo-bridge` (`#![deny(unsafe_code)]`, 0 `unsafe {}` blocks, max 5 existing trait `unsafe fn` signatures); zero `unwrap`/`expect`/`panic!` in production paths.
- Workspace `clippy.toml` and `[workspace.lints.clippy]` guardrails untouched; keep files `<= 500` lines (hard `560`) and functions `<= 60` lines (hard `80`).
- Existing pinned crate versions unchanged: `wgpu = "23.0.1"`, `taffy = "0.15"`, `stylo = "0.22.0"`, `cosmic-text = "0.12.1"`, `winit = "0.30.8"`; no new unvetted external crate dependencies.
- `TinySkiaRenderer`, `WgpuRenderer`, `WindowSurfacePresenter`, `krui-engine-host` (shared external `wgpu::Device`/`Queue`), and `krui-web` must all compile and pass tests; `krui-compiler` and `krui-preview` remain absent from default/release builds.
- `DisplayNative` and `LowLatency` preserve `0%` CPU when idle, hidden, or minimized; all optimizations must preserve Tailwind v4 229/229 CSS conformance, Korean/CJK IME pinning, and pixel-exact render parity.

## Review Focus

1. **Box-shadow / backdrop-filter bleed outside scissor rect**: Partial scissor rendering must expand `DamageRect`s by `box_shadow` spread/blur margin and `ceil(blur_radius * 2.5)` for `backdrop-filter` (or fall back to full-frame clear when backdrop blur spills outside damage) so no shadow clipping or blur halo artifacts occur (pinned in Task 6).
2. **`fixed` / `sticky` / Top-Layer `<dialog>` inside culled or scrolled subtrees**: Scroll viewport culling (`Task 5`) and `ShiftScratch` GPU pixel blit (`Task 6`) must never skip or smear `position: fixed`, `position: sticky`, or Top-Layer nodes inside a scrolled container (pinned in Task 5 & Task 6).
3. **Multi-line wrapped BiDi (`has_rtl == true`) & Korean IME caret offsets**: Width-independent L1 shaping + arithmetic L2 line-breaking must apply to single-line and LTR/Korean/CJK multi-line text while falling back to `cosmic-text` whenever `has_rtl` wraps across lines so UAX #9 L2 glyph order and IME `char_x_offsets` remain bit-identical (pinned in Task 3).
4. **Dynamic stylesheet replacement & `LoweringCache` ABA safety**: `add_stylesheet` / `replace_stylesheet` / `remove_stylesheet` must rebuild `SelectorDepIndex` (with conservative bypass for `:has()` / universal attributes), and `LoweringCache` keyed by `Arc::as_ptr(&cv) as usize` must clear at `restyle()` completion (pinned in Task 4).
5. **Resize storms & `FramePacingMode::Uncapped` occluded windows**: Rapid `WindowEvent::Resized` streams must coalesce to `<= 1` swapchain/relayout pass per refresh interval always applying the latest size, and `Uncapped` must park with `ControlFlow::Wait` when minimized/hidden (pinned in Task 2).

---

### Task 1: Stress Benchmark Harness (`krui-bench --suite <core|stress|all>`) & Baseline Capture

**Files:**
- Modify: `src/bin/krui-bench.rs:225-267`
- Create: `src/bin/krui_bench_helpers/stress.rs` (loaded via `#[path = "krui_bench_helpers/stress.rs"] mod stress;` so Cargo `autobins` does not treat it as a standalone binary)
- Test: `crates/integration-tests/tests/probe_and_bench_gates.rs:53-94`

**Interfaces:**
- Consumes: `krui::{EngineSession, FrameTelemetry, RenderBackendPreference, Signal, Computed, Command, ViewTree, CanvasDraw}`, existing `src/bin/krui-bench.rs` `env_u64` and `main`.
- Produces:
  - CLI flags in `krui-bench`: `--suite <core|stress|all>` (default `core`), `--baseline` (informational print-only mode ignoring stress budget failures to record pre-optimization baselines), preserving exact existing no-flag `[TinySkia]` / `[Wgpu]` output.
  - `src/bin/krui_bench_helpers/stress.rs`: `pub(crate) fn run_stress_suite(allow_missing_wgpu: bool, force_missing_wgpu: bool, baseline_only: bool) -> bool` implementing `sparse_2500_interaction`, `virtual_list_10k_scroll`, `resize_2500_drag`, and `excel_grid_1000x20` (`30` warmup frames, `200` measured frames for scroll/interaction, `32` steps for resize, using `step_frame_with_gpu_wait`).

- [ ] **Step 1: Write failing integration test for `--suite` CLI parsing & `--allow-missing-wgpu` on stress suite**

Add `a_fix_4_krui_bench_stress_suite_supports_allow_missing_wgpu` to `crates/integration-tests/tests/probe_and_bench_gates.rs` running `krui-bench --suite stress --allow-missing-wgpu` with `KRUI_BENCH_FORCE_MISSING_WGPU=1` (expects exit 0 and `[SKIPPED]` output) and without `--allow-missing-wgpu` (expects non-zero exit).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p krui-integration-tests --test probe_and_bench_gates`
Expected: FAIL because `krui-bench` ignores `--suite stress` and fails/runs core instead.

- [ ] **Step 3: Implement `--suite` / `--baseline` CLI parsing in `src/bin/krui-bench.rs` and `run_stress_suite` in `src/bin/krui_bench_helpers/stress.rs`**

Build the 4 real workloads using current KRui APIs (`2,500`-node gallery with hover/click/Korean IME preedit, `10,000`-row virtualized slice scroll list, `2,500`-node responsive flex/grid resize across 32 widths, `1,000x20` virtualized spreadsheet grid with `<canvas>` cell layer + cell edit), reporting `p50`, `p95`, `p99`, `max`, and available `relayout_passes`. Keep budget assertions enforced unless `--baseline` is passed; enforce `p99 <= 2_000` (resize `<= 4_000`) on `Wgpu` Release only.

- [ ] **Step 4: Run gate test and record baseline release measurements**

Run:
```powershell
cargo test -p krui-integration-tests --test probe_and_bench_gates
cargo run --release --bin krui-bench -- --suite stress --baseline
```
Expected: `probe_and_bench_gates` PASS; baseline command exits 0 and prints unmodified `main` `p50`/`p95`/`p99`/`max` baseline numbers for comparison in Task 7.

- [ ] **Step 5: Commit**

```powershell
git add src/bin/krui-bench.rs src/bin/krui_bench_helpers/stress.rs crates/integration-tests/tests/probe_and_bench_gates.rs
git commit -m "bench: add krui-bench --suite stress workloads and capture pre-opt baseline"
```

---

### Task 2: Uncapped `FramePacingMode`, Monitor Refresh Sync, Resize Coalescing & Caret Isolation (Track 1)

**Files:**
- Modify: `crates/style/src/profile.rs` (or `crates/renderer/src/presenter.rs`) — place `FramePacingMode` in `crates/style/src/profile.rs` (re-exported by `krui-style`, `krui-renderer`, `krui-winit`, `krui`) so both `WindowSurfacePresenter` and `WindowOptions`/`WindowSpec` use one type cleanly without cycles
- Modify: `crates/renderer/src/presenter.rs:36-96,158-198`
- Modify: `crates/winit/src/app_icon.rs:128-166`
- Modify: `crates/winit/src/multi_window.rs:47-83`
- Modify: `crates/winit/src/softbuffer_presenter.rs:141-163`
- Modify: `crates/winit/src/window_helpers.rs:14-114`
- Modify: `crates/winit/src/window_loop.rs:30-145,223-496`
- Modify: `crates/winit/src/multi_window_runner.rs:130-260`
- Modify: `crates/winit/src/embed_panel.rs:460-495`
- Modify: `crates/winit/src/session.rs:35-51`
- Modify: `crates/winit/src/lib.rs`, `src/lib.rs`
- Test: `crates/winit/tests/winit_host_unit.rs`

**Interfaces:**
- Consumes: `winit::window::Window::current_monitor`, `wgpu::PresentMode::{AutoVsync, AutoNoVsync, Mailbox, Immediate}`.
- Produces:
  - `pub enum FramePacingMode { #[default] DisplayNative, LowLatency, Uncapped }`
  - `FrameTelemetry::BUDGET_144FPS_US = 6_944`, `FrameTelemetry::BUDGET_240FPS_US = 4_167`, `FrameTelemetry::meets_budget_us(budget_us: u64) -> bool`
  - `WindowOptions::pacing_mode: FramePacingMode` + `WindowOptions::with_pacing_mode(self, mode: FramePacingMode) -> Self`
  - `WindowSpec::pacing_mode: FramePacingMode` + `WindowSpec::with_pacing_mode(self, mode: FramePacingMode) -> Self`
  - `WindowSurfacePresenter::try_new_with_pacing(..., pacing: FramePacingMode) -> Option<Self>` and `WindowSurfacePresenter::set_pacing_mode(&mut self, pacing: FramePacingMode)`
  - `pub fn compute_paced_idle_control_flow(is_visible_active: bool, has_active_animations: bool, should_blink_caret: bool, has_preview_watcher: bool, pacing: FramePacingMode, monitor_interval: Duration, now: Instant) -> ControlFlow`
  - `pub fn monitor_refresh_interval(monitor_millihertz: Option<u32>) -> Duration`
  - Legacy `FRAME_PACE_120HZ`, `compute_idle_control_flow`, and `compute_window_idle_control_flow` preserved intact for backward compatibility.

- [ ] **Step 1: Write failing unit tests for uncapped pacing, `Uncapped` occluded park, resize coalescing state, and dynamic monitor intervals**

In `crates/winit/tests/winit_host_unit.rs`, add tests:
- `monitor_refresh_interval_supports_144_240_360_540hz_without_120hz_cap`: asserts `144_000 mHz -> 6_944 us`, `240_000 -> 4_167 us`, `360_000 -> 2_778 us`, `540_000 -> 1_852 us`, `None -> 16_667 us` (60Hz fallback).
- `compute_paced_idle_control_flow_respects_display_native_low_latency_and_uncapped`: asserts `DisplayNative` parks on static (`Wait`) and uses `monitor_interval` when animating (`6_944 us`); `LowLatency` parks on static (`Wait`) and polls/immediate redraws only while dirty/animating; `Uncapped` returns `ControlFlow::Poll` when visible (even static) and `ControlFlow::Wait` when `!is_visible_active` (hidden/minimized).
- `present_mode_selection_matches_frame_pacing_mode`: asserts `DisplayNative -> AutoVsync`, `LowLatency -> Mailbox (fallback AutoVsync)`, `Uncapped -> Immediate (fallback Mailbox -> AutoNoVsync -> AutoVsync)`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p krui-winit --test winit_host_unit`
Expected: FAIL with missing `FramePacingMode`, `compute_paced_idle_control_flow`, and `monitor_refresh_interval`.

- [ ] **Step 3: Implement `FramePacingMode`, presenter `PresentMode` selection, event-loop monitor pacing, `dt` clamp update, and `pending_resize` coalescing**

1. Add `FramePacingMode` to `crates/style/src/profile.rs` (re-exported via `krui-style`, `krui-renderer`, `krui-winit`, `krui`).
2. Update `crates/renderer/src/presenter.rs` to accept `FramePacingMode` (`select_present_mode(caps, pacing)`).
3. Add `BUDGET_144FPS_US`, `BUDGET_240FPS_US`, `meets_budget_us` to `FrameTelemetry` (`crates/winit/src/session.rs`), `pacing_mode` to `WindowOptions` & `WindowSpec`, and `DesktopWindowPresenter::try_create_with_pacing`.
4. Replace `FRAME_PACE_120HZ` in `window_loop.rs`, `multi_window_runner.rs`, and `embed_panel.rs` with `monitor_refresh_interval(...)` + `compute_paced_idle_control_flow(...)`; lower `dt` minimum clamp from `1.0 / 240.0` to `1.0 / 2000.0` so 360–540Hz+ animations advance smoothly.
5. Coalesce `WindowEvent::Resized(new_size)` into `pending_resize: Option<(u32, u32)>`, flushing swapchain/session resize at most once per `monitor_interval` (or on `RedrawRequested`) while always applying the final size.
6. Ensure `caret_visible` 500ms toggles do not trigger `has_active_animations` and respect `CARET_BLINK_IDLE_TIMEOUT`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p krui-winit -p krui-renderer -p krui-style`
Expected: PASS (including all existing `120Hz` legacy helper tests in `m0_integration_and_budget` and `winit_host_unit`).

- [ ] **Step 5: Commit**

```powershell
git add crates/style crates/renderer crates/winit src/lib.rs
git commit -m "feat(winit,renderer): add uncapped FramePacingMode, monitor-native pacing, and resize coalescing"
```

---

### Task 3: Width-Independent L1/L2 Text Shaping Cache & `AtomicU64` Font Epoch (Track 2)

**Files:**
- Modify: `crates/text/src/cache.rs:12-242`
- Modify: `crates/text/src/font_stacks.rs`
- Modify: `crates/text/src/lib.rs:65-320`
- Create: `crates/text/src/shaping_cache.rs`
- Create: `crates/text/src/arithmetic_wrap.rs`
- Test: `crates/text/tests/text_cache_equivalence.rs`

**Interfaces:**
- Consumes: `FontContext`, `TextStyle`, `ShapedTextLayout`, `sanitize_untrusted_text`, `text_wrap_ellipsis::normalize_white_space`, `unicode_bidi`.
- Produces:
  - `pub const DEFAULT_TEXT_CACHE_CAPACITY: usize = 4_096;` (replacing `256` in `TextEngine::new`)
  - `pub fn TextEngine::with_cache_capacity(capacity: usize) -> Self`
  - `pub struct TextPerfCounters { pub shape_calls: u64, pub wrap_calls: u64, pub l1_hits: u64, pub l2_hits: u64 }`
  - `TextEngine::perf_counters(&self) -> TextPerfCounters`, `TextEngine::reset_perf_counters(&mut self)`
  - Process-global `FONT_FACE_EPOCH: AtomicU64` incremented inside `register_font_faces` so cache checks require zero mutex locks when hitting L1/L2.
  - L1 `ShapingKey` (normalized text + `white_space_norm_flavor`, font props, scale, `font_face_epoch`; **no** `max_width_q`, **no** `text_align`) -> `CachedShapedParagraph { runs, grapheme_advances, break_offsets, has_rtl, intrinsic_size, ellipsis_advance }`.
  - L2 `WrapKey` (`shaping_key_hash`, `max_width_q`, `text_align`, `word_break`, `overflow_wrap`, `text_overflow_ellipsis`, `line_clamp`) -> `ShapedTextLayout`.

- [ ] **Step 1: Write failing equivalence & zero-reshape tests in `crates/text/tests/text_cache_equivalence.rs`**

Assert:
1. Width resize sweep across `12` widths (`400px -> 160px -> 320px`) for 600 distinct Korean/CJK/Latin paragraphs produces **`shape_calls == 0`** after initial warm pass (exceeding old 256-entry limit without thrashing).
2. `ShapedTextLayout` dimensions, line count, glyph offsets, and IME `compute_ime_visuals` / caret rects from arithmetic L2 wrap match uncached `cosmic-text` layout within `0.5px` across single-line, multi-line Korean/Latin, `ellipsis`, `NoWrap`, and `Center`/`Right` alignments.
3. Wrapped multi-line RTL/BiDi (`"Hello שלום world مرحبا"`, `has_rtl == true`, `max_width = Some(80.0)`) falls back to `cosmic-text` and produces bit-identical `ShapedTextLayout` & caret positions.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p krui-text --test text_cache_equivalence`
Expected: FAIL because `with_cache_capacity`, `perf_counters`, and `ShapedRunCache` do not exist yet.

- [ ] **Step 3: Implement L1/L2 split caches, `AtomicU64` epoch, and LTR/CJK arithmetic wrapping**

1. Move `LruEntry`/`BoundedLruCache` into `shaping_cache.rs` with O(1) or true bounded capacity (`DEFAULT_TEXT_CACHE_CAPACITY = 4_096`), avoiding linear scan evictions via `VecDeque` + generation counter or linked/clock eviction.
2. Check L2 (`WrappedLayoutCache`) first before acquiring `SHARED_FONT_CONTEXT`; read `FONT_FACE_EPOCH.load(Ordering::Acquire)` with zero lock.
3. On L2 miss and L1 hit: if `!l1.has_rtl` (or single-line / `NoWrap` without truncation), build `ShapedTextLayout` purely arithmetically in `arithmetic_wrap.rs` (`wrap_calls += 1`, `shape_calls += 0`); if `l1.has_rtl && needs_wrap`, delegate to `build_shaped_layout` with `cosmic-text` (`shape_calls += 1`).
4. Ensure `measure_styled_text` and `shape_styled_text` share the same L1/L2 pipeline (`measure_styled_text` checks L1 intrinsic bounds directly when `max_width.is_none()` or fits on one line).

- [ ] **Step 4: Run all `krui-text` and IME tests**

Run: `cargo test -p krui-text -p krui-integration-tests --test ime_scenarios --test ime_line_box_and_selection_css --test typography_metrics_and_ime_alignment`
Expected: PASS (`shape_calls == 0` on 600-paragraph LTR/CJK width sweep; BiDi/IME geometry bit-exact).

- [ ] **Step 5: Commit**

```powershell
git add crates/text
git commit -m "perf(text): add 4096-entry L1/L2 width-independent shaping cache and lock-free font epoch"
```

---

### Task 4: Stylo `SelectorDepIndex` Pre-Filter & Epoch-Scoped `ComputedValues` Lowering Cache (Track 3)

**Files:**
- Create: `crates/stylo-bridge/src/selector_filter.rs`
- Create: `crates/stylo-bridge/src/lowering_cache.rs`
- Modify: `crates/stylo-bridge/src/dom_mutations.rs`
- Modify: `crates/stylo-bridge/src/engine.rs`
- Modify: `crates/stylo-bridge/src/lib.rs`
- Test: `crates/stylo-bridge/tests/selector_filter_and_lowering_cache.rs`

**Interfaces:**
- Consumes: `StyloStyleEngine` (`sheets`, `stylist`, `dom`, `snapshots`), `Arc<ComputedValues>`, `StyloDomMutation`.
- Produces:
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub struct StyloPerfCounters { pub restyle_skipped_by_filter: u64, pub lowering_cache_hits: u64, pub lowering_cache_misses: u64 }`
  - `StyloStyleEngine::perf_counters(&self) -> StyloPerfCounters`, `reset_perf_counters(&mut self)`
  - `SelectorDepIndex` rebuilt across UA + Author sheets whenever `add_stylesheet` / `replace_stylesheet` / `remove_stylesheet` / `set_unstyled` runs, filtering unreferenced `SetClasses`, `SetSingleAttribute`, `SetAttributes`, and `SetState` mutations before taking Stylo snapshots (unless conservative bypass flags are set due to `:has()`, `*`, or unanalyzable attribute selectors).
  - `LoweringCache` inside `restyle()` / node extraction keyed by `Arc::as_ptr(&cv) as usize` (zero `unsafe`), cleared at `finalize_restyle_flags()` (or epoch bumped on any restyle/sheet change).

- [ ] **Step 1: Write failing tests in `crates/stylo-bridge/tests/selector_filter_and_lowering_cache.rs`**

Assert:
1. Toggling an unreferenced class (`"active-row"` when stylesheet only styles `.btn` and `.btn:hover`) updates DOM classes without dirtying Stylo (`restyle().nodes.is_empty()` and `restyle_skipped_by_filter >= 1`), while calling `add_stylesheet(".active-row { color: red; }")` immediately stops filtering `"active-row"` and restyles it.
2. Toggling `:active` (`DomElementState::ACTIVE`) when only `:hover` exists in sheets skips restyle; toggling `:hover` runs restyle.
3. Sheets containing `:has(...)` or `[data-custom]` trigger conservative inclusion so those selectors never get skipped.
4. Restyling 500 identical `.row` siblings records `lowering_cache_hits >= 490` during lowering while producing identical `PaintStyle`/`TextStyle`/`BoxMeta` to uncached lowering, and modifying a rule clears the cache with zero stale ABA pointer hits.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p krui-stylo-bridge --test selector_filter_and_lowering_cache`
Expected: FAIL with missing `perf_counters`, `SelectorDepIndex`, and `LoweringCache`.

- [ ] **Step 3: Implement `SelectorDepIndex` and epoch-scoped `LoweringCache` (`0` new `unsafe` code)**

1. Walk Stylo `CssRule::Style` selectors (recursively handling `@media` / `@layer` / `@supports` / `@scope`) using safe `selectors::parser::Component` inspection in `selector_filter.rs`. Set `conservative_has` / `conservative_attr` if `:has(...)` or universal `[attr]` patterns appear, and rebuild cleanly on every sheet mutation.
2. In `apply_mutation`, compare old vs new classes/attrs/state bits against `SelectorDepIndex`: if **only** unreferenced tokens/bits changed, update the DOM slot directly without calling `snapshot` or `mark_dirty`, incrementing `restyle_skipped_by_filter`.
3. In `lowering_cache.rs`, cache `(PaintStyle, TextStyle, BoxMeta)` by `Arc::as_ptr(&cv) as usize` during a restyle/sync pass (`lowering_epoch` cleared on `restyle` / `replace_stylesheet` / `remove_stylesheet`). Verify `#![deny(unsafe_code)]` holds with `0` `unsafe {}` blocks.

- [ ] **Step 4: Run Stylo bridge + Tailwind v4 conformance gates**

Run:
```powershell
cargo test -p krui-stylo-bridge
cargo test -p krui-integration-tests --test real_css_conformance --test css_cascade_and_selector_vm
```
Expected: PASS (`229/229` Tailwind v4 conformance intact).

- [ ] **Step 5: Commit**

```powershell
git add crates/stylo-bridge
git commit -m "perf(stylo-bridge): add SelectorDepIndex pre-filter and epoch-scoped ComputedValues lowering cache"
```

---

### Task 5: `O(1)` Stacking Counters, Viewport Culling, Subtree Retained `DrawPrimitive` Cache, `FrameDamageOutput` & `PaintSlot` Fast-Patch (Track 4)

**Files:**
- Modify: `crates/style/src/profile.rs` (or `crates/core/src/scene.rs` — put `ScrollShiftHint` in `crates/core/src/scene.rs`, re-exported at `krui_core::ScrollShiftHint`)
- Modify: `crates/core/src/scene.rs`
- Modify: `crates/core/src/view_tree/mod.rs`
- Modify: `crates/core/src/view_tree/dom/node.rs` (add `live_dialog_count`/`live_neg_z_count` updates, `subtree_visual_bounds`, `has_fixed_or_top_layer_descendant`, `paint_cache_dirty` upward invalidation)
- Create: `crates/core/src/view_tree/paint_scene/retained_cache.rs`
- Create: `crates/core/src/view_tree/paint_scene/slot_patch.rs`
- Modify: `crates/core/src/view_tree/paint_scene/stacking.rs`
- Modify: `crates/core/src/view_tree/paint_scene/paint.rs`
- Modify: `crates/core/src/view_tree/paint_scene/damage_tracker.rs`
- Test: `crates/integration-tests/tests/retained_paint_and_culling.rs`

**Interfaces:**
- Consumes: `ViewTreeInner`, `DamageTracker`, `PaintScene`, `DrawPrimitive`, `LayoutRect`, `DamageRect`, `TextEngine::perf_counters()`, `StyloStyleEngine::perf_counters()`.
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)] pub struct ScrollShiftHint { pub clip_rect: DamageRect, pub dx_px: i32, pub dy_px: i32 }` (re-exported by `krui_core` and `krui`, kept outside `PaintScene::PartialEq` via `FrameDamageOutput`)
  - `#[derive(Clone, Debug, Default, PartialEq, Eq)] pub struct FrameDamageOutput { pub did_relayout: bool, pub dirty_rects: Vec<DamageRect>, pub scroll_shifts: Vec<ScrollShiftHint>, pub culled_subtrees: usize }`
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub struct SceneBuildPerfStats { pub cached_subtree_replays: u64, pub slot_fast_patches: u64, pub culled_subtrees: u64, pub text_shape_calls: u64, pub restyle_skipped_by_filter: u64, pub lowering_cache_hits: u64 }`
  - `ViewTree::build_paint_scene_with_damage_into(&mut self, viewport_w: u32, viewport_h: u32, scene: &mut PaintScene) -> FrameDamageOutput` (preserving existing `build_paint_scene` and `build_paint_scene_into` signatures)
  - `ViewTree::perf_scene_stats(&self) -> SceneBuildPerfStats` and `ViewTree::reset_perf_scene_stats(&mut self)`
  - Maintained `live_dialog_count: u32`, `live_neg_z_count: u32`, `RetainedPaintCache` per stacking/scroll node, and `SlotPatchMap` for Tier-1 `PaintSlot` (`transform`, `opacity`, `background_color`) zero-walk patching.

- [ ] **Step 1: Write failing tests in `crates/integration-tests/tests/retained_paint_and_culling.rs`**

Assert:
1. Off-viewport subtrees inside a `overflow: scroll` container are culled (`culled_subtrees > 0`), EXCEPT when the off-viewport subtree contains a `position: fixed` or Top-Layer `<dialog>` descendant (must still render!).
2. Updating `scroll_y` by integer pixels on a scroll container without DOM/layout changes emits `scroll_shifts` (`dy_px != 0`, `did_relayout == false`) and replays unchanged retained child subtrees (`cached_subtree_replays > 0`).
3. Updating a Tier-1 `PaintSlot` (`transform` / `opacity` / `background_color`) triggers `slot_fast_patches >= 1`, produces bit-identical `PaintScene.primitives` to a fresh uncached build, and emits localized `DamageRect`s covering old+new bounds.
4. Negative `z-index` and `<dialog>` counters update accurately on dynamic mount/unmount (`live_dialog_count`, `live_neg_z_count`) without `O(N)` slab scan.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p krui-integration-tests --test retained_paint_and_culling`
Expected: FAIL with missing `FrameDamageOutput`, `build_paint_scene_with_damage_into`, and `perf_scene_stats`.

- [ ] **Step 3: Implement `O(1)` flags, culling, `RetainedPaintCache`, `ScrollShiftHint` emission, and `SlotPatchMap`**

1. Maintain `live_dialog_count` and `live_neg_z_count` in `ViewTreeInner` on node alloc/dispose/tag/style sync; remove `for n in &inner.nodes` in `scan_scene_fast_flags`.
2. Compute `subtree_visual_bounds` and `has_fixed_or_top_layer_descendant` during `update_world_rects_recursive`; cull disjoint clipping subtrees against active `cull_rect` in `stacking.rs`.
3. Add `RetainedPaintCache` on stacking-context / scroll-container nodes (`retained_cache.rs`), invalidating upward to nearest caching ancestor on paint/layout changes and offsetting replayed primitives cleanly by delta `(dx, dy)`.
4. Track single-scroll-container integer deltas into `FrameDamageOutput::scroll_shifts` when no content/layout changed; clear `scroll_shifts` conservatively if multiple containers scrolled or sticky/fixed children overlap.
5. Maintain `SlotPatchMap` + `tier1_only_dirty_nodes` (`slot_patch.rs`): when only `PaintSlot` (`transform`/`opacity`/`background_color`) dirtied with no DOM/layout/text changes and previous `PaintScene` matches viewport/scale, patch in place and emit union(old_rect, new_rect) `DamageRect`s (invalidating `SlotPatchMap` immediately on any layout/DOM/structural mutation).

- [ ] **Step 4: Run retained paint + existing stacking/clip/M3 tests**

Run: `cargo test -p krui-core -p krui-integration-tests --test retained_paint_and_culling --test wave2_stacking_toplayer_and_clips --test css_rounded_clip_ripple`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/core crates/integration-tests/tests/retained_paint_and_culling.rs
git commit -m "perf(core): add O(1) stacking flags, viewport culling, retained subtree cache, and PaintSlot fast-patch"
```

---

### Task 6: Safe-`wgpu` Persistent Composed Target, Damage Scissor, `ShiftScratch` Scroll Blit & `*_damaged` Wiring (Track 5)

**Files:**
- Modify: `crates/renderer/src/gpu_context.rs:260-272`
- Modify: `crates/renderer/src/lib.rs:272-424`
- Create: `crates/renderer/src/wgpu_damage.rs`
- Create: `crates/renderer/src/wgpu_scroll_shift.rs`
- Modify: `crates/renderer/src/wgpu_backend.rs`
- Modify: `crates/renderer/src/presenter.rs`
- Modify: `crates/renderer/src/wgpu_compositor.rs`
- Modify: `crates/renderer/src/wgpu_compositor_exec.rs`
- Modify: `crates/winit/src/session.rs:65-263`
- Modify: `crates/winit/src/softbuffer_presenter.rs:141-177`
- Modify: `crates/winit/src/window_loop.rs:98-185,223-240`
- Modify: `crates/winit/src/multi_window_runner.rs:90-195`
- Test: `crates/renderer/tests/wgpu_damage_parity.rs`

**Interfaces:**
- Consumes: `DamageRect`, `ScrollShiftHint`, `FrameDamageOutput`, `ViewTree::build_paint_scene_with_damage_into`.
- Produces:
  - `GpuContext` using `wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (8 << 20)..(256 << 20) }`
  - `RendererBackend::render_scene_damaged(&mut self, scene: &PaintScene, dirty: &[DamageRect], scroll_shifts: &[ScrollShiftHint]) -> FrameRenderStats` (default delegates to `render_scene`, implemented on `TinySkiaRenderer` & `WgpuRenderer`, forwarded by `AdaptiveRenderer::render_scene_damaged`)
  - `WindowSurfacePresenter::present_scene_damaged(&mut self, scene: &PaintScene, dirty: &[DamageRect], scroll_shifts: &[ScrollShiftHint]) -> Option<FrameRenderStats>`
  - `DesktopWindowPresenter::present_scene_damaged(...)`
  - `EngineSession::new*`, `StandardWindowHost`, and `MultiWindowApp` enable `DamageTrackingMode::BoundingRects { split_area_ratio_x10: 15, max_rects_per_commit: 32 }` and route frames through `build_paint_scene_with_damage_into` + `render_scene_damaged` / `present_scene_damaged`.
  - Optional parity debug check `KRUI_VERIFY_DAMAGE_PARITY=1` + public test helper on `WgpuRenderer`.

- [ ] **Step 1: Write failing pixel-parity tests in `crates/renderer/tests/wgpu_damage_parity.rs`**

On `WgpuRenderer` (skipping cleanly only if no GPU adapter is available on machine, matching existing `phase4_sdf_and_effects.rs` pattern):
1. Render initial scene, then mutate (a) box-shadowed button background (`spread`/`blur`), (b) `backdrop-filter: blur(12px)` popup overlay, and (c) integer `scroll_shifts` translation (`dy_px = -24`) with uncovered bottom strip damage. Assert `render_scene_damaged` framebuffer is **bit-identical** (`max_channel_diff == 0`) to a fresh full-frame `render_scene`.
2. Call `render_scene_damaged(&scene, &[], &[])` after initial frame and assert `draw_primitives_submitted == 0` and framebuffer pixels stay preserved (no accidental clear!).
3. Assert high coverage (`>= 65%`), `clear_color` change, and viewport resize cleanly fall back to full render with `max_channel_diff == 0`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p krui-renderer --test wgpu_damage_parity`
Expected: FAIL with missing `render_scene_damaged` on `WgpuRenderer` / `AdaptiveRenderer`.

- [ ] **Step 3: Implement `MemoryHints::Manual`, persistent `composed_target`, `wgpu_damage.rs`, `wgpu_scroll_shift.rs`, and `krui-winit` opt-in wiring**

1. In `gpu_context.rs`, switch `memory_hints` to `wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (8 << 20)..(256 << 20) }`.
2. Implement `wgpu_scroll_shift.rs` (`ShiftScratch` with power-of-2 / 64px size-class rounding and two `copy_texture_to_texture` calls strictly in safe `wgpu 23`) and `wgpu_damage.rs` (Case A no-op skip, Case B full `LoadOp::Clear`, Case C damage scissor with `box_shadow` margin + `ceil(blur_radius * 2.5)` `backdrop_filter` expansion, preserving `PushLayer`/`PopLayer` nesting).
3. Maintain persistent `composed_target` in both `WgpuRenderer` (`render_scene_damaged`) and `WindowSurfacePresenter` (`present_scene_damaged`), presenting `composed_target` via `copy_texture_to_texture` (when format & `COPY_DST` match) or fullscreen blit pass. Keep `render_scene` / `present_scene` full-frame, and leave `krui-engine-host` untouched (`DirtyFlagOnly`).
4. Wire `EngineSession::new*`, `StandardWindowHost`, and `MultiWindowApp` to opt into `DamageTrackingMode::BoundingRects { split_area_ratio_x10: 15, max_rects_per_commit: 32 }` and call `build_paint_scene_with_damage_into` + `*_damaged`.

- [ ] **Step 4: Run renderer parity + workspace tests**

Run: `cargo test -p krui-renderer -p krui-winit -p krui-engine-host`
Expected: PASS (`0`-channel pixel diff across all parity scenarios; `krui-engine-host` unaffected).

- [ ] **Step 5: Commit**

```powershell
git add crates/renderer crates/winit
git commit -m "perf(renderer,winit): add safe-wgpu persistent target, damage scissor, scroll pixel shift, and manual VRAM hints"
```

---

### Task 7: Strict 144Hz+ Release Stress Gate Enforcement & Full `probe_krui.ps1` Verification (Track 6-B)

**Files:**
- Modify: `src/bin/krui_bench_helpers/stress.rs`
- Modify: `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1:158-194`
- Modify: `crates/integration-tests/tests/probe_and_bench_gates.rs`

**Interfaces:**
- Consumes: `ViewTree::perf_scene_stats()`, `ViewTree::reset_perf_scene_stats()`, `EngineSession::step_frame_with_gpu_wait`.
- Produces: Strict Release `Wgpu` enforcement in `krui-bench --suite stress` (`sparse_2500_interaction p99 <= 2_000 us`, `virtual_list_10k_scroll p99 <= 2_000 us`, `resize_2500_drag p99 <= 4_000 us` with `text_shape_calls == 0`, `excel_grid_1000x20 p99 <= 2_000 us`) + `probe_krui.ps1` step enforcing both `krui-bench` (core) and `krui-bench --suite stress`.

- [ ] **Step 1: Write failing invariant checks in `src/bin/krui_bench_helpers/stress.rs` and `probe_and_bench_gates.rs`**

Wire strict structural assertions via `session.tree.perf_scene_stats()` (`relayouts == 0`, `text_shape_calls == 0` during resize, `restyles == 0` during sub-row pixel shift, `culled_subtrees > 0` / `damage_coverage < 10%`) and `p99` Release `Wgpu` budgets (`<= 2,000 us` / `<= 4,000 us`) into `src/bin/krui_bench_helpers/stress.rs`, plus slow-injection failure verification in `probe_and_bench_gates.rs`.

- [ ] **Step 2: Verify `krui-bench --suite stress` passes all 4 budgets on hardware Release build**

Run: `cargo run --release --bin krui-bench -- --suite all`
Expected: PASS — compare final `p50`/`p95`/`p99`/`max` against Task 1 baseline and record exact numbers.

- [ ] **Step 3: Wire `krui-bench --suite stress` into `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1` and run full Harness2 probe**

Run: `pwsh -NoProfile -ExecutionPolicy Bypass -File .agents/skills/krui-harness2-loop/scripts/probe_krui.ps1`
Expected: PASS across `fmt`, `clippy` (default, preview, `web-dom`, `wasm32`), `cargo tree` release purity, `krui-bench` core + stress, `krui-showcase --headless`, and `cargo test --workspace` + `krui-web`.

- [ ] **Step 4: Commit**

```powershell
git add src/bin/krui_bench_helpers/stress.rs .agents/skills/krui-harness2-loop/scripts/probe_krui.ps1 crates/integration-tests/tests/probe_and_bench_gates.rs
git commit -m "test(bench,probe): enforce 144hz+ stress budgets and structural invariants in probe_krui"
```
