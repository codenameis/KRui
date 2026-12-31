# KRui Agent Guide

KRui는 **HTML/CSS 문법을 닮은 `.htmlx` + 동반 `.css` + `#[derive(Widget)]` / `#[derive(View)]`** 로 단방향 UI를 작성하는 순수 Rust GUI 프레임워크입니다.
상세 규약은 [`docs/AGENTS_DSL_AND_PATTERNS.md`](docs/AGENTS_DSL_AND_PATTERNS.md) · [`docs/AGENTS_WORKFLOW_AND_GATES.md`](docs/AGENTS_WORKFLOW_AND_GATES.md) · [`ARCHITECTURE.md`](ARCHITECTURE.md)에 분리되어 있습니다.

---

## 0. 제품 목표

| 우선순위 | 목표 |
|---|---|
| 1 | **IME 최우선**: 한/일/영 조합·변환·후보창 위치 OS 네이티브 수준 지원 (`Hangul2BulsikAutomaton` + `ime_target` 고정) |
| 2 | **낮은 진입 장벽**: HTML5 표준 태그 기반 `.htmlx` + 동반 `.css` + `ui`/`ui-macros` 단방향 컴포넌트 모델 |
| 3 | **이중 경계 계약**: `krui_ui_types::RetainedTreeBridge`(`krui-native::ViewTreeBridge` / `krui-web::WebDomTreeBridge`)와 `krui_host_api::HostedApp`(`krui-core::CoreApp` / `krui-native::NativeApp`)으로 프런트엔드와 호스트 셸 분리 |
| 4 | **티어 구분 명시**: Primary Production(`krui-winit`, `krui-engine-host`), Experimental Preview(`krui-kms`, `krui-android-ffi`, `krui-web`), Planned(`krui-shell-ios`), Sans-IO Controls(`krui-charts`, `krui-bevy`) |
| 5 | **고성능**: 정적 UI 유휴 0% CPU, Tier-1 컴포지터 Fast-Path 0-relayout, Tier-2 레이아웃 변경 국소 dirty |
| 6 | **순수 CSS & 레이아웃 단일 소유**: `krui-css-engine`(`cssparser` + 선택적 `layout` 모듈 `taffy 0.15`, `#![forbid(unsafe_code)]`) 단독 CSS 파싱·캐스케이드·변수·레이아웃 |
| 7 | **단방향 포트 & 비동기**: `Prop<T>` / `Emit<T>` / `Use<S>` / `Provide<S>` / `Job<C>` / `Async<T>`(`CancelFlag`) + `UiTurnDriver` 4단계 턴 루프 |

---

## 1. 절대 규칙 (Guardrails)

1. **`unsafe` 최소화 (ADR-0002)**: 전 크레이트 `#![forbid(unsafe_code)]`. 예외는 **sanctioned-unsafe 모바일 셸 2개**(`krui-android-ffi`, 계획 `krui-shell-ios`)뿐이며 `#![deny(unsafe_code)]`, 블록마다 `// SAFETY:` 필수, `unsafe {}` 블록 수 및 FFI `#[unsafe(no_mangle)]` 내보내기 상한(현행 `0`블록 / `7`내보내기, 상한 `0`/`10`)을 `probe_and_bench_gates.rs` AST 게이트로 강제합니다.
2. **컴파일 타임 `.htmlx`/`.css` 전개**: `ui-macros`는 형제 `<name>.htmlx` 및 선택적 `<name>.css`를 컴파일 타임에 전개하며 `include_bytes!`로 Cargo 변경 추적을 겁니다(파일 쓰기 `std::fs::write` 금지).
3. **단일 CSS 소유 & 비차단 진단**: CSS 파싱·캐스케이드·변수는 `krui-css-engine` 단독 담당합니다. 미지원 선언은 W3C drop + 진단, 마크업/포트/바인딩 오류는 `syn::Error`(패닉 금지)로 차단합니다.
4. **2계층 Fast-Path 불변식**:
   - Tier-1(`transform`, `opacity`, 색상, `border-radius`, `border`, 그라데이션, `box-shadow`): 0-relayout WGSL SDF 배칭(`backdrop-filter`/`filter`/그룹 `opacity`만 오프스크린).
   - Tier-2(레이아웃 속성 애니메이션): 실제 레이아웃 속성이 바뀔 때만 해당 노드를 Taffy dirty 처리합니다. `transform`은 부모→자식 누적 후 렌더링과 히트테스트에 동일 행렬을 사용합니다.
