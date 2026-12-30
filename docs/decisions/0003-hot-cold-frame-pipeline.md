# ADR-0003 v2: Hot/Cold Split Frame Pipeline (Retained Default, Zero-Jank First)

- **Status:** Accepted (supersedes ADR-0003 v1; unfreezes specific ADR-0002 contracts listed below)
- **Date:** 2026-12-30
- **Baseline:** `main` @ `ecee2a6` (post-`S0-Clean` raw `wasm-release`: `1,141,607 B`)

## Context

Frame smoothness fails because of **sudden cold work injected inside a frame**, not average frame throughput. Pre-edit audits against `ecee2a6` confirmed 15 concrete hot/cold leaks and performance traps:

- **H1:** Deferred font file loads (`try_load_deferred_family` in `crates/text/src/font_stacks.rs`) and first-frame `OnceLock` scans (`SHARED_FONT_CONTEXT`) execute during layout/shaping inside fontdb, invisible to Sans-IO gates.
- **H2:** Synchronous image decode (`set_node_image_file`, `set_node_image_bytes`) and 3 synchronous `data:image/svg+xml` paths execute on the UI thread.
- **H3:** Shader/pipeline creation (`GpuContext::effects_shader`/`blur`, `FormatPipelines`, hidden `Rgba8Unorm` second compile) runs lazily on first use.
- **H4:** Blur chain and `LayerTargetPool` allocations occur on first use and on every resize drag.
- **H5 / H10:** Glyph rasterization runs unbounded during render; deferred shaping mode still executes full Swash rasterization then discards pixels, and render locks global `SHARED_FONT_CONTEXT` Mutex to re-rasterize.
- **H6:** `HostedApp::frame(&mut self, now) -> Frame<'_>` borrows UI-thread state, blocking ownership transfer to separate compose threads (`android-ffi`, `kms`).
- **H7:** `frame_pacing.rs` falls back to 60Hz when refresh rate is unknown.
- **H8 / H9:** Tier-1 transitions advance inside `krui-core`; `CoreApp::frame` clears `back.primitives` via `PaintScenePool::acquire_back`, so `incremental_state.rs` `same_sig` (`len` compare) is always `false`, disabling No-Op skip, `slot_patch`, and `ScrollShiftHint` in production.
- **H11:** 5-second idle `trim_idle_resources` / `trim_idle_memory` wipe 100% of GPU targets, buffers, and text/paint caches.
- **H12 / H13:** Missing `next_animation_wake_ms()` in `compute_next_frame`; `android-ffi` ignores `frame.damage`; `MultiWindowRunner` lacks pointer/wheel coalescing.
- **H14 / H15:** Dead 120Hz/120fps constants and unused legacy APIs (~5,000+ LOC) polluted architecture, docs, and `krui-web` (`krui-signals`/`krui-ui-reactive` leaked into `wasm32`).

## Decision

We adopt a three-rule architecture:

1. **Hot-path budget:** Per-frame work is O(dirty), 0 allocations, 0 I/O, 0 pipeline compiles, and glyph rasterization is bounded (`256` glyphs/frame default).
2. **Type-enforced `ColdLane`:** Heavy work runs exclusively outside frames (startup `prewarm`, async `TaskSpawner` workers, post-present small budget + idle full budget). Hot shaping APIs accept `FontLoadPolicy::NoLoad`; loading requires a `&ColdPermit` constructed solely inside `run_cold`/prewarm paths.
3. **Commit / Compose separation:** UI turns swap ownership of a `FrameCommit` buffer in O(1). Closed-form Tier-1 animations (`transform`, `opacity`, scroll inertia) advance inside `Compositor::compose` so animation frames run `ui_turns = 0` and `layout_visits = 0`.

### ADR-0002 Unfreeze Contract Changes (8 Items)

