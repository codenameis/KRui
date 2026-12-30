# SVG Icon Resource System & WASM Build Optimization Design

**Date:** 2026-11-29  
**Approach:** Hybrid Resource Model (Approach A) + Optional Pure-Rust HTTP Loader (`http-assets`) + Compact Codegen + `wasm-release` + `wasm-opt -Oz`

## 1. Intent & Goals
- Allow `<svg src="...">` in `.krui` markup for both local `.svg` resources and runtime external `http(s)://` or `data:image/svg+xml` URLs across Desktop (`krui-core`), Web (`krui-web`), and Live Preview (`krui-preview`).
- Eliminate duplicate inline `<svg>` codegen bloat by moving compiled inline SVGs to a compact `.rodata` binary format (`krui-ui-types::svg_codec`) with per-document deduplication.
- Externalize gallery icons on Web so browser DOM fetches `/icons/svg/*.svg` at runtime instead of embedding 73 SVG ASTs inside `.wasm`, while keeping Desktop single-binary offline execution deterministic (`mount_static_svg_bytes`).
- Minimize WASM delivery size using `[profile.wasm-release]` (`opt-level = "z"`, `lto = "fat"`, `panic = "abort"`, `strip = "symbols"`) and Binaryen `wasm-opt -Oz`.

## 2. Architecture Boundaries
- `krui-ui-types`: defines `AssetLoader` trait, `is_remote_url`, `decode_svg_data_uri`, compact `KSVG` codec (`svg_codec`), and feature-gated `svg-runtime` parser (`svgtypes`). Zero HTTP/TLS dependencies.
- `krui-compiler`: parses `<svg src="...">` (static and interpolated) without requiring inline children when `src` is present.
- `krui-core`: enables `krui-ui-types/svg-runtime`; provides `ViewTree::set_asset_loader`, `set_node_svg_src*`, `bind_dynamic_svg_src*`, bounded async loading (`tokio::spawn_blocking`), deduplicated cache, and `OnceLock`-cached `mount_static_svg_compact` / `mount_static_svg_bytes`.
- `krui-web`: browser `DomBackend::set_svg_src` using `fetch()` + `SvgFetchCache` (in-flight deduplication + staleness seq) + strict SVG XML allowlist sanitizer (`DomParser` stripping `<script>`, `<foreignObject>`, `on*`, `href`). Zero `svgtypes` dependency.
- `krui-macros` & `krui-preview`: emit compact deduplicated inline SVGs and `<svg src>` bindings; `#[cfg(feature = "native-engine")]` embeds local `.svg` via `include_bytes!`, while `#[cfg(feature = "web-dom")]` loads relative `.svg` paths via browser `fetch()`.
- `krui` (`http-assets` optional feature): provides pure-Rust `HttpAssetLoader` (`ureq` + `rustls`, timeout `10s`, 2 MiB limit, in-memory + disk cache).

## 3. Non-Goals / Constraints
- Never depend on `krui-compiler` in release builds or `ureq` in `krui-core`.
- Strictly preserve `#![forbid(unsafe_code)]`, `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]`, `<= 500` lines/file, and `<= 60` lines/fn.
