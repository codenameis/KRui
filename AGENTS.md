# KRui Agent Guide

KRui는 **HTML/CSS 문법을 닮은 선언형 DSL(`.krui`)** 로 UI를 작성하는 순수 Rust GUI 프레임워크입니다.
상세 규약은 [`docs/AGENTS_DSL_AND_PATTERNS.md`](docs/AGENTS_DSL_AND_PATTERNS.md) · [`docs/AGENTS_WORKFLOW_AND_GATES.md`](docs/AGENTS_WORKFLOW_AND_GATES.md) · [`ARCHITECTURE.md`](ARCHITECTURE.md)에 분리되어 있습니다.

---

## 0. 제품 목표

| 우선순위 | 목표 |
|---|---|
| 1 | **IME 최우선**: 한/일/영 조합·변환·후보창 위치 OS 네이티브 수준 지원 |
| 2 | **낮은 진입 장벽**: HTML/CSS 기반 `.krui` 및 입문자 친화적 Rust API |
| 3 | **라이브 미리보기**: `krui serve`로 상태를 유지한 채 데스크탑/모바일 실기기 TCP 핫리로드 |
| 4 | **티어 구분 명시**: Primary Production(`krui-winit`, `krui-engine-host`), Experimental Preview(`krui-kms`, `krui-android-ffi`, `krui-web`, `iOS` 예정) |
| 5 | **고성능**: 정적 UI 유휴 0% CPU, 컴포지터 Fast-Path 0-relayout, 레이아웃 애니메이션 국소 dirty |
| 6 | **순수 CSS 호환 & 헤드리스 위젯**: `krui-css-engine`(`cssparser 0.38` + `taffy 0.15.1`, `#![forbid(unsafe_code)]`) 단일 CSS 소유 계층, `@tailwindcss/cli@4.3.5` 실측 일치율 **229/229 [100.0%]** |
| 7 | **Slim `#[state_holder]` 4계층 + 비동기/라우터 코어**: `View` ↔ `crates/ui` ↔ `features/<name>.rs` ↔ Slim `#[state_holder]`(`pub` ≤ 6 · `Service` ≤ 1) ↔ `Service`/`KruiValue`, Track 2, `tokio` 내장 비동기, Keep-Alive `Router` |

---

## 1. 절대 규칙 (Guardrails)

1. **`unsafe` 최소화**: 전 크레이트 `#![forbid(unsafe_code)]`. 유일한 예외는 `krui-android-ffi`뿐이며 `#![deny(unsafe_code)]`, 직접 `unsafe {}` 0줄, FFI `#[no_mangle]` ≤ 10개(`// SAFETY:` + 루트 `README.md` `## unsafe 목록` 기록).
2. **릴리즈 파서 부재**: `.krui`는 컴파일 타임에 정적 슬라이스(`StaticDocumentDesc`/`StaticNodeDesc`)로 컴파일되며, `preview` 인터프리터(`dev` 전용)도 동일 IR(`CompiledDocument`)을 사용합니다(`.kruitheme` 바이너리 테이블 로더만 예외).
3. **단일 CSS 소유 & 비차단 진단**: CSS 파싱·캐스케이드·변수는 `krui-css-engine` 단독 담당(실측 229/229). 미지원 선언은 W3C drop + `Diagnostic`, 마크업/바인딩 오류는 `CompileError`/`syn::Error`(패닉 금지). 공식 UI 킷(`krui-ui`)과 쇼케이스는 순수 엔진 `krui`와 분리합니다.
4. **매크로 위생**: 파일 쓰기(`std::fs::write`) 금지. 읽은 외부 파일(`.krui`/`.css`/형제 `state.rs`)은 모두 `include_bytes!`로 Cargo 변경 추적을 겁니다.
5. **2계층 Fast-Path 불변식**:
   - Tier-1(`transform` 2D/4×4 z=0 아핀 투영, `opacity`, 색상, `border-radius`, `border`, 선형 3-stop/방사형 2-stop 그라데이션, 다중/inset `box-shadow`): 0-relayout WGSL SDF 배칭(`backdrop-filter`/`filter`/그룹 `opacity`만 오프스크린).
   - Tier-2(레이아웃 애니메이션, `transition: all`, `var()`): 런타임에 실제 레이아웃 속성이 바뀔 때만 해당 노드를 Taffy dirty 처리하고 비차단 `CompileWarning`을 남깁니다. `transform`은 부모→자식 누적 후 렌더링과 히트테스트에 동일 행렬을 사용합니다.
