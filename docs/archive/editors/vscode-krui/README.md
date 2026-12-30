# KRui Live Preview Studio (`vscode-krui`)

VS Code extension providing KRui DSL v1 (`.krui`) syntax highlighting, inline compile diagnostics, and an **integrated IDE side-panel Preview Studio** powered directly by `krui serve --panel` (live Rust app via `KRUI_EMBED_PANEL=1` or standalone `SyntheticRegistry` studio mount) and `krui-renderer` (`Wgpu` GPU / `TinySkia` CPU).

## Features

- **Integrated Preview Studio (`krui serve --panel`)** (`Ctrl+Shift+V` or the editor title icon on any `.krui` / `.css` file): launches `krui serve --panel` and streams compressed RGBA8 (`"KRFR"`) frames right inside a VS Code editor panel beside your code.
- **Instant Zero-Save Hot Reload**: edits in `.krui` and `.css` buffers recompile and reflect immediately in a single pass without saving or losing `<input>` text/scroll state.
- **Standalone `SyntheticRegistry` Mount & Component Isolation**: preview standalone `.krui` files or isolated `<component name="..." />` definitions without compiling the full Rust backend.
- **Artboard Presets & Interactive Drag Resize**: switch artboard presets (`hmi-800x480`, `hmi-1024x600`, `desktop-1280x800`, `desktop-1920x1080`, or custom `<W>x<H>`), drag-resize the artboard live, and toggle device bezels (`iPhone 15`, `Pixel 8`, `RPi 800x480`) or pure-CSS `System / Light / Dark` color schemes (`@media (prefers-color-scheme)`).
- **Box-Model Picking Inspector & Live `ScopeRegistry` Manipulator**: inspect element box models (margin/border/padding/content) with `Inspect` (or `Alt+Click`), jump directly to the exact `.krui` line/column, and tweak live `ScopeRegistry` signals/props in real time.
- **Korean / Japanese / English IME & Interactive Input**: full mouse, wheel, keyboard shortcut, and CJK IME composition (`compositionupdate` / `compositionend` UTF-8 byte offsets) inside `<canvas>` + `#ime-bridge` (password inputs stay direct non-IME).
