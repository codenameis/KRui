# KRui Agent Guide

KRui는 **HTML/CSS 문법을 닮은 `.htmlx` + 동반 `.css` + `#[derive(Widget)]` / `#[derive(View)]`** 로 단방향 UI를 작성하는 순수 Rust GUI 프레임워크입니다.
상세 규약은 [`docs/AGENTS_DSL_AND_PATTERNS.md`](docs/AGENTS_DSL_AND_PATTERNS.md) · [`docs/AGENTS_WORKFLOW_AND_GATES.md`](docs/AGENTS_WORKFLOW_AND_GATES.md) · [`ARCHITECTURE.md`](ARCHITECTURE.md)에 분리되어 있습니다.

---

## 0. 제품 목표

| 우선순위 | 목표 |
|---|---|
| 1 | **IME 최우선**: 한/일/영 조합·변환·후보창 위치 OS 네이티브 수준 지원 (`Hangul2BulsikAutomaton` + `ime_target` 고정) |
| 2 | **낮은 진입 장벽**: HTML5 표준 태그 기반 `.htmlx` + 동반 `.css` + `ui`/`ui-macros` 단방향 컴포넌트 모델 |
| 3 | **이중 백엔드**: `RetainedTreeBridge` 추상화를 통해 네이티브 `krui-core::ViewTree`(`ViewTreeBridge`)와 브라우저 `krui-web::WebDomTree`(`WebDomTreeBridge`) 양쪽 지원 |
| 4 | **티어 구분 명시**: Primary Production(`krui-winit`, `krui-engine-host`), Experimental Preview(`krui-kms`, `krui-android-ffi`, `krui-web`, `krui-bevy`) |
| 5 | **고성능**: 정적 UI 유휴 0% CPU, Tier-1 컴포지터 Fast-Path 0-relayout, Tier-2 레이아웃 변경 국소 dirty |
| 6 | **순수 CSS 단일 소유**: `krui-css-engine`(`cssparser` + `taffy 0.15`, `#![forbid(unsafe_code)]`) 단독 CSS 파싱·캐스케이드·변수·스코핑 |
| 7 | **단방향 포트 & 비동기**: `Prop<T>` / `Emit<T>` / `Use<S>` / `Provide<S>` / `Job<C>` / `Async<T>`(`CancelFlag`) + `UiTurnDriver` 4단계 턴 루프 |

---

## 1. 절대 규칙 (Guardrails)

1. **`unsafe` 최소화**: 전 크레이트 `#![forbid(unsafe_code)]`. 유일한 예외는 `krui-android-ffi`뿐이며 `#![deny(unsafe_code)]`, 직접 `unsafe {}` 0줄, FFI `#[no_mangle]` ≤ 10개(현행 7개, `// SAFETY:` 주석 필수).
2. **컴파일 타임 `.htmlx`/`.css` 전개**: `ui-macros`는 형제 `<name>.htmlx` 및 선택적 `<name>.css`를 컴파일 타임에 전개하며 `include_bytes!`로 Cargo 변경 추적을 겁니다(파일 쓰기 `std::fs::write` 금지).
3. **단일 CSS 소유 & 비차단 진단**: CSS 파싱·캐스케이드·변수는 `krui-css-engine` 단독 담당합니다. 미지원 선언은 W3C drop + 진단, 마크업/포트/바인딩 오류는 `syn::Error`(패닉 금지)로 차단합니다.
4. **2계층 Fast-Path 불변식**:
   - Tier-1(`transform`, `opacity`, 색상, `border-radius`, `border`, 그라데이션, `box-shadow`): 0-relayout WGSL SDF 배칭(`backdrop-filter`/`filter`/그룹 `opacity`만 오프스크린).
   - Tier-2(레이아웃 속성 애니메이션): 실제 레이아웃 속성이 바뀔 때만 해당 노드를 Taffy dirty 처리합니다. `transform`은 부모→자식 누적 후 렌더링과 히트테스트에 동일 행렬을 사용합니다.
5. **수명 & 취소 관리**: 노드·Effect·애니메이션 드라이버는 소유 `Scope` 해제 시 정리되며, 해제된 `NodeId` 접근은 무시/`None` 반환(패닉 금지). `Job<C>` 재실행/언마운트 시 `CancelFlag`와 `AbortToken`을 즉시 취소합니다.
6. **플랫폼 분리 & 무블로킹**: `krui-core`는 winit/wgpu 비의존이며 `tokio`는 `default`/`tokio` 피처로 선택 가능합니다. UI 스레드에서 서브프로세스·동기 I/O를 금지합니다.
7. **가짜 기능 금지**: 스텁·더미 수치·가짜 캐시/최적화 금지. 실패하면 함께 실패하는 테스트가 있어야 완료입니다.
8. **순수 CSS & 에셋 원칙**: `apps/showcase/src`·`crates/ui/src`에서 `Color::rgb`/`Color::rgba` 하드코딩 테마 덮어쓰기 금지. 다크/라이트·토큰은 순수 CSS 전담합니다.
9. **IME 구조**: `krui-core`가 `EditingState`·IME 상태 기계·`Hangul2BulsikAutomaton`을 소유하며 조합 중 포커스 이동에도 `ime_target`을 유지하고, 비밀번호 필드는 조합을 비활성화(`InputKind::Password`)합니다.
10. **통제된 성능 측정**: release 빌드·워밍업 후 중앙값/p99만 보고합니다.

---

## 2. 클린 코드 · 설계 경계 · 린트 가드레일