6. **수명 관리**: 노드·Effect·애니메이션 드라이버는 소유 `Scope` 해제 시 함께 정리되며, 해제된 `NodeId` 접근은 무시/`None` 반환(패닉 금지).
7. **플랫폼 분리**: `krui-core`는 winit/wgpu 비의존. 내장 `tokio`는 `AsyncRuntimeMode`(`MultiThread`/`SingleWorkerKiosk`/`ExternalHandle`)로 제어하고 스코프 해제·패닉·취소 시 `Drop` 가드로 정리합니다.
8. **UI 스레드 블로킹 금지**: 서브프로세스·동기 I/O 금지(클립보드는 `arboard` 등 네이티브 API).
9. **가짜 기능 금지**: 스텁·더미 수치·가짜 캐시/최적화 금지. 실패하면 함께 실패하는 테스트가 있어야 완료입니다.
10. **순수 CSS & 에셋 원칙**: core/렌더러의 색상·인덱스·태그 특수 처리 금지. 다크/라이트·토큰은 순수 CSS 전담(`System`/`Light`/`Dark` 오버라이드만 Rust API 제공). 로컬/`data:`/SVG/`ttf/otf/woff2`/`local()` 기본 지원, 원격 `http(s)://`는 경고 폴백 + 호스트 `AssetLoader` 트레이트 분리.
11. **IME 구조**: `krui-core`가 `EditingState`·IME 상태 기계·키오스크용 두벌식 오토마타를 소유하고 플랫폼은 `TextInputHost`로 연결합니다. 조합 중 입력은 포커스 이동과 무관하게 `ime_target`으로 전달하며, 비밀번호 필드는 조합 비활성화/`InputKind::Password`를 사용합니다.
12. **통제된 성능 측정**: release 빌드·워밍업 후 중앙값/p99만 보고합니다.
13. **실기기 핫리로드 & 그래픽**: 가짜 뷰포트 없이 TCP 실기기 핫리로드. `<img>`·컴파일 타임 `<svg>`·`ExternalTexture` 슬롯을 사용합니다.

---

## 2. 클린 코드 · 설계 경계 · 린트 가드레일

- **동결 코어 & 소유권 경계**: 아키텍처 개편 중 `krui-core`, `krui-layout`, `krui-css-engine`, `krui-renderer`는 변경 0개 유지. `ViewTreeInner` 필드 ≤ 8개, `view_tree.rs`는 `pub mod static_ir;` 외 추가 `pub mod` 금지, 레거시 `mod.rs` 금지(`crates/ui/src/**/mod.rs` 0건 및 diff 범위 `view_tree.rs`/`features/<name>.rs` Rust 2018+ 파일 모듈 전환 완료; 미변경 레거시 `mod.rs` 전량 이관은 후속 웨이브).
- **이중 백엔드 공유**: `krui-core` ↔ `krui-web` 동일 상태 머신/제어흐름은 `krui-ui-types`의 `Sized` 정적 제네릭(`dyn` 금지)으로 단일 구현합니다.
- **Blast Radius Hard Stop**: 엔진 계층(`core`, `renderer`, `compiler`, `macros`, `preview`, `web-dom`, `style`, `layout`) 수정 시 **(a) 단일 서브시스템 ≥ 4파일, (b) 전체 ≥ 5파일, (c) ≥ 3크레이트 횡단**이면 수정 전 중단하고 ① 파일별 구조 사유, ② 아키텍처 대안, ③ 패스트패스/WASM 영향도를 브리핑해 승인을 받습니다.
- **모듈·가시성·크기**: 단방향 의존(`플랫폼/I/O → 도메인`), `utils`/`helpers`/`common.rs` 금지. `pub(crate)` 기본, 매크로 코드젠은 `::krui::__private::<crate>::*` 우선. **파일 ≤ 800줄, 함수 ≤ 100줄**.
- **타입·에러·린트 무결성**: 배타 `bool`/느슨한 `String` 대신 `enum`/newtype, `?`·`let ... else` 조기 반환. 프로덕션 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`/`dbg!` 금지. 단일 루트 `clippy.toml` + `[workspace.lints.clippy]` 임계값 완화 금지, `#[allow(...)]` 금지(`#[expect(clippy::..., reason = "...")]`만 허용), `#[ignore]` 테스트 우회 금지.

---

## 3. DSL v1 & 4. Slim `#[state_holder]` 요약 (상세: `docs/AGENTS_DSL_AND_PATTERNS.md`)

- **DSL v1**: HTML 태그 + `<style>` + 무따옴표 `{expr}` / 소문자 `on*` / `bind:value` / `class:`·`style:`·`use:`·`animate:flip` 디렉티브 + `<if>`/`<else-if>`/`<else>`/`<for key=...>`/`<empty>` + `Card.krui`/`#[component]` + `:where()`/`@scope`/`@layer` CSS.
- **Slim 4계층**: `View` → `crates/ui`(순수 부품, `Service`/`use_service` 금지) → `features/<name>.rs`(비공개 `mod state;`, 기존 미변경 슬라이스는 후속 이관) → `state.rs`(Slim `#[state_holder]`: `KruiBindingField` 6종·`pub` ≤ 6·비공개 `Service` ≤ 1, `#[derive(KruiValue)]` DTO 분리) → `services/`(순수 Rust `Future`/`Stream`, `!Send` `Signal` 보유 금지).
- **프리뷰/핫패치 & 트랙 2/비동기/라우터**: `PreviewDefault` + 일반 `impl pub fn(&self)` 정적 스캔 핫패치, Track 2 `#[krui_fn]`/`#[component]`, `Copy + !Send + !Sync` 비동기 4종(`AsyncQuery`/`AsyncCommand`/`AsyncWatch`/`AsyncSubscription`), Keep-Alive `Router<R>`/`Navigator<R>`/`<RouterOutlet>`.

