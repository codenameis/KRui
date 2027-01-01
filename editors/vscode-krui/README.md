# KRui Live Preview Studio (`vscode-krui`)

VS Code extension providing KRui `.htmlx` syntax highlighting, inline diagnostics, F12 component/handler navigation, and an **integrated IDE side-panel Preview Studio** powered by `krui serve --panel --studio` and `krui-renderer` (`Wgpu` GPU / `TinySkia` CPU).

## Features

- **Integrated Preview Studio (`krui serve --panel`)** (`Ctrl+Shift+V` or editor title icon on any `.htmlx` / `.css` file): renders live `.htmlx` + sibling `.css` + recursive child `<ui-*>` components + `<slot>` projections via the shared `krui-htmlx-parser` and `krui-css-engine::css_scope`.
- **Zero-Save Hot Reload & CSS Fast-Patch**: `.htmlx` edits re-render live without saving; `.css`-only edits swap stylesheets in place without remounting the DOM tree.
- **XAML-Style Design-Time Data (`d:*`)**: supports `d:text`, `d:src`, `d:value`, `d:class.<name>="true|false"`, `<template if d:if="true|false">`, and `<template each d:count="N">` (ignored in release codegen).
- **Built-in Pure-CSS Theme Switcher**: `Auto` (detects `StylesheetSlot` from sibling `.rs`), `Material 3 Expressive`, `Tailwind CSS`, `Liquid Glass`, or `None`, plus `System / Light / Dark` color scheme toggle.
- **Box-Model Inspector & Bidirectional Sync**: click elements on canvas to highlight exact UTF-16 `.htmlx` spans; move cursor in `.htmlx` to outline live widgets (including repeated `<template each>` siblings); `F12` jumps to child `.htmlx` components and sibling `.rs` `@event` handlers.
- **CJK IME & Run Mode**: interactive mouse, wheel, keyboard, and Hangul/Japanese/English IME composition inside `<canvas>` + `#ime-bridge`.