- **모듈 경계 & 비대화 방지**: `ViewTreeInner` 필드 ≤ 8개(현행 7개), `view_tree.rs`는 `pub mod static_ir;` 외 추가 `pub mod` 금지. 레거시 `mod.rs` 및 `utils.rs`/`helpers.rs`/`common.rs`/`manager.rs` 금지.
- **크레이트 DAG & 루트 린트**: `krui-style`·`krui-signals` 순환 의존 금지. `crates/*` 루트에 `clippy::disallowed_methods`/`disallowed_macros`/`await_holding_lock`/`await_holding_refcell_ref`를 적용합니다.
- **크기 & 린트 무결성**: 단방향 의존(`플랫폼/I/O → 도메인`), `pub(crate)` 기본. **파일 ≤ 800줄(신규/분할 프로덕션 ≤ 450줄 목표), 함수 ≤ 80줄**. 프로덕션 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`/`dbg!` 금지. 단일 루트 `clippy.toml` + `[workspace.lints.clippy]` 임계값 완화 금지, `#[allow(...)]` 금지, `#[ignore]` 테스트 우회 금지.

---

## 3. `.htmlx` + `Widget`/`View` 요약 (상세: `docs/AGENTS_DSL_AND_PATTERNS.md`)

- **`.htmlx` 템플릿**: HTML5 표준 태그 + 단일 루트 제약 + `{{ expr }}` 보간 + `:prop`/`:attr` 바인딩(`IntoHtmlAttr`) + `@click`/`@click.stop`/`@input`/`@change`/`@keydown`/`@focus`/`@blur`/`@submit`/`@reset` 이벤트 + `<template if>`/`<template else-if>`/`<template else>`/`<template each="item in items" key="item.id">`.
- **단방향 컴포넌트 포트**: 파일당 컴포넌트 1개(`const _: () = { ... };` 격리). `#[derive(Widget)]`(순수 UI 부품, `Use<S>`/`View` 중첩 금지)와 `#[derive(View)]`(서비스 주입 `Use<dyn Svc>` + `Job<Self>` 소유). `Prop<T>`(읽기 전용)·`Emit<T>`(상향 큐)는 sealed `PortAccessToken`으로 보호됩니다.
- **CSS 스코핑**: 동반 `.css`는 `ui-macros::css_scope`가 `@layer`/`@import` 구문형 규칙, `:is()/:where()/:not()/:has()`, `:host`, `data-host-c`/`data-tag` 기반 `::part()`를 스코핑해 외부 누수를 막습니다.
- **4단계 턴 루프**: `UiTurnDriver`가 `RetainedTreeBridge`(`ViewTreeBridge` / `WebDomTreeBridge`) 위에서 ① DOM 이벤트·완료 `Job` 적용 → ② 자식 `Emit` 드레인(상한 32회 초과 시 잔여 큐 정리) → ③ 변경 `Prop`/바인딩/키 리스트 diff → ④ 호스트 레이아웃·프레젠테이션 순으로 실행합니다.

---

## 4. 작업 루프 요약 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

1. **Propose**: 대상 크레이트·파일·실행 경로·의존성 방향을 먼저 기술합니다.
2. **Probe**: `cargo fmt --all -- --check`, 전체 및 피처 조합 `cargo clippy ... -- -D warnings`, `cargo test --workspace`, `cargo test -p ui --no-default-features --features web-dom`, `cargo test --doc --workspace`를 실행합니다.
3. **Compose**: 통과분만 반영하고 결함은 회귀 테스트로 고정합니다.

---

## 5. 규칙 강제 매트릭스 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

| 반복 실수 유형 | 강제 수단 | 핵심 불변식 |
|---|---|---|
| `.htmlx` 문법·포트·계층 위반 | `crates/integration-tests/tests/htmlx_compile_fail_guards.rs` | 단일 루트, `key` 필수, `Prop`/`Emit` 타입·오타, `Widget` 내 `Use`/`View` 차단 |
| 단방향 턴·키 리스트·`Job` 취소 회귀 | `tests/htmlx_showcase_e2e.rs`, `tests/css_transitions_and_scoping_e2e.rs` | `Job` 취소(`CancelFlag`), 키 순서 변경 시 자식 상태 보존, 100회 순환 누수 0 |
| Tier-1 Fast-Path · CSS 스코핑 이탈 | `tests/css_transitions_and_scoping_e2e.rs`, `crates/ui-macros/src/css_scope.rs` | 120프레임 `opacity`/`transform` relayout 0회, `@layer`/`::part()`/`:has()` 격리 |
| IME 조합 · 시맨틱 폼 속성 회귀 | `tests/ime_and_controls_e2e.rs` | 두벌식 조합/분해, 포커스 이동 중 `ime_target` 유지, 비밀번호 IME 차단, `type`/`placeholder`/`@focus`/`@blur` |
| `web-dom` 이중 백엔드 브리지 결함 | `crates/web-dom/tests/web_dom_tests.rs`, `crates/ui/tests/web_dom_bridge_e2e.rs` | `MockDomBackend` 반응형 바인딩, `mount_web`/`flush_turn_web`/`unmount_web` 및 리스너 정리 |
| 하드코딩 색상·개발자 경로 | `tests/anti_hardcode_lint_gate.rs` | `apps/showcase/src`·`crates/ui/src` `Color::rgb(a)` 0건, 프로덕션 개발자 경로 0건 |
| 안전·모듈 위생·코어 비대화 | `tests/probe_and_bench_gates.rs` | `#![forbid(unsafe_code)]`(`android-ffi` 예외 `0 unsafe {}`·`<=10 #[no_mangle]`), `mod.rs`/`utils.rs` 0건, 파일 `<=800`줄, `ViewTreeInner` `<=8`필드 |
| Clippy · 순환 의존 · 린트 우회 | `Cargo.toml`, `clippy.toml` | 전 크레이트 `[lints] workspace = true`, Tier-1 `#[expect]`·`#[allow]` 0건 |