5. **수명 & 취소 관리**: 노드·Effect·애니메이션 드라이버는 소유 `Scope` 해제 시 정리되며, 해제된 `NodeId` 접근은 무시/`None` 반환(패닉 금지). `Job<C>` 재실행/언마운트 시 `CancelFlag`와 `AbortToken`을 즉시 취소합니다.
6. **플랫폼 분리 & Sans-IO 코어**: `krui-core`는 완전 Sans-IO(winit/wgpu/`tokio`/`std::fs`/`std::env`/`std::thread` 비의존)이며 비동기 실행기(`tokio`)와 에셋 로더(`krui-assets`)는 외부 진입점/`krui-native`에서 주입합니다. UI 스레드에서 서브프로세스·동기 I/O를 금지합니다.
7. **가짜 기능 금지**: 스텁·더미 수치·가짜 캐시/최적화 금지. 실패하면 함께 실패하는 테스트가 있어야 완료입니다.
8. **순수 CSS & 에셋 원칙**: `apps/showcase/src`·`crates/ui/src`에서 `Color::rgb`/`Color::rgba` 하드코딩 테마 덮어쓰기 금지. 다크/라이트·토큰은 순수 CSS 전담합니다.
9. **IME 구조**: `krui-core`가 `EditingState`·IME 상태 기계·`Hangul2BulsikAutomaton`을 소유하며 조합 중 포커스 이동에도 `ime_target`을 유지하고, 비밀번호 필드는 조합을 비활성화(`InputKind::Password`)합니다.
10. **통제된 성능 측정**: release 빌드·워밍업 후 중앙값/p99만 보고합니다.

---

## 2. 클린 코드 · 설계 경계 · 인지 가독성 가드레일

- **파일 상한 서킷 브레이커(`≤ 800`줄) & 과도한 슬라이싱 금지**: 파일 `≤ 800`줄(`tests/probe_and_bench_gates.rs` 기준)은 폭주 방지 상한선일 뿐 구형 `450`줄 같은 분할 목표가 아닙니다. `500`줄 미만의 응집된 단일 책임 모듈(상태 기계, 파서, 단일 렌더 패스, 단일 `match` 라우터)을 조기 분할하거나 `_part2`/`_aux`/`_ext`/`_ops`/`_wave*` 수평 조각 파일을 생성하는 행위를 금지합니다. 분할로 인해 형제 파일 간 상호 참조(`A <-> B` 순환)가 생기거나 `private` 필드를 `pub(crate)`로 열어야 한다면 단일 응집 모듈로 재병합(또는 순수 값 리프 모듈 하향 추출)하며, 인라인 `#[cfg(test)]` 때문에 총 800줄을 넘길 때만 시나리오 테스트를 `tests/`로 분리합니다.
- **Anti-God-Object & 얕은 통과 래퍼 금지**: `ViewTreeInner` 필드 `≤ 8`개(현행 7개), `view_tree.rs`는 `0 pub mod`를 유지합니다. 레거시 `mod.rs` 및 수평 역할 파일(`utils.rs`/`helpers.rs`/`common.rs`/`manager.rs`/`types.rs`/`errors.rs`) 금지. 직교 수명주기(영속 토폴로지, 일시적 포커스/IME, 비동기 I/O, 렌더 캐시)를 한 구조체에 몰아넣는 **God Struct(`10+` 직교 필드 / 만능 `&mut self`)**를 금지하고 응집된 하위 구조체와 좁은 필드 빌림(`&self.a, &mut self.b`)으로 분리합니다. 실질 불변식·권한 축소(`#[repr(transparent)]`)·크레이트 DIP·Orphan Rule 목적이 없는 **`3+`단계 1줄 통과 위임 체인** 및 `1:1` 복사 Config DTO를 금지합니다.
- **인지 가독성(Cognitive Clarity) & 선형 흐름**: 파일 상단에 공개 타입·진입점을 먼저 배치하고 핵심 로직 → 비공개 헬퍼 → `#[cfg(test)] mod tests` 순서로 읽히는 **Top-Down 배치**를 유지합니다. 함수 `≤ 120`줄 · 인지 복잡도 `≤ 20`(`clippy.toml` 상한; 일반 함수는 `20~80`줄 선형 흐름 권장) 내에서 1회용 마이크로 헬퍼 난도질(`helper_shattering`) 없이 위에서 아래로 읽히게 작성합니다.
- **크레이트 DAG & 린트 무결성**: 단방향 의존(`플랫폼/I/O → 도메인`), `krui-style`·`krui-signals` 및 서브시스템 간 순환 의존 금지, 기본 가시성 `private`(부모-자식 서브모듈은 `pub(super)`, 크레이트 내부 교차 경계만 최소 `pub(crate)`). `crates/*` 루트에 `[lints] workspace = true`(`clippy::disallowed_methods`/`disallowed_macros`/`await_holding_lock`/`await_holding_refcell_ref` 등)를 적용합니다. 프로덕션 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`/`unreachable!`/`dbg!` 금지, 에이전트의 임의 `clippy.toml` + `[workspace.lints.clippy]` 임계값 완화 금지, `#[allow(...)]`·Tier-1 `#[expect]` 금지, `#[ignore]` 테스트 우회 금지.

