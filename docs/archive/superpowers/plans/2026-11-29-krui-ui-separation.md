# KRui 순수 엔진(`krui`)과 공식 UI 킷(`krui-ui`) 완전 분리 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `krui`를 100% 순수 UI 엔진으로 남기고 47종 컴포넌트, Material 3 / Tailwind v4 / MICL CSS, `Roboto-Variable.ttf`, 헤드리스 위젯 컨트롤러 전체를 독립 워크스페이스 크레이트 `crates/ui` (`krui-ui`)로 분리하며, 범용 `pkg://` + `<link rel="krui-kit">` 로더와 단일 `apps/showcase` (`krui-showcase`) 패키지로 연결한다.

**Architecture:** 플랫폼 중립 타입(`Hangul2BulsikAutomaton`, `preview`용 `Registry`/`Value`)을 `krui-ui-types`로 통합해 Cargo `preview` 피처 통합 충돌과 `native-engine`/`web-dom` 배타성 충돌을 제거한다. `krui-compiler`는 서브프로세스 없이 `toml` 기반 `pkg://<crate>/<path>` 리졸버와 `<link rel="krui-kit">` 지연 팩 로더(`@layer component` 비-스코프 보존 + 공용 `actions_base.css`)를 제공하며, `krui-macros`와 `DevFileWatcher` / `VirtualBufferMap`이 동일 경로를 공유한다.

**Tech Stack:** Rust 1.91 (Edition 2021, `resolver = "2"`), `toml`, `krui-compiler`, `krui-macros`, `krui-preview`, `krui-cli`, `wasm-bindgen`, Binaryen `wasm-opt`.

**Spec:** [2026-11-29-krui-ui-separation-design.md](../specs/2026-11-29-krui-ui-separation-design.md)

## Global Constraints

- `#![forbid(unsafe_code)]` 및 `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]`를 `crates/ui`, `apps/showcase` 포함 전 대상 크레이트에 유지한다.
- 모든 소스 파일 `<= 500`줄(하드 `560`), 함수 `<= 60`줄(하드 `80`), `utils.rs`/`helpers.rs`/`common.rs` 금지 (`tests/probe_and_bench_gates.rs`에서 `"apps"`까지 포함해 자동 검사).
- `cargo tree -p krui -e normal,no-proc-macro` 결과에 `krui-ui`, `krui-compiler`, `krui-preview`, `lightningcss`가 0건이어야 한다.
- `krui-compiler` 내부 서브프로세스(`cargo metadata` 등) 실행 금지, `krui-macros` 파일 쓰기 금지, 빌드 시 읽은 모든 `.krui`/`.css`/에셋은 `include_bytes!`로 Cargo 추적.
- M3 레퍼런스 1.00px 지오메트리 게이트, 120Hz zero-relayout Fast-Path, `krui-bench` p50/p99 `<= 8,333us`, 매크로-프리뷰 IR 동치성을 유지한다.

## Review Focus

- **URI 탈출 및 비정상 `pkg://` 입력**: `pkg://krui-ui/../Cargo.toml`, `pkg://krui-ui//abs`, `pkg:///x`, `pkg://krui-ui/`, NUL 바이트, 존재하지 않는 크레이트는 패닉 없이 `CompileError`를 반환해야 한다.
- **미사용 팩 CSS 누수 차단 및 공용 `.krui-ui-btn` 보장**: `<Dialog>`만 링크/사용할 때 `actions_base.css`는 `@layer component`에 1회 포함되되 미사용 `selection.krui` CSS는 제외되고, 테마(`material.css`)가 항상 우선 덮어써야 한다.
- **IDE 미저장 버퍼(`VirtualBufferMap`) + 순환 키트 링크**: `krui-kit` 순환(`<link rel="krui-kit">` 상호 참조)은 `CompileError`로 끊고, `pkg://` 파일에 대한 `VirtualBufferMap` 수정은 디스크 저장 전에도 즉시 IR/CSS에 반영돼야 한다.
- **사용자 키트 / 로컬 컴포넌트 오버라이드 우선순위**: `인라인 <template>` > `로컬 X.krui / components/X.krui` > `나중에 선언된 <link rel="krui-kit">` > `앞선 <link rel="krui-kit">` 순서로 해석되어야 한다.
- **단일 패키지 `preview` 피처 통합 안전성**: `cargo test -p krui --features preview` 실행 시 `krui-ui/preview`를 수동 지정하지 않아도 `#[controller]` / `#[view_model]` 내 `krui::Registry`가 컴파일 오류 없이 통과해야 한다.

