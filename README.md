<div align="center">
  <img src="assets/krui_icon.png" alt="KRui Logo" width="64" height="64" />
  <h1>KRui</h1>
  <p><strong>Cross-platform Rust GUI framework built on compile-time HTML5-style templates and unidirectional component ports</strong></p>
  <p>Compile-time <code>.htmlx</code> and scoped <code>.css</code> expanded into a native Rust DOM without a webview or runtime HTML parser.</p>
  <p>
    <img src="https://img.shields.io/badge/Rust-Edition%202024-1B365D?style=flat-square" alt="Rust Edition 2024" />
    <img src="https://img.shields.io/badge/MSRV-1.91-1B365D?style=flat-square" alt="MSRV 1.91" />
    <img src="https://img.shields.io/badge/Unsafe-forbid%20(29%2F30%20crates)-2E6B4E?style=flat-square" alt="forbid unsafe_code" />
    <img src="https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-3B4252?style=flat-square" alt="MIT / Apache-2.0" />
  </p>
  <p><strong>Language:</strong> English | <a href="README.ko.md">한국어</a></p>
  <p>
    <a href="#core-capabilities">Core Capabilities</a> |
    <a href="#showcase-ui">Showcase UI</a> |
    <a href="#vs-code-live-preview">VS Code Live Preview</a> |
    <a href="#example-custom-form-widgets">Form Demo</a> |
    <a href="#architecture-overview">Architecture</a> |
    <a href="#platform-support-tiers-and-memory-safety">Support Tiers</a> |
    <a href="#quick-start">Quick Start</a>
  </p>
</div>

---

KRui is a pure Rust GUI framework that expands HTML5-standard `.htmlx` templates and companion `.css` stylesheets at compile time through the `ui-macros` procedural macro crate. It renders native pixels via `wgpu` and `tiny-skia` without a runtime HTML parser or embedded webview, prioritizing CJK and Korean IME reliability, 0% CPU idle usage for static UIs, and strict unidirectional dependency boundaries.

## Core Capabilities

| Area | Technical Specification | Engineering Outcome |
|---|---|---|
| CJK and Korean IME | OS-owned composition sync, `Hangul2BulsikAutomaton`, pinned `ime_target` during preedit, IME disabled on `InputKind::Password` | Prevents focus loss and candidate window drift during composition |
| Compile-Time DSL | Sibling `.htmlx` and `.css` expanded via `include_bytes!`, single-brace `{ }` bindings | Removes the runtime markup parser from release binaries and catches typos at compile time |
| Unidirectional Component Ports | `Prop<T>`, `Emit<T>`, `Use<S>`, `Provide<S>`, `Job<C>`, `Async<T>`, `#[ui(two_way = "...")]` | Enforces sealed-token data flow and converges through the 4-phase `UiTurnDriver` loop |
| Two-Tier Compositor Fast-Path | Tier-1 (`transform`, `opacity`, colors, borders, shadows) zero-relayout WGSL SDF batching; Tier-2 localized Taffy dirty propagation | Maintains 0 layout recalculations during compositor-only animations |
| Single CSS and Layout Ownership | Owned solely by `krui-css-engine` (`cssparser` with optional `taffy 0.15`, `#![forbid(unsafe_code)]`) | Guarantees consistent cascade, custom properties, `@layer`, `:has()`, and `::part()` scoping |
| Dual Boundary Contract | `RetainedTreeBridge` (`ViewTreeBridge` / `WebDomTreeBridge`) and `HostedApp` (`CoreApp` / `NativeApp`) | Decouples frontend component logic from platform host shells |
| Webview-Free Native Rendering | `wgpu` (Vulkan / DX12) GPU rendering with `tiny-skia` CPU fallback, plus `krui-web` browser DOM bridge | Supports desktop and web targets from a single component model |

---

## Showcase UI

All three built-in themes are defined as pure CSS stylesheets and swapped at runtime through `StylesheetSlot`. Each screenshot below was captured directly from the headless renderer path using `krui-showcase --capture-screenshots`.

### 1. Material 3 Expressive

Demonstrates Material 3 Expressive widgets including dynamic tonal palettes, container hierarchy, snackbars, split buttons, navigation rail, and carousel layouts.

![Material 3 Expressive Theme Showcase](docs/assets/showcase-material3.png)

### 2. Tailwind CSS

Demonstrates utility-first surface contrast, light and dark neutral palettes, form widgets, and command palette layouts.

![Tailwind CSS Theme Showcase](docs/assets/showcase-tailwind.png)

### 3. Glassmorphism

Implements translucent panels, sliders, disclosures, popovers, OTP digit entry, and tree views using native `backdrop-filter: blur(...)` and layered inset specular shadows without external SVG displacement filters.

![Glassmorphism Theme Showcase](docs/assets/showcase-glassmorphism.png)

---

## VS Code Live Preview

The `editors/vscode-krui` extension pairs `krui lsp` and `krui serve --panel` to render standalone `.htmlx` files live with bidirectional state sync. The capture below shows `<ui-button>` in Light/Dark split Variant Matrix mode alongside the live State drawer and Usage Snippet panel.

