# KRui Build Options & Runtime Flags

All Cargo profiles, feature flags, executable targets, platform host crates, and environment variables currently defined in [`Cargo.toml`](../Cargo.toml) and [`crates/*/Cargo.toml`](../crates).

---

## 1. Cargo Profiles ([`Cargo.toml`](../Cargo.toml))

| Profile | Invocation | Intended Use |
|---|---|---|
| `dev` *(default)* | `cargo build` / `cargo run` | Fast iterative development |
| `release` | `cargo build --release` | Desktop/production binaries, `krui-bench` |
| `wasm-release` | `cargo build --profile wasm-release` | Size-optimized `wasm32-unknown-unknown` builds |
| `kiosk` | `cargo build --profile kiosk` | Minimal binary footprint for embedded Linux DRM/SPI kiosks |

---

## 2. Cargo Feature Flags

### Root Crate (`krui`)
| Feature | Default | Implies | Behavior |
|---|---|---|---|
| `desktop` | **Yes** | `native`, `tokio`, `dep:krui-assets`, `krui-winit/gpu`, `dep:krui-winit` | Full desktop GUI host with `wgpu` GPU + `tiny-skia` CPU fallback |
| `desktop-lite` | No | `native`, `tokio`, `dep:krui-assets`, `dep:krui-winit` | Desktop host without `wgpu` (`tiny-skia` only) |
| `tray` | **Yes** | `desktop`, `krui-winit/tray` | System tray integration |
| `http-assets` | **Yes** | `dep:krui-assets`, `krui-assets/http` | HTTP asset loader |
| `charts` | **Yes** | `dep:krui-charts` | Sans-IO chart widget crate |
| `native` | via `desktop` | `krui-native`, `krui-host-api`, `krui-scene`, `krui-ui-reactive`, `system-fonts`, `image-decode` | Native composition pipeline |
| `tokio` | via `desktop` | `krui-signals/tokio`, `dep:tokio` | Async runtime bridge |
| `web-dom` / `web` | No | `dep:krui-web` | Browser DOM + `<canvas>` bridge (excludes `krui-signals` & `krui-ui-reactive`) |

### Key Workspace Crates
| Crate | Default | Optional Features | Purpose |
|---|---|---|---|
| `krui-renderer` | `["gpu"]` | `--no-default-features` | Keeps pure-Rust `TinySkiaRenderer` only |
| `krui-winit` | `["gpu"]` | `gpu`, `tray` | Desktop `winit` host shell |
| `krui-css-engine` | `["taffy"]` | `taffy` | Sole CSS parser/cascade + merged `layout` module |
| `krui-android-ffi` | `[]` | `cdylib`, `rlib` | Android JNI (`7` `#[unsafe(no_mangle)]`, `0` `unsafe {}`) |

---

## 3. Binaries & Platform Host Crates

| Target / Crate | Command | Notes |
|---|---|---|
| `krui-showcase` | `cargo run -p krui-showcase --bin krui-showcase [-- --headless]` | Reference `.htmlx` desktop app |
| `krui-showcase-wasm` | `cargo build --target wasm32-unknown-unknown --profile wasm-release -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm` | Browser `.htmlx` WASM binary |
| `krui-bench` | `cargo run --release -p krui-bench --bin krui-bench [-- --suite stress]` | Controlled warmup + measured frame benchmark |
| `krui-engine-host` | `cargo build -p krui-engine-host` | **Primary Production Tier**: In-pass UI overlay sharing external `wgpu::Device` |
| `krui-kms` | `cargo build -p krui-kms` | **Experimental Preview**: Linux DRM DumbBuffer + `DIRTYFB` planner + `evdev` router |
| `krui-web` (`crates/web-dom`) | `cargo test -p krui-web` | **Experimental Preview**: Browser DOM + `<canvas>` `WebDomTreeBridge` |

---

## 4. Environment Variables

| Variable | Effect |
|---|---|
| `CARGO_TARGET_DIR` | Override Cargo artifact directory |
| `KRUI_BENCH_WARMUP_FRAMES` / `KRUI_BENCH_MEASURED_FRAMES` | Override `krui-bench` warmup and measured frame counts |
| `KRUI_BENCH_STEP_HZ` | Override `krui-bench` simulation step rate (default `60`) |
| `KRUI_BENCH_BUDGET_US` | Override `krui-bench` frame budget in microseconds (default derived from step Hz) |
| `KRUI_BENCH_ALLOW_MISSING_WGPU` | Set to `1` in GPU-less CI to skip `Wgpu` benchmark instead of failing |