---

### Task 1: 플랫폼 중립 `Hangul2BulsikAutomaton` 및 `Registry`/`Value`를 `krui-ui-types`로 이관

**Files:**
- Modify: `crates/ui-types/Cargo.toml`, `crates/ui-types/src/lib.rs`, `crates/ui-types/tests/ui_types_tests.rs`
- Create: `crates/ui-types/src/hangul_automaton.rs`, `crates/ui-types/src/registry/mod.rs`, `crates/ui-types/src/registry/conversions.rs`
- Modify: `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/view_tree/ime/mod.rs`, `crates/core/src/view_tree/mod.rs`, `crates/core/src/view_tree/dom/svg_loader.rs`
- Delete: `crates/core/src/view_tree/ime/hangul_automaton.rs`, `crates/core/src/registry.rs`, `crates/core/src/registry/conversions.rs`
- Modify: `crates/patterns/Cargo.toml`, `crates/patterns/src/store_preview.rs`, `crates/macros/src/svg_codegen.rs`, `Cargo.toml`

**Interfaces:**
- Produces: `krui_ui_types::{Hangul2BulsikAutomaton, HangulStep}` 및 `#[cfg(feature = "preview")] krui_ui_types::{CallError, DynCommand, DynInputHandler, DynSignal, IntoRegistryValue, Registry, RegistryFieldExt, RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef, ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value}` (plus 기존 `krui_core::*`, `krui::*` 재수출 유지).

- [ ] **Step 1: 실패 테스트 작성 (`crates/ui-types/tests/ui_types_tests.rs`)**
  `krui_ui_types::Hangul2BulsikAutomaton` 조합(`'g'`+`'k'`+`'s'` -> `'한'`)과 `#[cfg(feature = "preview")]`에서 `krui_ui_types::{ScopeRegistry, Registry}`의 get/signal 왕복을 검증하는 테스트 2건을 추가한다.
- [ ] **Step 2: 실패 확인**
  Run: `cargo test -p krui-ui-types --features preview`
  Expected: FAIL (`preview` feature 또는 `Hangul2BulsikAutomaton` 미정의).
- [ ] **Step 3: 구현**
  1. `crates/ui-types/Cargo.toml`에 `preview = []` 추가.
  2. `hangul_automaton.rs`, `registry/mod.rs`, `registry/conversions.rs`를 `crates/ui-types/src/`로 이동하고 `crate::{CanvasDraw, PointerHandler, WheelHandler}`로 경로 조정.
  3. `crates/core`, `crates/patterns`, 루트 `Cargo.toml` 피처/재수출 연결 및 `svg_loader.rs` / `svg_codegen.rs`의 하드코딩된 `"examples/component_gallery/views"` 제거(`"views"`만 유지).
- [ ] **Step 4: 통과 확인**
  Run: `cargo test -p krui-ui-types && cargo test -p krui-ui-types --features preview && cargo test -p krui-patterns --features preview && cargo check -p krui-core --features preview`
  Expected: PASS (0 failures).

---

### Task 2: 범용 `pkg://` 리졸버 및 `<link rel="krui-kit">` 온디맨드 로더 구현 (`crates/compiler`)

**Files:**
- Modify: `crates/compiler/Cargo.toml`, `crates/compiler/src/html_lexer.rs`, `crates/compiler/src/source_loader.rs`, `crates/compiler/src/css_collect.rs`, `crates/compiler/src/components.rs`, `crates/compiler/src/lib.rs`
- Create: `crates/compiler/src/pkg_resolver.rs`, `crates/compiler/src/kit_loader.rs`
- Test: `crates/compiler/tests/pkg_and_kit_tests.rs`