![VS Code Live Preview Component Workbench](docs/assets/vscode-live-preview.png)

| Capability | Behavior |
|---|---|
| Component Workbench | Switches between `Fit` (measured intrinsic size), `Matrix` (variant combinations with optional Light/Dark split), `Context` (`Card`, `Form`, `Toolbar`), and `In Host` (rendered inside a real caller page) |
| Live State Drawer | Mutates `Prop<T>` and state fields directly (bool toggles, string and number inputs, list push/pop, and `IconName` selector including `(none)`) |
| Usage Snippet Copy | Generates and copies a single-brace `.htmlx` call-site snippet reflecting the current live state |
| LSP Intelligence | Provides `ComponentContract`-backed attribute and event completions, multi-hop dot-chain completion, legacy syntax diagnostics, Quick Fixes, and `Widgets` catalog insertion |
| CSS Hot-Patching | Replaces stylesheets in place on `.css`-only edits without remounting the full widget tree |

---

## Example: Custom Form Widgets

`examples/form_demo/` defines two custom widgets (`TextBox` and `ActionButton`) and composes them inside `FormDemoPage` with required-field validation, Korean text input, entry submission, list rendering, and form reset.

### Custom Widget 1: TextBox

`#[ui(two_way = "change")]` binds the `value` prop to the `change` event so callers declare two-way synchronization with a single `value={user_name}` binding.

`examples/form_demo/text_box.rs`:

```rust
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TextBox {
    label: Prop<&'static str>,
    placeholder: Prop<&'static str>,
    #[ui(two_way = "change")]
    value: Prop<String>,
    error: Prop<&'static str>,
    change: Emit<String>,
}

impl TextBox {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }
}
```

`examples/form_demo/text_box.htmlx`:

```html
<div class="tb-field" class.is-error={error != ""}>
  <label class="tb-label">{label}</label>
  <input
    class="tb-input"
    class.is-error={error != ""}
    type="text"
    placeholder={placeholder}
    value={value}
    @input={on_input}
  />
  <template if={error != ""}>
    <span class="tb-error">{error}</span>
  </template>
</div>
```

### Custom Widget 2: ActionButton

`#[ui(default = "primary")]` sets the default variant and blocks `press` emissions when disabled.

`examples/form_demo/action_button.rs`:

```rust
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct ActionButton {
    #[ui(default = "primary")]
    variant: Prop<&'static str>,
    label: Prop<&'static str>,
    disabled: Prop<bool>,
    press: Emit<()>,
}

impl ActionButton {
    fn on_click(&mut self) {
        if !*self.disabled {
            self.press.emit(());
        }
    }
}
```

`examples/form_demo/action_button.htmlx`:

```html
<button
  type="button"
  class="ab-btn"
  class.is-secondary={variant == "secondary"}
  disabled={disabled}
  @click={on_click}
>{label}</button>
```

### Page Wiring: FormDemoPage

`#[ui(on_init = "init")]` initializes the status message and entry sequence counter, then wires both widgets to `@press` handlers.

`examples/form_demo/form_demo_page.rs`:

```rust
use crate::action_button::ActionButton;
use crate::text_box::TextBox;
use ui::View;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SubmittedEntry {
    id: u32,
    name: String,
    note: String,
}

#[derive(View)]
#[ui(on_init = "init")]
pub struct FormDemoPage {
    user_name: String,
    note: String,
    name_error: &'static str,
    status: String,
    entries: Vec<SubmittedEntry>,
    next_id: u32,
}

impl FormDemoPage {
    fn init(&mut self) {
        self.status = "이름과 메시지를 입력하고 등록을 눌러 주세요.".to_string();
        self.next_id = 1;
    }

    fn on_submit(&mut self) {
        let name = self.user_name.trim().to_string();
        if name.is_empty() {
            self.name_error = "이름은 필수 입력 항목입니다.";
            self.status = "입력 항목을 확인해 주세요.".to_string();
            return;
        }
        let note = self.note.trim().to_string();
        let entry_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.name_error = "";
        self.status = format!("{name}님의 항목 #{entry_id}을 등록했습니다.");
        self.entries.push(SubmittedEntry {
            id: entry_id,
            name,
            note,
        });
        self.user_name.clear();
        self.note.clear();
    }

    fn on_reset(&mut self) {
        self.user_name.clear();
        self.note.clear();
        self.name_error = "";
        self.status = "입력 양식을 초기화했습니다.".to_string();
    }
}
```

`examples/form_demo/form_demo_page.htmlx`:

```html
<main class="fd-page">
  <section class="fd-card">
    <header class="fd-header">
      <h1 class="fd-title">KRui Form Demo</h1>
      <p class="fd-subtitle">커스텀 TextBox와 ActionButton 위젯의 단방향 포트 연결 예제</p>
    </header>

    <div class="fd-form">
      <text-box
        label="이름"
        placeholder="이름을 입력하세요"
        value={user_name}
        error={name_error}
      />
      <text-box
        label="메시지"
        placeholder="남길 메시지를 입력하세요"
        value={note}
      />
      <div class="fd-actions">
        <action-button variant="primary" label="등록" @press={on_submit} />
        <action-button variant="secondary" label="초기화" @press={on_reset} />
      </div>
    </div>

    <div class="fd-status">{status}</div>

    <ul class="fd-list">
      <template each={entry in entries} key={entry.id}>
        <li class="fd-item">
          <span class="fd-item-name">{entry.name}</span>
          <span class="fd-item-note">{entry.note}</span>
        </li>
      </template>
    </ul>
  </section>
</main>
```