---

## 3. `.htmlx` + `Widget`/`View` 요약 (상세: `docs/AGENTS_DSL_AND_PATTERNS.md`)

- **`.htmlx` 템플릿**: HTML5 표준 태그 + 단일 루트 제약 + `{{ expr }}` 보간 + `:prop`/`:attr` 바인딩(`IntoHtmlAttr`) + `@click`/`@click.stop`/`@input`/`@change`/`@keydown`/`@focus`/`@blur`/`@submit`/`@reset` 이벤트 + `<template if>`/`<template else-if>`/`<template else>`/`<template each="item in items" key="item.id">`.
- **단방향 컴포넌트 포트**: 파일당 컴포넌트 1개(`const _: () = { ... };` 격리). `#[derive(Widget)]`(순수 UI 부품, `Use<S>`/`View` 중첩 금지)와 `#[derive(View)]`(서비스 주입 `Use<dyn Svc>` + `Job<Self>` + 중첩 `View` 및 자식용 `Prop<T>`/`Emit<T>` 허용; 단 루트 `View`로 `launch` 시 `Emit<T>` 선언 금지). `Prop<T>`(읽기 전용)·`Emit<T>`(상향 큐)는 sealed `PortAccessToken`으로 보호됩니다.
- **CSS 스코핑**: 동반 `.css`는 `ui-macros::css_scope`가 `@layer`/`@import` 구문형 규칙, `:is()/:where()/:not()/:has()`, `:host`, `data-host-c`/`data-tag` 기반 `::part()`를 스코핑해 외부 누수를 막습니다.
- **4단계 턴 루프**: `UiTurnDriver`가 `RetainedTreeBridge`(`ViewTreeBridge` / `WebDomTreeBridge`) 위에서 ① DOM 이벤트·완료 `Job` 적용 → ② 자식 `Emit` 드레인(상한 32회 초과 시 잔여 큐 정리) → ③ 변경 `Prop`/바인딩/키 리스트 diff → ④ 호스트 레이아웃·프레젠테이션 순으로 실행합니다.

---

## 4. 작업 루프 요약 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

1. **Propose**: 대상 크레이트·파일·실행 경로·의존성 방향을 먼저 기술합니다.
2. **Probe**: `cargo fmt --all -- --check`, 전체 및 피처 조합 `cargo clippy ... -- -D warnings`, `cargo check --workspace --all-features`, `cargo test --workspace`, `cargo test -p ui --no-default-features`, `cargo test -p krui-integration-tests --test architecture_dependency_gate`, `cargo test --doc --workspace`(로컬에 `archgate` 설치 시 무설치형 `archgate scan . --diff --no-cache --format text` 병행 가능, 저장소 내 설정/캐시 파일 생성 금지)를 실행합니다.
   - **선택적 정형 검증 (`just kani`)**: `#[cfg(kani)]` `#[kani::proof]` 하네스가 포함된 크레이트(예: sanctioned-unsafe 경계 래퍼, 핵심 산술·파서·상태 기계)를 수정한 경우 `just kani` 또는 `just kani-harness <name>`을 실행합니다(`cargo-kani` 미설치 시 `DEGRADED (tool missing): kani`로 보고하며 일상 Probe 차단 게이트에는 미포함; `#[cfg(kani)]` 도입 시 루트 `Cargo.toml`의 `[workspace.lints.rust]`에 `unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }` 등록 필요).
3. **Compose**: 통과분만 반영하고 결함은 회귀 테스트로 고정합니다.

---

## 5. 규칙 강제 매트릭스 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