**Interfaces:**
- Consumes: `crate::source_loader::{read_text_with_virtual, resolve_path_with_virtual, VirtualBufferMap}`, `crate::css_collect::CollectedStylesheets`
- Produces:
  - `pkg_resolver::is_pkg_uri(&str) -> bool`
  - `pkg_resolver::resolve_pkg_uri(href: &str, krui_path: Option<&Path>, virtual_buffers: Option<&VirtualBufferMap>) -> Result<PathBuf, String>`
  - `html_lexer::LinkKind::{Stylesheet, KruiPreset, KruiKit}` + `ExtractedLink`
  - `kit_loader::KitRegistry` (재귀 `krui-kit` 인덱싱, 팩 활성화 시 비-스코프 `@layer component` 및 `<link rel="stylesheet">` 지연 등록)

- [ ] **Step 1: Review Focus 5종을 포함한 실패 테스트 작성 (`crates/compiler/tests/pkg_and_kit_tests.rs`)**
  1) `pkg://` 경로 탈출/빈 세그먼트/미존재 크레이트 거부 테스트
  2) 임시 워크스페이스의 `-`/`_` 크레이트 정규화 및 `krui!`-스타일 인라인 `pkg://` 해석 테스트
  3) 온디맨드 팩 활성화 + 공용 `.css` 1회 중복 제거 + `@layer component` 캐스케이드 순서 테스트
  4) `인라인 <template>` > `로컬 X.krui` > `후순위 kit` > `선순위 kit` 오버라이드 우선순위 테스트
  5) `krui-kit` 순환 링크 거부 및 `pkg://` 대상 `VirtualBufferMap` 미저장 버퍼 즉시 반영 테스트
- [ ] **Step 2: 실패 확인**
  Run: `cargo test -p krui-compiler --test pkg_and_kit_tests`
  Expected: FAIL (`pkg://` 및 `rel="krui-kit"` 미지원).
- [ ] **Step 3: 구현**
  1. `crates/compiler/Cargo.toml`에 `toml = { workspace = true }` 추가.
  2. `pkg_resolver.rs` 구현 (`krui_path` -> `CARGO_MANIFEST_DIR` -> `current_dir` 앵커, 상위 `Cargo.toml` deps/workspace/members glob + `Cargo.lock` + `$CARGO_HOME` 폴백, canonical/lexical escape 차단).
  3. `html_lexer.rs`에 `rel="krui-kit"` 지원 추가(`LinkKind` 반환, 500줄/60줄 budget 준수).
  4. `source_loader.rs` + `css_collect.rs`에 `pkg://` URI 해소 및 팩용 `comp_scope: None` `@layer component` 링크 로드 지원.
  5. `kit_loader.rs` + `components.rs` 연동 (`<template>` 바깥 `<style>`은 `comp_scope = None`, 내부만 `comp_scope = Some(name)`).
- [ ] **Step 4: 통과 확인**
  Run: `cargo test -p krui-compiler`
  Expected: PASS (`pkg_and_kit_tests` 포함 전 테스트 통과).

---

### Task 3: `crates/ui` (`krui-ui`) 신설 및 컴포넌트·테마·폰트·위젯 이관, `builtins`/`src/widgets` 삭제

**Files:**
- Create: `crates/ui/Cargo.toml`, `crates/ui/src/lib.rs`, `crates/ui/src/widgets/...`, `crates/ui/kit.krui`, `crates/ui/components/actions_base.css`, `crates/ui/components/{actions,communication,containment,navigation,selection,text_inputs}.krui`, `crates/ui/themes/{material.css,tailwind.css,micl.css}`, `crates/ui/assets/fonts/{Roboto-Variable.ttf,OFL.txt}`
- Create Test: `crates/ui/tests/ui_kit_and_controllers.rs`
- Modify: `Cargo.toml`, `src/lib.rs`, `crates/compiler/src/components.rs`, `crates/compiler/src/lib.rs`
- Delete: `crates/compiler/builtins/*`, `crates/compiler/src/builtins.rs`, `src/widgets/*`

