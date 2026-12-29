# KRui 작업 루프 · 게이트 검증 상세 (`AGENTS.md` §4–§5 분리 문서)

> 루트 지침 요약은 [`../AGENTS.md`](../AGENTS.md)를 참조하세요.

---

## 1. 작업 루프 (Propose → Probe → Compose)

1. **Propose**: 수정 대상 크레이트·파일, 실행 경로(Call Graph), 의존성 방향, 검증 명령어를 먼저 적습니다.
2. **Probe**: 아래 검증 명령어를 순서대로 실행해 모두 종료 코드 `0`을 확인합니다.
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo check --workspace --all-features`
   - `cargo check -p ui --no-default-features --all-targets`
   - `cargo check -p krui-native --no-default-features --all-targets`
   - `cargo check -p krui-core --no-default-features --all-targets`
   - `cargo check -p krui-text --no-default-features`
   - `cargo check -p krui-renderer --no-default-features --all-targets`
   - `cargo check -p krui-web --no-default-features --all-targets`
   - `cargo check -p krui --no-default-features --features web --all-targets`
   - `cargo check -p krui --no-default-features --features desktop --all-targets`
   - `cargo check -p krui-showcase --no-default-features --features web-dom --target wasm32-unknown-unknown`
   - `cargo test --workspace` (또는 `cargo nextest run --workspace`)
   - `cargo test -p krui-integration-tests --test architecture_dependency_gate --test change_locality_gate --test wasm_footprint_gate`
   - `just verify` / `just targets`
   - `cargo test --doc --workspace`
3. **Compose**: 지적된 결함과 엣지 케이스를 최소 diff로 수정하고 회귀 테스트로 고정한 뒤 게이트를 재실행합니다.

> **참고:** `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1` 등 `.agents/*` 보호 경로는 규칙상 에이전트가 임의 수정하지 않으며, 실제 현행 검증은 위의 순수 Rust 통합 테스트 및 Cargo 명령으로 수행합니다.

---

## 2. 게이트 검증 항목 상세

| 반복 실수 유형 | 강제 수단 | 검증 대상 및 불변식 |
|---|---|---|
| `.htmlx` 루트/레거시/바인딩/계층 위반 | `crates/integration-tests/tests/htmlx_compile_fail_guards.rs` | 단일 루트, `<template>` 루트·`<ui-control>`·`<style>`·`gap` 차단, `each` `key` 필수, `Prop`/`Emit` 타입·오타, `Widget` 내 `Use`/`View` 차단, 파일당 단일 컴포넌트 |
| 단방향 데이터 흐름 · `Job` 취소 · 버블링 | `crates/integration-tests/tests/htmlx_showcase_e2e.rs` | `View`↔`Widget` `Prop`/`Emit`, 키 재정렬 시 상태 보존, 언마운트 시 `Job` 취소, `@click.stop` 버블링 차단 |
| IME 조합 · 포커스 이동 · 폼 시맨틱 속성 | `crates/integration-tests/tests/ime_and_controls_e2e.rs` | `Hangul2BulsikAutomaton` 조합/백스페이스 분해, 포커스 이동 중 `ime_target` 고정, 비밀번호 IME 차단, `type="password"/"checkbox"/"range"`, `placeholder`, `id`, `aria-label`, `@focus`/`@blur` |
| Tier-1 Fast-Path · 누수 · CSS 스코핑 · `CancelFlag` | `crates/integration-tests/tests/css_transitions_and_scoping_e2e.rs` | 120프레임 `opacity`/`transform` 전환 중 Taffy relayout 0회, `DrawPrimitive::opacity`/`is_layer_boundary` 검증, 키 리스트 100회 순환 노드 누수 0, `Async::new_cancellable` `CancelFlag` 즉시 취소, `@layer`/`::part()`/`:has()` 격리, 외부 `:class`+`Prop` 단일 턴 동기화 |
| `web-dom` 반응형 & 이중 백엔드 브리지 | `crates/web-dom/tests/web_dom_tests.rs`, `crates/ui/tests/web_dom_bridge_e2e.rs` | `MockDomBackend` 반응형 바인딩, `WebDomTreeBridge` + `UiTurnDriver::mount_with_bridge`/`flush_turn_with_bridge`, 언마운트 시 리스너 0건 |
| 하드코딩 색상 · 개발자 로컬 경로 | `crates/integration-tests/tests/anti_hardcode_lint_gate.rs` | `apps/showcase/src`·`crates/ui/src` 내 `Color::rgb(`/`Color::rgba(` 0건, 프로덕션 소스 내 개발자 홈 경로 0건 |
| 안전 · 모듈 위생 · 파일 크기 · 코어 슬림화 | `crates/integration-tests/tests/probe_and_bench_gates.rs`, `crates/integration-tests/tests/bench_and_lint_gates.rs` | `#![forbid(unsafe_code)]`(sanctioned-unsafe `android-ffi`/계획 `shell-ios` 예외: 현행 `0 unsafe {}`·`<=10 #[unsafe(no_mangle)]`), `mod.rs`/`utils.rs`/`helpers.rs`/`common.rs`/`manager.rs` 0건, 모든 `.rs` `<=800`줄, `ViewTreeInner` `<=8`필드·추가 `pub mod` 없음, 정상 상태 rebuild relayout 0회 |
| Clippy · 순환 의존 · 린트 무결성 | `Cargo.toml`, `clippy.toml` | Edition 2024, 전 크레이트 `[lints] workspace = true`, `krui-style`/`krui-signals` 순환 의존 0건, Tier-1 `#[expect]`·`#[allow]` 0건 |
| §4 의존 허용 목록 · 모듈 DAG · Sans-IO | `crates/integration-tests/tests/architecture_dependency_gate.rs` | `cargo metadata --no-deps` 기반 26개 크레이트 허용 간선(R4 이유 필수)·`publish = false`·전이 도달 금지(`Shells`/`host-api`/`renderer`/`scene`/`assets`/`ui` -/-> `krui-signals`/`krui-ui-reactive`, `charts`/`bevy` Sans-IO 포함), 크레이트/형제 모듈 SCC 순환 0건, 코어 및 텍스트(`--no-default-features`) `fs`/`env`/`process`/`net`/`thread::spawn`/벽시계 0건, `krui-renderer` `std::env` 0건 |
| 변경 국소화(R1–R5) · 파사드 전용 재노출 | `crates/integration-tests/tests/change_locality_gate.rs` | 계약 enum wildcard 0건 + `DrawPrimitive` 파일 수 ratchet, 셸당 `HostInputEvent::` 생성 파일 1곳 (`winit`/`android-ffi` `input_translate.rs`, `kms` `evdev_input.rs`, `engine-host` `lib.rs`), 외부 엔진 단일 소유, 조각 접미사 금지·`_ops`/이력 테스트 ratchet, 중간 크레이트 `pub use krui_*` 0건 |
| WASM 의존성 발자국 · `ui-macros` 경량화 | `crates/integration-tests/tests/wasm_footprint_gate.rs`, `just targets` | `wasm32` 금지 크레이트 0건(`-e normal,no-proc-macro`), `ui-macros` `taffy`/`slotmap` 0건, raw `wasm-release <= 1,231,127` B |