1. Replace `HostedApp::frame(now) -> Frame<'_>` with `commit(now, &mut FrameCommit)`, plus default-impl `run_cold(ColdBudget) -> ColdOutcome` and `note_presented(Timestamp)` across both impls (`CoreApp`, `NativeApp`) and all 4 shells (`winit`, `kms`, `android-ffi`, `engine-host`). Zero compatibility shim.
2. Rename `NextFrame::Immediate` to `NextFrame::Active` (retaining `WakeAt` wired to `next_animation_wake_ms()`).
3. Move all of `crates/style/src/profile.rs` to `crates/ui-types/src/profile.rs` (zero re-exports in `krui-style`); switch `FramePacingMode::default()` from `LowLatency` to `DisplayNative` (preserving Windows Vulkan `Mailbox` mapping).
4. Update `architecture_dependency_gate.rs` and `wasm_footprint_gate.rs`: exclude proc-macro edges from transitive checks, add `charts`/`bevy -> ui`, sever `krui-web` from `krui-signals` & `krui-ui-reactive`, and add `krui-signals` & `krui-ui-reactive` to `WASM_FORBIDDEN_CRATES` (done in `S0-Clean`).
5. Add default-impl `bind_canvas`, `bind_external_texture`, `instantiate_static`, and `insert_before` target-move methods to `RetainedTreeBridge`.
6. Change `DeferredGlyphSource::resolve_glyph` return type from `Option<DecodedGlyphBitmap>` to `GlyphResolve::{Ready, Pending, Missing}`.
7. Compress `DrawPrimitive` from `312 B` to `<= 96 B` via `PaintScene`-owned side tables (`box_effects`, `layer_extras`) and remove duplicate `clip_radius`/`border_radius` fields.
8. Remove duplicate `HostInputEvent::{PointerDown, PointerUp, Backspace, KeySpace}` and `S0-Clean` dead APIs (done in `S0-Clean`).

### Core Invariants (`I1`–`I15`)

| # | Invariant |
|---|---|
| **I1** | `GlyphResolve::{Ready, Pending, Missing}`; `Pending` sets `ComposeOutcome.pending_glyphs = true` and retains run bounds in the compositor damage accumulator until filled. |
| **I2** | Closed-form `evaluate_anim(spec, at)` (shared with `krui-signals::spring`, zero state integration). Shells pass `note_presented(t)` before input so hit-test, scroll stop, IME cursor area, and a11y bounds match presented pixels bit-for-bit. |
| **I3** | `FrameCommit.scene` is always a complete snapshot; partial damage and `ScrollShiftHint` render onto a single persistent target (`composed_target`, `offscreen_target`, `pixmap`) or track buffer age (`SoftbufferPresenter`). |
| **I4** | `ColdQueue` (Sans-IO): dedup `Queued`+`InFlight`, priority `Visible > Offscreen > Prefetch`, capacity cap `256` evicting lowest-priority/oldest, `NodeId.generation` discard guard, idempotent re-request, reuse `image_load.rs` `AtomicBool` cancel (fonts never cancelled). |
| **I5** | Native and Web consume identical `CanvasCommand` streams (`RedrawToken` = compose-only / single rAF canvas redraw). `turn_diff_visits` tracks O(changed) reconciliation. |
| **I6** | Anti-starvation: execute a small cold budget (`font: 1, glyph: 32, decode: 1`) after every present even when never Idle; execute full budget when Idle. |
| **I7** | Device/surface loss sets `ComposeOutcome.needs_prewarm = true`; cold lane re-prewarms while holding the last frame. |
| **I8** | Normalized events/forms (`E1`–`E7`): shared `krui_ui_types::normalize_keydown_key`, compile-error duplicate `@event`, checkbox `"true"`/`"false"`, range `on_change` on commit, symmetric `@reset`, `tabindex`, HTML5 `Escape`. |
| **I9** | Lossless IME & controlled inputs (`E8`–`E9`): preserve `pending_blur_commit`/`ime_target` on Native `same_text`; Web `is_composing` across all inputs, single `@input`, Safari `Enter` guard, caret preservation, cache invalidation on rejected edits. |
| **I10** | Turn atomicity & zombie guard (`E10`, `W2`): Web discrete-event microtask turn flush, synchronous listener `Cell<bool>` tombstone on unmount before flush, LIS keyed-list minimal moves preserving focus/IME. |
| **I11** | `BatchedDomBackend` drops all `RefCell` borrows via `std::mem::take` before invoking JS (`W1`, `W6`); single unified rAF pump (`event/UI turn -> DOM flush -> RedrawToken/Canvas`). |
| **I12** | Single live-transform source of truth for hit-testing on Native (`CompositorAnims`) and Web (CSS/WAAPI); active transform tracks bypass culling; exit animations use `pointer-events: none`. |
| **I13** | Cold-safe generational idle trim preserves prewarmed pipelines, `composed_target`, and active viewport caches. |
| **I14** | Single glyph rasterization (remove throwaway raster in shaping) and contention-free resolution. |
| **I15** | Time- and multi-Hz-invariant verification (`60/144/240Hz` + variable `dt`); zero hardcoded 120Hz/120fps assumptions. |