**Interfaces:**
- Consumes: `krui_signals`, `krui_patterns`, `krui_style`, `krui_ui_types`, `krui-compiler` (`pkg://krui-ui/kit.krui`)
- Produces: `krui_ui::*` (`DatePickerController`, `TimePickerController`, `CarouselController`, `SnackbarController`, `VirtualKeyboardController`, `CalendarDayCell`, `KeyboardLayer`, `VirtualKeyKind`, `editor::*`) 및 `pkg://krui-ui/{kit.krui, themes/*}`.

- [ ] **Step 1: 실패 테스트 작성 (`crates/ui/tests/ui_kit_and_controllers.rs`)**
  `krui-kit` 미링크 시 `<Button>` 컴파일 에러 안내(`pkg://krui-ui/kit.krui`), `<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />` + `<Dialog>` 단독 컴파일 시 `.krui-ui-btn` 1회 포함·`selection.krui` 미포함 확인, `krui_ui` 컨트롤러 동작 테스트를 작성한다.
- [ ] **Step 2: 실패 확인**
  Run: `cargo test -p krui-ui --test ui_kit_and_controllers`
  Expected: FAIL (크레이트·파일 미생성).
- [ ] **Step 3: 구현**
  1. `crates/ui/Cargo.toml` 작성 (`krui-core` 미포함, `preview = ["krui-ui-types/preview", "krui-patterns/preview"]`) 및 워크스페이스 편입 (`[dev-dependencies]`에만 `krui-ui` 추가).
  2. `src/widgets/*` -> `crates/ui/src/widgets/*` 이동(`#[doc(hidden)] mod krui` 심 포함, `virtual_keyboard` `native-engine` cfg 제거), `src/widgets/` 및 `src/lib.rs` 재수출 삭제.
  3. `crates/ui/components/actions_base.css` 추출, 6개 `.krui` 팩 이관 및 `<link rel="stylesheet" href="actions_base.css" />` 선언, `crates/ui/kit.krui` 작성, `crates/compiler/builtins/` 및 `builtins.rs` 삭제.
  4. `material.css`(`url("../assets/fonts/Roboto-Variable.ttf")`), `tailwind.css`, `micl.css` 및 `Roboto-Variable.ttf`/`OFL.txt`를 `crates/ui/`로 이관.
- [ ] **Step 4: 통과 확인**
  Run: `cargo test -p krui-ui && cargo test -p krui-ui --features preview && cargo test -p krui-compiler`
  Expected: PASS.

---

### Task 4: `apps/showcase` (`krui-showcase`) 일원화 및 `krui-cli` 기본 타깃 전환

**Files:**
- Create: `apps/showcase/Cargo.toml`, `apps/showcase/build.rs`, `apps/showcase/src/main.rs`, `apps/showcase/src/bin/krui-showcase-wasm.rs`, `apps/showcase/src/bin/wasm_showcase/*`
- Move: `examples/component_gallery/{controller,viewport3d,desktop_tray.rs,geometry_gates.rs,interaction_gates.rs,runner.rs,screenshots.rs,views,reference,tools,assets/open_teapot.obj}` -> `apps/showcase/...`
- Delete: `build.rs`, `src/main.rs`, `src/bin/krui-showcase-wasm.rs`, `src/bin/wasm_showcase/*`, `examples/`
- Modify: `Cargo.toml`, `crates/cli/src/args.rs`, `crates/cli/src/process_stage.rs`

- [ ] **Step 1: `apps/showcase` 크레이트 신설 및 파일 이관**
  1. `apps/showcase/Cargo.toml`, `build.rs`, 엔트리포인트(`src/main.rs`, `src/bin/krui-showcase-wasm.rs`) 작성.
  2. 갤러리 뷰/컨트롤러/3D/게이트 이관 (`apps/showcase/views/component_gallery.krui`에 `pkg://krui-ui/kit.krui` + `pkg://krui-ui/themes/{material,tailwind,micl}.css` 선언, `use krui_ui::*;` 추가, `include_krui!("views/component_gallery.krui")` 경로 갱신).
  3. 루트 `Cargo.toml`에서 쇼케이스 바이너리·`[[example]] component_gallery`·`winresource` build-dep 제거 및 구 파일/빈 `examples/` 정리.
  4. `crates/cli/src/args.rs` (`default_krui_path_for_target(None)` -> `apps/showcase/views/component_gallery.krui`) 및 `process_stage.rs` (`-p krui-showcase --bin krui-showcase`) 갱신.
