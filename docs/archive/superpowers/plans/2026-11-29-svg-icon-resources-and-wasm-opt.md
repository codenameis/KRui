# SVG Icon Resources & WASM Build Optimization Implementation Plan

> **Spec:** `docs/superpowers/specs/2026-11-29-svg-icon-resources-and-wasm-opt-design.md`

## Tasks
- [ ] **Step 1**: Write spec/plan docs and install Binaryen `wasm-opt` into `~/.cargo/bin/`.
- [ ] **Step 2**: Add `asset_loader`, `svg_codec`, and `svg-runtime` SVG parser to `crates/ui-types` + unit tests.
- [ ] **Step 3**: Support `<svg src="...">` attributes and IR in `crates/compiler` + unit tests.
- [ ] **Step 4**: Add runtime `<svg src>`, `AssetLoader`, and static compact/bytes SVG mounting in `crates/core` + unit tests.
- [ ] **Step 5**: Add browser `fetch()`, `SvgFetchCache`, and SVG allowlist sanitizer in `crates/web-dom` + unit tests.
- [ ] **Step 6**: Emit deduplicated compact SVG blobs and `<svg src>` bindings in `crates/macros` + `crates/preview`.
- [ ] **Step 7**: Add `http-assets` (`HttpAssetLoader`) and `[profile.wasm-release]` in root crate + integration tests.
- [ ] **Step 8**: Migrate 73 gallery `Icon*.krui` components to `.svg` resources (`examples/component_gallery/views/icons/svg/` & `web/icons/svg/`) + add interactive local/external icon URL tester on `GalleryHome.krui`.
- [ ] **Step 9**: Pass `fmt`, all 4 Clippy profiles, full tests, release `cargo tree` checks; build Desktop & WASM (`wasm-release` + `wasm-opt -Oz`); start server and verify in headless browser.
