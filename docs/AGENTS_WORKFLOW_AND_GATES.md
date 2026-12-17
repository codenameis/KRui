# KRui 작업 루프 · 게이트 검증 상세 (`AGENTS.md` §5–§6 분리 문서)

> 루트 지침 요약은 [`../AGENTS.md`](../AGENTS.md)를 참조하세요.

---

## 5. 작업 루프 (Propose → Probe → Compose)

1. **Propose**: 바꿀 크레이트, **수정 예정 파일 목록(영향 반경)**, 그리고 데이터 흐름(DSL → IR → codegen/interpreter → ViewTree → Layout → PaintScene → Renderer)을 먼저 적습니다(비-아키텍처 수정은 원칙적 1~3개 소스 파일 이내).
2. **Probe**: `.agents/skills/krui-harness2-loop/scripts/probe_krui.ps1`를 실행합니다.
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings` (기본 및 `--features preview`)
   - `cargo clippy -p krui --no-default-features --features web-dom --lib -- -D warnings`
   - `cargo clippy -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm -- -D warnings`
   - `cargo clippy -p krui-showcase --target wasm32-unknown-unknown --no-default-features --features web-dom,web-gpu-3d --bin krui-showcase-wasm -- -D warnings`
   - `cargo test --workspace` 및 `cargo test -p krui-web`
   - 릴리즈 의존성 그래프에 `krui-compiler`가 없는지 `cargo tree`로 검사(문자열 검색 금지)
   - IME 시나리오 테스트: 한국어 조합, **조합 중 포커스 이동**, 일본어 변환과 Enter/Space, 영어, AltGr
   - 프레임 예산: 120프레임 애니메이션 동안 relayout 0회(애니메이션이 실제로 돌았는지도 확인). 텍스트 변경 시 relayout 정확히 1회. 화면 전환 100회 스트레스 후 **모든** 런타임 카운트(signal, subscriber, scope, poller, frame 콜백, Taffy 노드, 노드 slab)가 여유분 없이 같을 것
   - 통제된 release 성능 측정(워밍업 후 중앙값/p99)이 예산 안에 들 것
   - 예제 전체 헤드리스 다중 프레임 실행
   - (기본 ON·무종속·런타임 토글) 스탠드얼론 `archgate scan . --diff --no-cache --format text`(필요 시 전체 점검 `archgate scan . --no-cache --format text`; `archgate` 미설치 시 스킵하며 저장소 내부에 설정·캐시 파일을 쓰지 않음). 작업 중간에 끄려면 `probe_krui.ps1 -SkipArchgate` 또는 `$env:KRUI_ARCHGATE = "0"`(`off`/`false`) 사용
3. **Compose (Self-Repair)**: 기본 ON 상태에서 `cargo fmt`/`clippy`/`test` 및(설치·활성 시) `archgate scan . --diff --no-cache --format text`에서 지적된 변경 파일의 경계 위반·시그널 좌표를 자가 수리하고 게이트를 재실행한 뒤 통과분만 반영하며, 발견한 엣지 케이스는 회귀 테스트로 고정합니다. 사용자가 중간에 끄도록 지시한 경우 `-SkipArchgate` / `KRUI_ARCHGATE=0`으로 건너뛰고 다시 켜면 기본 동작으로 복귀합니다(KRui는 무종속 유지 — `.archgate/`·`boundaries.toml`·`justfile`·`.agents/hooks.json` 생성 금지).
4. **리뷰 시 수정 범위 제한**: 코드 리뷰 요청 시 자동 코드 수정은 재현 시나리오가 명확한 `Critical`/`High` 실제 버그에 한해 원인 파일 내부에서만 최소 diff로 수행합니다. `Medium`/`Low` 및 구조·가독성 개선(모듈 분리·함수 추출·리팩터링)은 보고서에 제안으로만 남기고 별도 요청 시에만 수행합니다.

---

## 6. 게이트 검증 항목 상세

| 반복 실수 유형 | 강제 수단 | 검증 대상 및 불변식 |
|---|---|---|
| 가짜 통과 / 프록시 검증 테스트 | 동작·E2E 테스트 (`tests/live_preview_component_gallery_e2e.rs`, `tests/css_compositor_transitions.rs`) | 주석·더미 변경 대신 실제 `:root` 모션/색상/트랜지션 CSS 교체 후 픽셀 diff·모션 보간·`<if>` 재마운트까지 검증 |
| Rust 코드에서 CSS 토큰 덮어쓰기 | 순수 CSS 전담 + 게이트 (`apps/showcase/src/main.rs`, `tests/probe_and_bench_gates.rs`, `probe_krui.ps1`) | `krui://preset/unstyled` + `pkg://krui-ui/kit.krui` + `[data-theme]` 순수 CSS 테마팩만 사용 (`set_theme`·`switch_theme_preset`·`set_app_tokens`·`Color::rgb` 금지) |
| 컴파일 타임 `:root` 및 CSS 전방 호환 정책 | 컴파일러 분류 검증 (`crates/compiler/src/stylesheet_tokens.rs`) + 회귀 테스트 (`tests/css_compositor_transitions.rs`) | 시스템·모션/커브/transform CSS 변수를 검증하고 W3C 선언 drop + 선택적 `strict` 린트 + `@supports` 전환 정책을 유지 |
| 하위 앱·브리지 안전·크기 규율 이탈 | 정적/위생 게이트 (`tests/probe_and_bench_gates.rs`, `probe_krui.ps1`) | 일반 `crates/`·`apps/`·`src/`·`tests/` `#![forbid(unsafe_code)]`, `android-ffi`·`stylo-bridge` `#![deny(unsafe_code)]`(0 `unsafe {}`, ≤ 10개), 파일 ≤ 800줄, 함수 ≤ 100줄 강제 |
| 핫패치 시 비활성 제어흐름/제거된 토큰 잔류 | 미리보기 패치 판별 (`crates/preview/src/style_patch.rs`, `crates/preview/src/lib.rs`) + E2E (`tests/css_compositor_transitions.rs`) | `<if>`/`<for>` 제어흐름 스타일 변경 시 상태 보존 재마운트, 스타일시트 패치 시 Stylo 캐스케이드·제거된 토큰 상태 재동기화 |
| 릴리즈 파서 유입 / Fast-Path 레이아웃 누수 | 의존성·런타임 게이트 (`probe_krui.ps1`, `cargo tree`) | 릴리즈 그래프에 `krui-ui`·`krui-compiler`·`krui-preview`·`lightningcss` 미포함, `StyloDamage` 기반 Fast-Path 120프레임 중 Taffy relayout 0회(레이아웃 트랙은 변경 노드만 dirty), 화면 전환 100회 누수 0 |
| 전역 Clippy · 패닉 · 복잡도 · 잡동사니 모듈 이탈 | 워크스페이스 린트 + 게이트 (`Cargo.toml` `[workspace.lints.clippy]`, 루트 `clippy.toml`, `tests/probe_and_bench_gates.rs`) | 단일 루트 `clippy.toml` + 전 크레이트 `[lints] workspace = true`, 프로덕션 `unwrap`/`expect`/`panic` `deny`, `#[allow]` 금지(`#[expect(..., reason = "...")]` 강제), 복잡도/줄수/중첩/bool 상한, `utils`/`helpers`/`common.rs` 금지 |
| 런타임 `if ==` / 문자열·색상·프리셋 하드코딩 | `syn` AST 래칫 + 게이트 (`tests/probe_and_bench_gates.rs`, `tests/anti_hardcode_lint_gate.rs`, `probe_krui.ps1`) | `crates/{core,layout,renderer,stylo-bridge,web-dom}/src`의 `Color::rgb/rgba`·`ThemePreset` 차단, Tier A(`renderer`/`layout`/`a11y`/`signals`/`android-ffi`) 문자열/`ThemePreset` 분기 0건, Tier B(`core`/`winit`/`patterns`) 신규 하드코딩 차단 및 기존 목록 양방향 축소 강제 |
| `kiosk-spi` 최저 티어 공존·부팅·부분 손상 게이트 | CPU 전용 피처 게이트 + `krui-kms` 모의 게이트 (`cargo check -p krui-renderer --no-default-features`, `cargo test -p krui-kms`, `crates/engine-host`) | `kiosk-spi` 빌드에서 `wgpu`/`naga`/`winit` 완전 제외, `hx8357d` 외접 사각형 분할 커밋 및 플러시 스레드 비블로킹, 엔진 `DirtyFlagOnly` 0-alloc 불변식 강제 |
| 코어 구조 비대화·과노출·레거시 `mod.rs` 회귀 | `syn` AST·구조 게이트 (`tests/probe_and_bench_gates.rs`) | `ViewTreeInner` 필드 ≤ 8개(조건부 포함), `view_tree.rs` `pub mod static_ir` 단독 허용, `view_tree/mod.rs`·`crates/ui/src/**/mod.rs` 0건 강제 |
| Slim `#[state_holder]` 비대화·계층 침범·수동 스폰 | 매크로 컴파일 체크 + 정적 게이트 (`tests/probe_and_bench_gates.rs`) | `KruiBindingField` 6종 화이트리스트, `pub` 필드 ≤ 6개, 비공개 `Service` ≤ 1개, `ReadSignal<T>` 읽기 전용 Props, `#[derive(KruiValue)]` 분리(레거시 `#[state_holder] impl`/`#[inject]`/`#[default]`/`#[state_holder(from)]` 금지), `features/*/state.rs` `spawn_tokio_task`·`crates/ui` `services`/`features`/`use_service`·`AppServices`·전역 God-Object 차단, 동결 코어 4개(`core`/`layout`/`stylo-bridge`/`renderer`) 변경 0개 |
