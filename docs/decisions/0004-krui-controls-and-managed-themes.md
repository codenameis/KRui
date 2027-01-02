# ADR-0004: Reusable `krui-controls` Package & Managed Stylesheet Slots

- **Date**: 2026-12-31
- **Status**: Accepted (subsequently renamed from `crates/controls` / `krui-controls` to `crates/widgets` / `krui-widgets` to match `#[derive(Widget)]` and VS Code `Widgets`)
- **Amends**: [ADR-0002](0002-final-architecture-freeze.md) §1–§3 & §6 (26 -> 27 workspace members; adds `krui-controls` in the Sans-IO `CONTROLS` tier and default-impl managed stylesheet slot methods on `RetainedTreeBridge`).

## Context

KRui applications need ready-to-use, theme-neutral standard UI controls (18 core controls + 4 typography groups) and optional built-in pure-CSS design systems (`Material 3 Expressive`, `Tailwind CSS`, `Liquid Glass`) without:
1. Bloating the minimal `ui` frontend runtime crate.
2. Hardcoding visual theme colors in Rust source files.
3. Allowing stylesheets from inactive themes to leak across pages.

Previously, `RetainedTreeBridge` only exposed `register_scoped_stylesheet`, which could never replace or unload a stylesheet at runtime.

## Decisions

1. **Managed Stylesheet Slots (`StylesheetSlot<D>`)**:
   - Add default-impl `set_managed_stylesheet` and `remove_managed_stylesheet` methods to `krui_ui_types::RetainedTreeBridge`.
   - Back them with existing `CssEngine::replace_stylesheet` / `remove_stylesheet` inside `ViewTree` (`StyloSheetRegistry::managed_sheets`, keeping `ViewTreeInner` at `<= 8` fields) and with `<style data-krui-slot="...">` in-place replacement/removal inside `WebDomTree`.
   - Expose `ui::StylesheetSlot<D>` (`DefaultStylesheet`, `NoDefaultStylesheet`) recognized by `#[derive(View)]` to flush on turn commit and automatically remove on `View` unmount.
2. **New Sans-IO `krui-controls` Crate (`crates/controls/`)**:
   - Place `krui-controls` in the `CONTROLS` tier alongside `krui-charts` and `krui-bevy`, depending strictly on `ui` and `krui-ui-types`.
   - Provide feature-gated themes (`theme-material3`, `theme-tailwind`, `theme-liquid-glass`; all enabled by default via `krui` feature `controls`).
   - Ship zero sibling `.css` files on widgets inside `crates/controls`; widgets emit semantic classes styled solely by the active static theme stylesheet in `crates/controls/themes/*.css`.
   - Re-export `krui_controls` solely through root facade `krui::controls`.
3. **Zero-Diagnostic Hand-Editable Static CSS**:
   - Store human-readable pure static stylesheets directly in `crates/controls/themes/*.css` with zero JS/Node build-time generator scripts (`tools/build_theme_css.mjs` and `tools/theme_sources/` removed), ensuring `krui-css-engine` reports 0 parse/property diagnostics.

## Consequences

- `ui` stays lean and backend-neutral; apps opt into `krui/controls` and individual theme features cleanly.
- Switching themes on a common page swaps a single managed stylesheet slot over identical `.htmlx` markup.
- Dedicated theme pages mount exactly one theme stylesheet slot on entry and remove it on unmount, eliminating cross-theme leakage.