| 반복 실수 유형 | 강제 수단 | 핵심 불변식 |
|---|---|---|
| `.htmlx` 문법·포트·계층 위반 | `crates/integration-tests/tests/htmlx_compile_fail_guards.rs` | 단일 루트, `key` 필수, `Prop`/`Emit` 타입·오타, `Widget` 내 `Use`/`View` 차단 |
| 단방향 턴·키 리스트·`Job` 취소 회귀 | `crates/integration-tests/tests/htmlx_showcase_e2e.rs`, `crates/integration-tests/tests/css_transitions_and_scoping_e2e.rs` | `Job` 취소(`CancelFlag`), 키 순서 변경 시 자식 상태 보존, 100회 순환 누수 0 |
| Tier-1 Fast-Path · CSS 스코핑 이탈 | `crates/integration-tests/tests/css_transitions_and_scoping_e2e.rs`, `crates/ui-macros/src/css_scope.rs` | `opacity`/`transform` 애니메이션(시간 기반) relayout 0회, `@layer`/`::part()`/`:has()` 격리 |
| IME 조합 · 시맨틱 폼 속성 회귀 | `crates/integration-tests/tests/ime_and_controls_e2e.rs` | 두벌식 조합/분해, 포커스 이동 중 `ime_target` 유지, 비밀번호 IME 차단, `type`/`placeholder`/`@focus`/`@blur` |
| `web-dom` 이중 백엔드 브리지 결함 | `crates/web-dom/tests/web_dom_tests.rs`, `crates/ui/tests/web_dom_bridge_e2e.rs` | `MockDomBackend` 반응형 바인딩, `WebDomTreeBridge` + `mount_with_bridge`/`flush_turn_with_bridge` 및 리스너 정리 |
| 하드코딩 색상·개발자 경로 | `crates/integration-tests/tests/anti_hardcode_lint_gate.rs` | `apps/showcase/src`·`crates/ui/src` `Color::rgb(a)` 0건, 프로덕션 개발자 경로 0건 |
| 안전·모듈 위생·코어 비대화 | `crates/integration-tests/tests/probe_and_bench_gates.rs`, `crates/integration-tests/tests/bench_and_lint_gates.rs` | `#![forbid(unsafe_code)]`(sanctioned-unsafe `android-ffi`/`shell-ios` 예외: 현행 `0 unsafe {}`·`<=10 #[unsafe(no_mangle)]`), `mod.rs`/`utils.rs` 0건, 파일 `<=800`줄, `ViewTreeInner` `<=8`필드 |
| Clippy · 순환 의존 · 린트 우회 | `Cargo.toml`, `clippy.toml` | Edition 2024, 전 크레이트 `[lints] workspace = true`, Tier-1 `#[expect]`·`#[allow]` 0건 |
| §4 의존 허용 목록 · 모듈 DAG · Sans-IO | `crates/integration-tests/tests/architecture_dependency_gate.rs` | `cargo metadata --no-deps` 기반 26개 크레이트 허용 간선(R4 이유 필수)·`publish = false`·전이 도달 금지(`Shells`/`host-api`/`renderer`/`scene`/`assets`/`ui`/`krui-web` -/-> `krui-signals`/`krui-ui-reactive`, `charts`/`bevy` Sans-IO 포함), 크레이트/형제 모듈 SCC 순환 0건, `krui-renderer` `std::env` 0건 |
| 변경 국소화(R1–R5) · 파사드 전용 재노출 | `crates/integration-tests/tests/change_locality_gate.rs` | 계약 enum wildcard 0건 + `DrawPrimitive` 파일 수 ratchet, 셸당 `HostInputEvent::` 생성 파일 1곳 (`winit`/`android-ffi` `input_translate.rs`, `kms` `evdev_input.rs`, `engine-host` `lib.rs`), 외부 엔진 단일 소유, 조각 접미사 금지·`_ops`/이력 테스트 ratchet, 중간 크레이트 `pub use krui_*` 0건 |
| WASM 의존성 발자국 · `ui-macros` 경량화 | `crates/integration-tests/tests/wasm_footprint_gate.rs`, `just targets` | `wasm32` 금지 크레이트 0건(`-e normal,no-proc-macro`), `ui-macros` `taffy`/`slotmap` 0건, raw `wasm-release <= 1,231,127` B |
| 선택적 정형 검증 (`unsafe` 래퍼·핵심 불변식) | `just kani`, `just kani-harness <name>` (선택 게이트) | `#[cfg(kani)]` `#[kani::proof]` 유계 모델 체킹, 루프 `#[kani::unwind(N)]` 명시 및 `kani::assume(...)` 프로덕션 가드 대조, `cargo-kani` 미설치 시 `DEGRADED (tool missing): kani` 보고 |

---

## 6. Antigravity 에이전트 · 규칙 · 스킬 매핑

- **자동 로드 규칙(`*.rs, Cargo.toml`)**: `.agents/rules/rust-invariants.md`
- **독립 적대적 코드 감사 서브에이전트 (Cold Source-Only)**: `.agents/agents/rust-ste-reviewer/agent.md` — 읽기 전용 소스/`git diff` 기반 감사만 수행합니다. 툴 앵커링 편향 방지를 위해 `archgate`·`cargo clippy`·`cargo test` 실행 및 하네스 아티팩트(`verified_receipt.json`, `scope_contract.json`, `audit_log.jsonl`, `baseline.json`) 조회를 금지하며, 기계적 Probe/게이트 실행 책임은 빌더·하네스 루프에 분리합니다.
- **전용 Rust 스킬**: `.agents/skills/rust-ste-builder`, `.agents/skills/rust-ste-reviewer`, `.agents/skills/rust-ste-harness`