---

## 5. 작업 루프 요약 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

1. **Propose**: 대상 크레이트·파일·데이터 흐름 선기술(비-아키텍처 수정은 1~3파일 이내).
2. **Probe**: `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1` 및 `fmt`/`clippy`(default, `preview`, `web-dom`, `wasm32`)/`cargo test --workspace`/`krui-web`/`cargo tree`/IME/120fps·누수·예산 게이트 실행.
3. **Compose**: 통과분 반영 및 회귀 테스트 고정(리뷰 시 자동 수정은 `Critical`/`High` 원인 파일 최소 diff로 제한).
4. **Self-Repair (Zero-Dependency, Default ON / Runtime Toggle)**: 기본값은 **ON**이며 개발 후 `cargo fmt`/`clippy`/`test`(`probe_krui.ps1`)와 함께 `PATH`의 스탠드얼론 `archgate scan . --diff --no-cache --format text`를 실행해 변경 파일의 `file:line` 경계 위반 및 `audit` 시그널을 자가 수리한 뒤 완료합니다(`archgate` 미설치 시 스킵). 작업 중간에 사용자가 끄고 진행하라고 지시하면 저장소 파일을 수정·생성하지 않고 `probe_krui.ps1 -SkipArchgate` 또는 `KRUI_ARCHGATE=0`(`off`/`false`)으로 스킵하며, 다시 켜면 기본 동작으로 복귀합니다(KRui 내 `boundaries.toml`·`.archgate/`·`.agents/hooks.json`·`justfile` 생성 금지).

---

## 6. 규칙 강제 매트릭스 (상세: `docs/AGENTS_WORKFLOW_AND_GATES.md`)

| 반복 실수 유형 | 강제 수단 | 핵심 불변식 |
|---|---|---|
| 가짜 통과 / 프록시 검증 | `tests/live_preview_component_gallery_e2e.rs`, `tests/css_compositor_transitions.rs` | 실제 `:root` CSS 교체 후 픽셀 diff·모션·`<if>` 재마운트 검증 |
| Rust 코드 CSS 토큰 덮어쓰기 | `apps/showcase/src/main.rs`, `tests/probe_and_bench_gates.rs`, `probe_krui.ps1` | `unstyled` + `kit.krui` + `[data-theme]` 순수 CSS 전용(`Color::rgb`·`set_theme` 금지) |
| `:root` 및 W3C CSS 정책 | `crates/compiler/src/stylesheet_tokens.rs`, `tests/css_compositor_transitions.rs` | 시스템/모션/커브 변수 검증 + W3C 선언 drop/`@supports` |
| 안전·파일/함수 크기 이탈 | `tests/probe_and_bench_gates.rs`, `probe_krui.ps1` | `#![forbid(unsafe_code)]`, 예외 2종 `unsafe {}` 0줄·≤ 10개, 파일 ≤ 800·함수 ≤ 100줄 |
| 핫패치 제어흐름/토큰 잔류 | `crates/preview/src/style_patch.rs`, `tests/css_compositor_transitions.rs` | 제어흐름 상태 보존 재마운트·Stylo 제거 토큰 재동기화 |
| 릴리즈 파서 유입 / Fast-Path 누수 | `probe_krui.ps1`, `cargo tree` | 릴리즈에 `krui-ui`/`compiler`/`preview` 미포함, 120fps relayout 0·전환 100회 누수 0 |
| Clippy · 패닉 · 잡동사니 모듈 | `Cargo.toml`, `clippy.toml`, `tests/probe_and_bench_gates.rs` | 단일 `clippy.toml`, 프로덕션 패닉·`#[allow]`·`utils/helpers/common.rs` 금지 |
| 문자열·색상·프리셋 하드코딩 | `tests/probe_and_bench_gates.rs`, `tests/anti_hardcode_lint_gate.rs`, `probe_krui.ps1` | Tier A 분기 0건, Tier B 신규 하드코딩 차단·양방향 축소 래칫 |
| `kiosk-spi` 공존 · 엔진 0-alloc | `krui-renderer --no-default-features`, `krui-kms`, `crates/engine-host` | GPU 크레이트 제외, `hx8357d` 사각형 분할, `DirtyFlagOnly` 0-alloc |
| 코어 비대화 · 레거시 `mod.rs` | `tests/probe_and_bench_gates.rs` | `ViewTreeInner` ≤ 8필드, `view_tree.rs` `static_ir`만 공개, `view_tree/mod.rs`·`ui/**/mod.rs` 0건 |
| Slim `#[state_holder]` 계층 위반 | 매크로 검증 + `tests/probe_and_bench_gates.rs` | `pub` ≤ 6·`Service` ≤ 1·6종 필드, 동결 코어 4개 변경 0개, 역참조 차단 |