### Rejected Alternatives

- **Shared `PreparedFrame`:** Forces lock/copy complexity between UI and Compose threads without eliminating H1–H5.
- **3-state `NextFrame` / separate `LayerDirtyToken`:** Unnecessary contract bloat over `NextFrame::{Idle, Active, WakeAt}` + `ComposeOutcome`.
- **Web signal patching / reviving `krui-signals` in `krui-web`:** Violates dual-bridge separation and bloats `.wasm`.
- **Immediate render-thread compose (Phase B):** Deferred until `S2` counters prove UI turns exceed frame budget; Phase A keeps the `Send` `FrameCommit` contract ready.
- **Layout time-slicing (React concurrent style):** Risks torn layout state; moving cold work (H1–H5, H10–H14) out of layout solves root causes cleanly.

### 4-Tier Extreme Rendering Roadmap

- **CPU Scene / Damage / Culling (`C1`–`C4`, `S6`):** Side-table `StyledBox` & `PushLayer` (`DrawPrimitive <= 96 B`), R1 match compression (`renderer <= 3`, `core <= 2`), `RetainedPaintCache` scroll/DirtyFlagOnly fixes, word-hash `DamageTracker`, 6 culling gap fixes.
- **GPU / WGSL / WGPU (`G1`–`G7`, `S7`):** Wave 1 (`G1`–`G6`): `@interpolate(flat)` + vertex hoisting + `vs_lean` tight padding/clip, `Lean->Sdf` fallback fix, bounds-sized `LayerTargetPool` & scissored blur, single RenderPass multi-damage + state dedup + `256×64` gradient LUT atlas, single `plan_damage_render`, GPU mipmaps, persistent `<canvas>` GPU buffers, `ExternalViewport` over-alloc. Wave 2 (`G7`, gated on post-Wave-1 `krui-bench` review): `storage<read>` instancing, `<=256px` icon atlas, Early-Z opaque pass.
- **Software / Presenters (`K1`–`K4`, `S8`):** Tile-sized `tiny-skia` scratch, 256-entry gamma LUT + O(1) LRU + SWAR glyph blit, rect-clip bypass & 4-rect borders, `ShadowPatchCache` `8->32`, sub-rect `kms`/`softbuffer`/Android damage paths.
- **Web / WASM (`W1`–`W7`, `S9`–`S10`):** Zero-`unsafe` binary Typed-Array Canvas2D (`1 JS call/frame`), LIS keyed list diffing, `(self_dirty, child_dirty)` subtree pruning + monomorphic `ListKey`, typed `LiveNodeHandle` slab, zero forced reflows, `BatchedDomBackend` + single rAF pump, CSS containment/`content-visibility: auto`.

## Consequences

- First-seen non-locale fallback fonts swap in one frame later (`font-display: swap`), and long initial paragraphs fill over multiple frames within the `256` glyph budget.
- `krui-kms` preserves its `<= 120ms` warm boot budget by running pipeline prewarm asynchronously after the first frame.
- `krui-web` has zero dependency on `krui-signals` or `krui-ui-reactive`, reducing WASM size and enforcing single-owner UI state.
