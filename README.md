# KRui

**A free, performance-first, cross-platform Rust GUI framework.**  
*HTML5-style `.htmlx` + companion `.css` + `#[derive(Widget)]` / `#[derive(View)]` compiled at build time into native Rust DOM + `krui-css-engine` (`cssparser` + `taffy 0.15`) — zero webview, zero runtime HTML parser, dual-licensed MIT / Apache-2.0.*

---

## Core Principles

1. **Native-grade CJK / Korean IME first**: OS-owned preedit composition, candidate window anchoring, and `ime_target` focus pinning across desktop and Android.
2. **Zero-jank DisplayNative pacing**: Driven by the monitor/display refresh interval (no hardcoded 60Hz/120Hz ceiling) with Tier-1 `transform`/`opacity` bypassing Taffy layout (`0` relayouts).
3. **Compile-time `.htmlx` + `.css` (`ui`/`ui-macros`)**: Familiar HTML5 markup with unidirectional `Prop<T>` / `Emit<T>` / `Use<S>` / `Provide<S>` / `Job<C>` / `Async<T>` ports and scoped companion CSS parsed solely by `krui-css-engine`.
4. **Zero runtime markup parser in release**: Templates expand at compile time via `include_bytes!` for Cargo tracking.
5. **No webview in app runtime**: Native pixels render via KRui's `wgpu` (GPU) or `tiny-skia` (CPU fallback) renderer; `krui-web` targets the browser DOM over the same `RetainedTreeBridge`.
6. **Dual boundary contract**: `RetainedTreeBridge` (`krui-native::ViewTreeBridge` / `krui-web::WebDomTreeBridge`) and `HostedApp` (`krui-core::CoreApp` / `krui-native::NativeApp`) separate frontends from host shells.

---

## Platform Support Tiers

| Tier | Crates / Targets | Maturity & Current Scope |
|---|---|---|
| **Primary Production Tier** | `krui-winit` (`Win / macOS / Linux`), `krui-renderer` (`wgpu` + `tiny-skia` CPU fallback), `krui-engine-host` | Desktop single/multi-window, OS-owned CJK/Korean IME, AccessKit a11y, DisplayNative vsync pacing, and shared-device 3D engine HUD overlay. |
| **Experimental / Adapter Preview** | `krui-kms`, `krui-android-ffi`, `krui-web` | `krui-kms`: DRM dumb buffer + `DIRTYFB` planner + `evdev`/Hangul router. `krui-android-ffi`: safe JNI + CPU framebuffer bridge (`0` `unsafe {}`, `7` `#[unsafe(no_mangle)]`). `krui-web`: browser DOM + `<canvas>` bridge (`WebDomTreeBridge`). |
| **Planned** | `krui-shell-ios` | Future `CAMetalLayer` + `UITextInput` shell. |
| **Optional Sans-IO Controls** | `krui-charts`, `krui-bevy` | Reusable control crates decoupled from shells. |

---

## Quick Start

```bash
# Launch the interactive desktop showcase:
cargo run -p krui-showcase --bin krui-showcase

# Run the headless showcase verification pass:
cargo run -p krui-showcase --bin krui-showcase -- --headless

# Run the full verification suite:
just fast
just verify
```

See [Build Options & Flags](docs/BUILD_OPTIONS.md), [Architecture](ARCHITECTURE.md), and [Agent Guide](AGENTS.md).

---

## `unsafe` Audit Summary

25 of 26 workspace members enforce `#![forbid(unsafe_code)]`. The sole exception, [`crates/android-ffi`](crates/android-ffi/README.md), enforces `#![deny(unsafe_code)]` with **0 `unsafe {}` blocks** and **7 `#[unsafe(no_mangle)]` JNI entrypoints** (limit: `10`), enforced by `crates/integration-tests/tests/probe_and_bench_gates.rs`.