- [ ] **Step 2: 순수 엔진 그래프 & 쇼케이스 헤드리스 / web-dom 검증**
  Run: `cargo tree -p krui -e normal,no-proc-macro` (no `krui-ui`, no `krui-compiler`, no `krui-preview`)
  Run: `cargo run -p krui-showcase --bin krui-showcase -- --headless && cargo test -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm`
  Expected: 120-frame M3 1.00px + Gate 1..5 PASS, `web-dom` tests PASS.

---

### Task 5: 통합 테스트·게이트(`probe_krui.ps1`, `probe_and_bench_gates.rs`)·문서 마이그레이션

**Files:**
- Move: `tests/{live_preview_component_gallery_e2e.rs,gallery_studio_canvas_and_3d.rs,component_gallery_interactions.rs}` -> `apps/showcase/tests/` (and `tests/m3_icons_svg_parity.rs` or keep updating `apps/showcase/...` paths cleanly)
- Modify: `crates/compiler/tests/compiler_tests.rs`, `crates/stylo-bridge/tests/data_theme_switch.rs`, `tests/*.rs` referencing widgets/themes/gallery paths, `tests/probe_and_bench_gates.rs`, `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1`, `AGENTS.md`, `README.md`

- [ ] **Step 1: 테스트 이관 및 경로/의존성 갱신 (`use krui_ui::*;`, `pkg://krui-ui/...`, `crates/ui/...`, `apps/showcase/...`)**
- [ ] **Step 2: `probe_krui.ps1` & `probe_and_bench_gates.rs` 분리 불변식 강제**
  - `Assert-PackageExcludedFromTree -Package "krui" -Edges "normal,no-proc-macro" -InvertedTarget "krui-ui"` 추가
  - `"apps"` 디렉터리 라인/안전/AST 검사 추가 및 `crates/compiler/builtins` / `src/widgets` 부재 단정
  - `web-dom` clippy(`-p krui --lib`, `-p krui-showcase --bin krui-showcase-wasm`) 및 쇼케이스 실행 명령(`-p krui-showcase --bin krui-showcase`) 반영
- [ ] **Step 3: 전체 워크스페이스 `fmt` / 4-프로파일 `clippy` / `test` 통과 확인**
  Run:
  `cargo fmt --all -- --check`
  `cargo clippy --workspace --all-targets -- -D warnings`
  `cargo clippy --workspace --all-targets --features preview -- -D warnings`
  `cargo clippy -p krui --no-default-features --features web-dom --lib -- -D warnings`
  `cargo clippy -p krui-showcase --target wasm32-unknown-unknown --no-default-features --features web-dom,web-gpu-3d --bin krui-showcase-wasm -- -D warnings`
  `cargo test --workspace && cargo test --workspace --features preview && cargo test -p krui-web`
  Expected: ALL PASS.

---

### Task 6: 전체 리뷰, `probe_krui.ps1`, Desktop/WASM 최종 빌드, 실브라우저 검증

- [ ] **Step 1: 신선한 `research` 코드 리뷰어 디스패치 및 Critical/Important 수정(TDD)**
- [ ] **Step 2: 단독 상태에서 `probe_krui.ps1` 전체 통과 확인 (`krui-bench` p50/p99 `<= 8,333us`)**
- [ ] **Step 3: Desktop(`krui-showcase.exe`) 및 WASM(`web/pkg/` + `wasm-opt -Oz`) 순차 빌드·용량 계측**
- [ ] **Step 4: 로컬 서버(`http://127.0.0.1:8788/`) 기동 및 `browser` 서브에이전트(`flash`) 라이브 검증**
- [ ] **Step 5: 한국어 최종 완료 보고 (커밋/푸시는 사용자 확인 후 진행)**