Run and verify the example end-to-end:

```bash
cargo run --example form_demo
cargo test --example form_demo
```

---

## Architecture Overview

KRui separates compile-time template expansion, the platform-agnostic core (`krui-core`), the dual boundary contracts (`RetainedTreeBridge` and `HostedApp`), and host shell adapters in a strict unidirectional DAG.

```mermaid
flowchart LR
  SRC[".htmlx / .css / derive(Widget, View)"] --> MAC["ui-macros (Compile-time Expansion & CSS Scoping)"]
  MAC --> UI["ui (UiTurnDriver 4-phase Turn Loop)"]
  UI --> BRIDGE["RetainedTreeBridge Contract"]
  BRIDGE --> CORE["krui-core (Sans-IO ViewTree + IME)"]
  CORE --> CSS["krui-css-engine (cssparser + taffy 0.15)"]
  CORE --> HOST["HostedApp Contract"]
  HOST --> WINIT["krui-winit / krui-renderer (wgpu / tiny-skia)"]
  HOST --> OTHER["krui-engine-host / krui-kms / krui-android-ffi"]
  BRIDGE --> WEB["krui-web (WebDomTreeBridge)"]
```

| Boundary Contract | Implementations | Responsibility |
|---|---|---|
| `RetainedTreeBridge` | `krui-native::ViewTreeBridge`, `krui-web::WebDomTreeBridge` | Tree mutation boundary between `UiTurnDriver` and native `ViewTree` or browser DOM |
| `HostedApp` | `krui-core::CoreApp`, `krui-native::NativeApp` | Execution boundary exposing windowing, input, frame commits, and cold-queue budgets to host shells |

---

## Platform Support Tiers and Memory Safety

### Platform Support Tiers

| Tier | Crates | Maturity and Current Scope |
|---|---|---|
| Primary Production | `krui-winit`, `krui-renderer`, `krui-engine-host` | Windows, macOS, and Linux single/multi-window desktop, OS-owned CJK/Korean IME, AccessKit accessibility, DisplayNative vsync pacing, and shared-device 3D engine HUD overlays |
| Experimental Preview | `krui-kms`, `krui-android-ffi`, `krui-web` | `krui-kms`: DRM dumb buffers, `DIRTYFB` planner, `evdev`/Hangul router. `krui-android-ffi`: safe JNI and CPU framebuffer bridge. `krui-web`: browser DOM and `<canvas>` bridge |
| Planned | `krui-shell-ios` | Future iOS shell based on `CAMetalLayer` and `UITextInput` |
| Sans-IO Widgets | `krui-widgets`, `krui-charts`, `krui-bevy` | Shell-independent standard widgets and built-in themes, charting controls, and game engine integrations |

### `unsafe` Audit Summary

29 of 30 workspace members enforce `#![forbid(unsafe_code)]`. The sole exception, [`crates/android-ffi`](crates/android-ffi/README.md), enforces `#![deny(unsafe_code)]` with **0 `unsafe {}` blocks** and **7 `#[unsafe(no_mangle)]` JNI entrypoints** (limit: 10). This policy is enforced automatically by the AST gate in `crates/integration-tests/tests/probe_and_bench_gates.rs`.

---

## Quick Start

### Common Commands

```bash
# Launch the interactive desktop showcase
cargo run -p krui-showcase --bin krui-showcase

# Run and test the custom TextBox and ActionButton form demo
cargo run --example form_demo
cargo test --example form_demo

# Capture headless screenshots for all three showcase themes
cargo run -p krui-showcase --features krui/image-decode -- --capture-screenshots docs/assets
```

### Verification Gates

```bash
# Formatting and strict workspace-wide Clippy checks
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Workspace tests and core architecture gates
cargo test --workspace
cargo test -p krui-integration-tests --test architecture_dependency_gate --test change_locality_gate --test probe_and_bench_gates --test anti_hardcode_lint_gate
cargo test --doc --workspace

# VS Code extension tests
npm --prefix editors/vscode-krui test
```

---

## Related Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md): Crate topology and dual boundary architecture
- [docs/BUILD_OPTIONS.md](docs/BUILD_OPTIONS.md): Feature flags and build configuration
- [AGENTS.md](AGENTS.md): Framework invariants and automated gate rules
- [docs/AGENTS_DSL_AND_PATTERNS.md](docs/AGENTS_DSL_AND_PATTERNS.md): `.htmlx` syntax, port contracts, and CSS scoping conventions
- [docs/AGENTS_WORKFLOW_AND_GATES.md](docs/AGENTS_WORKFLOW_AND_GATES.md): Verification commands and CI gate matrix
- [crates/android-ffi/README.md](crates/android-ffi/README.md): Android JNI bridge reference

---

## License

KRui is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
