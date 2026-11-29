# KRui 순수 엔진(`krui`)과 공식 UI 킷(`krui-ui`) 완전 분리 설계

- **날짜**: 2026-11-29
- **상태**: 검토 준비 완료 (Builder Check 반영 완료 · 사용자 최종 승인 대기)
- **범위**: 단일 모노레포 내 `krui` 순수 엔진 정제, `crates/ui`(`package = "krui-ui"`) 신설, 범용 `pkg://` 크레이트 리졸버 및 `<link rel="krui-kit">` 도입, `apps/showcase`(`package = "krui-showcase"`) 일원화 및 테스트 마이그레이션

---

## 1. 의도 및 배경 (Intent & Why)

KRui는 순수 HTML/CSS 선언형 DSL, Stylo/Taffy 레이아웃, `wgpu`/`TinySkia` 렌더러, IME 코어를 제공하는 GUI 엔진이다. 현재는 47종 기본 컴포넌트 템플릿이 [crates/compiler/builtins/](../../crates/compiler/builtins/actions.krui)에 `include_str!`로 하드코딩되어 있고, 상태 컨트롤러(`DatePickerController`, `SnackbarController`, `VirtualKeyboardController`, `editor::*` 등)가 루트 크레이트의 [src/widgets/](../../src/widgets/mod.rs)에, Material 3 / Tailwind v4 CSS 테마가 [examples/component_gallery/views/themes/](../../examples/component_gallery/views/themes/material.css)에 분산되어 있다.

이 결합으로 인해:
1. 엔진(`krui`)만 쓰고 싶은 앱(게임/3D 툴, 산업용 HMI/오실로스코프, 자체 디자인 시스템)도 불필요한 위젯/빌트인 팩의 개념적·유지보수적 결합을 안게 된다.
2. Material/Tailwind 테마나 47종 컴포넌트를 외부 앱에서 크레이트 의존성만으로 재사용하기 어렵고, 반대로 유저가 자기 UI 킷을 만들어 배포/상속하기도 어렵다.
3. `crates/compiler/builtins/`가 컴파일러 바이너리 안에 고정되어 있어 `krui serve --panel` IDE LivePreview에서 47종 기본 컴포넌트 수정 시 실시간 핫리로드를 받을 수 없다.

따라서 **방향 1(완전 분리)** + **방안 A(범용 `pkg://` 크레이트 리졸버 + `<link rel="krui-kit">`)** 를 채택해, `krui`는 100% 순수 UI 엔진으로 남기고 `krui-ui`·향후 `krui-charts`·유저 커스텀 킷이 동일한 공개 메커니즘으로 플러그인/오버라이드되도록 설계한다.

---

## 2. 목표 / 비목표 / 안티목표

### 목표 (Goals)
- **`krui` 순수 엔진화**: `cargo tree -p krui -e normal,no-proc-macro` 결과에 `krui-ui`가 0건이며, 루트 크레이트에서 `src/widgets/`와 `crates/compiler/builtins/`를 완전히 제거한다.
- **`crates/ui` (`package = "krui-ui"`) 신설**: 47종 컴포넌트 `.krui` 템플릿, Material 3 / Tailwind v4 / MICL CSS 테마, 모든 헤드리스 위젯 컨트롤러(`DatePickerController`, `TimePickerController`, `CarouselController`, `SnackbarController`, `VirtualKeyboardController`, `editor::*`)를 `krui-ui`로 이관한다.
- **범용 `pkg://` + `<link rel="krui-kit">` 컴파일러/매크로/프리뷰 통합**: `krui-ui` 이름을 엔진/컴파일러에 하드코딩하지 않는 범용 리졸버를 `krui-compiler`에 추가해 `krui!`, `include_krui!`, `DevFileWatcher`, `krui serve --panel`(`VirtualBufferMap`)이 동일한 IR과 실시간 핫리로드를 공유하게 한다.
- **쇼케이스 일원화 (`apps/showcase`, `package = "krui-showcase"`)**: `examples/component_gallery`와 루트 `src/main.rs`·`src/bin/krui-showcase-wasm*`을 워크스페이스 멤버 `apps/showcase` 하나로 통합해 루트 `krui`가 `krui-ui`나 쇼케이스 코드를 전혀 의존하지 않게 한다.
- **폰트 자산 이관**: `Roboto-Variable.ttf`(`488,584 B`)와 `OFL.txt`를 `crates/ui/assets/fonts/`로 옮겨 `pkg://krui-ui/themes/material.css`가 어느 앱에서든 자립 동작하게 한다.
- **구조적 게이트 강제**: `probe_krui.ps1`과 `tests/probe_and_bench_gates.rs`로 `krui -> krui-ui` 역의존, `apps/` 라인·안전 규칙, 삭제된 `builtins`/`src/widgets` 복귀를 자동 차단한다.

### 비목표 (Non-Goals)
- `krui-ui`를 별도 Git 저장소/외부 크레이트로 분리하는 것 (1.0 이후 고려 대상).
- `krui-charts` 구현 (이번 설계에서는 `pkg://krui-charts/...`가 바로 동작할 수 있는 확장 경로만 확보).
- 쇼케이스 데모 전용 77개 SVG 아이콘(`apps/showcase/views/icons/` 및 `web/icons/svg/`)의 `krui-ui` 편입 (기존 `crates/compiler/builtins/` 내부 인라인 SVG 9개는 `crates/ui/components/`와 함께 `krui-ui`로 이동하고, 갤러리 전용 77종 아이콘은 `apps/showcase`에 유지).

### 안티목표 (Anti-Goals)
- `krui` 또는 `krui-compiler` 코드 내부에 `"krui-ui"` 패키지명·특정 테마명·optional feature 특혜 분기를 하드코딩하는 것.
- `krui-compiler` 내부에서 `cargo metadata` 등 서브프로세스를 실행해 빌드 시간·샌드박스 안정성·LivePreview 지연을 유발하는 것 (`AGENTS.md` 규칙 #8).
- 47종 컴포넌트의 M3 레퍼런스 정합(1.00px 허용오차), 120Hz zero-relayout Fast-Path, 매크로-프리뷰 IR 동치성, 최적화된 WASM 용량을 훼손하는 것.

---

## 3. 제약 사항 (Constraints)

- **Workspace Guardrails (`AGENTS.md`)**:
  - 모든 관련 크레이트 `#![forbid(unsafe_code)]` 및 `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` 유지.
  - 파일 `<= 500`줄(하드 `560`), 함수 `<= 60`줄(하드 `80`), `utils.rs`/`helpers.rs`/`common.rs` 금지.
  - 매크로는 파일 쓰기 금지, 빌드 시 읽은 모든 `.krui`/`.css`/에셋 경로를 `include_bytes!`로 Cargo에 등록 (`AGENTS.md` 규칙 #4).
  - 릴리즈 바이너리의 일반 의존성 그래프에 `krui-compiler`, `krui-preview` 미포함 유지.
- **호환성 범위**:
  - 루트 크레이트 `krui`는 `krui-ui`를 `[dependencies]`에 두지 않으며, `src/widgets/*` 재수출도 제거한다(쇼케이스·테스트·사용자 앱은 `krui_ui::*` 사용).
  - 반면 순수 IME 코어(`Hangul2BulsikAutomaton`, `HangulStep`, `EditingState`, `ImeState`, `TextInputHost`)는 기존처럼 `krui::*`와 `krui_core::*`에서 계속 재수출한다.

---

## 4. 검토한 접근 방식 (Approaches)

1. **방안 A (선택됨) — 범용 `pkg://` 크레이트 리졸버 + `<link rel="krui-kit">` + 완전 독립 `crates/ui`**:
   - `.krui` 안에서 `<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />`와 `<link rel="stylesheet" href="pkg://krui-ui/themes/material.css" />`를 표준 `<link>`로 선언한다.
   - `krui-compiler`는 워크스페이스/의존성/락파일을 파일 기반 TOML로 탐색해 `pkg://<crate>/<path>`를 실제 파일 경로로 해석한다.
   - **장점**: 엔진-UI 완전 단방향 의존성(`krui-ui -> krui`), 다중 킷(`krui-ui` + `krui-charts` + 유저 킷) 동시 조합, 로컬 파일 오버라이드, IDE LivePreview(`VirtualBufferMap`) 실시간 핫패치 모두 동일 메커니즘으로 해결.
   - **비용**: `krui-compiler`에 파일 기반 `pkg://` 리졸버(~150~200줄)와 kit 지연 인덱서(~180줄) 추가.
2. **방안 B — `krui-ui` 전용 매크로 또는 CLI 소스 복사 (`krui add ui`)**:
   - 전용 매크로는 `krui-ui` + `krui-charts` 혼용이 어렵고, 복사 방식은 크레이트 단위 버전 업데이트·IDE 공유가 약하다. (기각)
3. **방안 C — `krui-compiler` optional feature + 데이터 크레이트 브리지**:
   - 공식 `krui-ui`만 컴파일러 특혜를 받게 되어 유저 커스텀 킷이나 `krui-charts`에 동일한 확장/상속 구조를 제공할 수 없다. (기각)

---

## 5. 사용자 확정 결정 사항 & 아키텍트 결정 사항 (`[설계자 결정]`)

### 사용자 확정 결정
1. **방향 1 (완전 분리)**: `krui`는 HTML/CSS/Signal/Renderer/IME 순수 엔진만 유지하고, 47종 `.krui` 컴포넌트, Material/Tailwind CSS, `src/widgets/*` 컨트롤러 전부를 `krui-ui`로 이동한다.
2. **방안 A (`pkg://`)**: 컴파일러 내장 특혜 없이 범용 `pkg://<crate>/<path>` + `<link rel="krui-kit">` 구조를 채택하고, IDE LivePreview와의 동치성을 보장한다.
3. **`VirtualKeyboardController` 통합 이동**: 화면 버튼용 `VirtualKeyboardController`는 나머지 위젯 컨트롤러와 함께 `krui-ui`로 이동하고, 순수 IME 오토마타 코어(`Hangul2BulsikAutomaton`, `HangulStep`)만 엔진에 둔다.
4. **쇼케이스 일원화 (`1-A`)**: `examples/component_gallery/` 전체와 `krui-showcase`/`krui-showcase-wasm`을 `apps/showcase`(`package = "krui-showcase"`) 하나로 통합하고, 루트 `[[example]] component_gallery`는 퇴역시킨다.
5. **Roboto 폰트 `krui-ui` 내장 (`2-A`)**: `Roboto-Variable.ttf`와 `OFL.txt`를 `crates/ui/assets/fonts/`로 이관해 `crates/ui/themes/material.css`가 상대 경로(`../assets/fonts/Roboto-Variable.ttf`)로 직접 임베드하도록 한다.

### `[설계자 결정]` 1 — `krui-ui`의 플랫폼 중립 의존성, `Hangul2BulsikAutomaton` 및 `Registry`/`Value` 배치 (Builder Check 1번 해소)
- **문제 1 (IME 오토마타)**: `VirtualKeyboardController`가 `Hangul2BulsikAutomaton` 때문에 `krui-core`에 의존하면 `native-engine`과 배타적인 `web-dom` WASM 빌드에서 `krui-ui`를 사용할 수 없다.
- **문제 2 (Cargo `preview` 피처 통합 충돌)**: 루트 `krui`의 `[dev-dependencies]`에 `krui-ui`가 있거나 워크스페이스에서 `-p krui --features preview`를 실행하면, `krui-macros/preview` 피처가 `krui-ui`에도 통합되어 `#[controller]` / `#[view_model]`가 `Registry` 구현을 생성한다. 만약 `crates/ui`의 `preview` 피처(`dep:krui-core`)가 별도 활성화되지 않으면 컴파일 에러가 발생한다(외부 앱이 `krui/preview`만 켜고 `krui-ui/preview`를 빠뜨릴 때도 동일).
- **결정**:
  1. `Hangul2BulsikAutomaton` / `HangulStep` (`crates/core/src/view_tree/ime/hangul_automaton.rs`)을 플랫폼 중립 크레이트 **`krui-ui-types`**(`crates/ui-types/src/hangul_automaton.rs`)로 이동하고 `krui-core`와 `krui`에서 동일하게 `pub use` 재수출한다.
  2. `crates/core/src/registry.rs` + `conversions.rs` (`Value`, `DynSignal`, `Registry`, `ScopeRegistry`, `CallError`, `DynCommand`, `DynInputHandler`, `IntoRegistryValue`, `TryFromRegistryValue`, `RegistryFieldExt`, `RegistryFieldFallback`, `RegistryMethodDispatchFallback`, `ScopeFieldProbe`) 역시 **`krui-ui-types`**(`crates/ui-types/src/registry/`, `#[features] preview = []`)로 이동하고 `krui-core`·`krui`에서 재수출한다. (해당 코드는 이미 `krui-signals`와 `krui-ui-types`의 타입만 사용하며 `krui-core` 내부 구현에 의존하지 않는다.)
  3. `crates/core`와 `crates/patterns`의 `preview` 피처는 `dep:krui-core` 없이 `"krui-ui-types/preview"`를 활성화한다.
  4. `crates/ui` (`package = "krui-ui"`)는 `[dependencies]`에 `krui-signals`, `krui-patterns`, `krui-style`, `krui-ui-types`만 두고 `dep:krui-core`를 갖지 않으며, `crates/ui/src/lib.rs`에 **무조건(unconditional)** `#[doc(hidden)] mod krui { pub use krui_signals::{Computed, Signal}; pub use krui_ui_types::*; }` 심(shim)을 둔다.
- **효과**: 어느 패키지에서든 `krui/preview`가 켜져 `krui-macros/preview`가 통합되면 Cargo가 `krui-ui-types/preview`도 함께 통합하므로 `krui-ui`는 사용자가 `krui-ui/preview`를 명시하지 않아도 항상 깔끔하게 컴파일된다. 또한 Desktop, Kiosk, Android, **Web WASM(`web-dom`)** 전 타깃에서 피처 충돌 0건이 보장된다.

### `[설계자 결정]` 2 — 패키지 구조 및 쇼케이스 일원화 (`apps/showcase`)
- **결정**:
  1. 루트 `Cargo.toml`(`package = "krui"`)은 **순수 엔진 라이브러리 + `krui-bench` 바이너리**만 소유하고, `[dependencies]`에서 UI 킷을 완전히 제거하며 `build.rs`와 `[[example]] component_gallery`도 제거한다. (`krui-ui = { workspace = true }`는 루트 `[dev-dependencies]`에 남아 UI 킷 연동 통합 테스트에서 사용한다.)
  2. 새 워크스페이스 멤버 **`apps/showcase`**(`package = "krui-showcase"`)로 기존 쇼케이스 전체를 이관한다:
     - 바이너리: `apps/showcase/src/main.rs`(`krui-showcase`), `apps/showcase/src/bin/krui-showcase-wasm.rs` + `wasm_showcase/*`(`krui-showcase-wasm`), Windows 아이콘용 `apps/showcase/build.rs` + `assets/krui_icon.ico`.
     - 갤러리 소스/뷰: 기존 `examples/component_gallery/{controller,viewport3d,desktop_tray.rs,geometry_gates.rs,interaction_gates.rs,runner.rs,screenshots.rs,views,reference,tools}` → `apps/showcase/...` (`include_krui!("views/component_gallery.krui")`가 `CARGO_MANIFEST_DIR = apps/showcase`와 1:1 일치).
     - `apps/showcase/Cargo.toml`이 `krui`, `krui-ui`, `preview = ["krui/preview", "krui-patterns/preview", "krui-ui/preview"]`를 선언하고, 쇼케이스 전용 통합 테스트(`live_preview_component_gallery_e2e.rs`, `gallery_studio_canvas_and_3d.rs`, `component_gallery_interactions.rs`)는 `apps/showcase/tests/`로 이동한다.
  3. **`crates/ui`** (`package = "krui-ui"`) 신설 및 워크스페이스 편입:
     - `crates/ui/Cargo.toml`, `src/lib.rs`, `src/widgets/*` (기존 `src/widgets/*` 전량 이관 + `#[forbid(unsafe_code)]`, 500/60 규칙 준수)
     - `crates/ui/kit.krui` (6개 팩 진입점)
     - `crates/ui/components/actions_base.css` + `{actions,communication,containment,navigation,selection,text_inputs}.krui`
     - `crates/ui/themes/{material.css,tailwind.css,micl.css}`
     - `crates/ui/assets/fonts/{Roboto-Variable.ttf,OFL.txt}` (`material.css`의 `@font-face`는 `url("../assets/fonts/Roboto-Variable.ttf")`로 갱신)
  4. `crates/cli` (`krui serve`): `default_krui_path_for_target(None)`을 `apps/showcase/views/component_gallery.krui`로, 기본 타깃 빌드(`example == None && app == None`)를 `-p krui-showcase --bin krui-showcase`로 갱신한다. (참고: 루트 `examples/` 정리 내용은 `AGENTS.md`·`README.md` 안내도 동기화한다.)

### `[설계자 결정]` 3 — 범용 `pkg://<crate>/<rel-path>` 파일 기반 리졸버 (`krui-compiler`)
- **문법 및 보안 규칙 (`crates/compiler/src/pkg_resolver.rs`)**:
  - `href`가 `"pkg://"`로 시작하면 `<crate-name>/<rel-path>`로 파싱한다 (`/` 앞이 크레이트 이름, 뒤가 상대 경로).
  - 빈 크레이트 이름, 빈 상대 경로, 선행 `/`, `..` 경로 세그먼트, `\0` 바이트는 즉시 `CompileError`로 거부한다.
  - 최종 해석된 경로는 `canonicalize`(또는 `VirtualBufferMap` 매칭) 후 해당 크레이트 루트 디렉터리(`crate_root`) 내부인지 검증해 심볼릭 링크 탈출을 차단한다.
  - 크레이트 이름 매칭 시 Cargo 관례에 따라 하이픈(`-`)과 언더스코어(`_`)를 정규화(`krui-ui` == `krui_ui`)하여 비교한다.
- **크레이트 루트 해석 순서 (서브프로세스 0개, 워크스페이스 `toml` 크레이트 사용)**:
  1. 시작 디렉터리 앵커 결정: `krui_path.and_then(|p| p.parent())` → 없으면 `std::env::var_os("CARGO_MANIFEST_DIR")` → 없으면 `std::env::current_dir()`. (이로써 인라인 `krui!(r#"<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />..."#)`도 동일하게 동작한다.)
  2. 가장 가까운 `Cargo.toml`을 상위로 탐색하며 해당 크레이트의 `path` 의존성을 찾는다:
     - `[dependencies]` / `[dev-dependencies]`의 키 또는 `package = "..."` 필드가 `<crate-name>`과 일치하고 `path`가 있으면 `toml_dir.join(path)`를 반환.
  3. 같은 `Cargo.toml` 또는 상위 워크스페이스 `Cargo.toml`(`Contains [workspace]`)에서 탐색:
     - `[workspace.dependencies]`의 `<crate-name>.path` 일치 시 반환.
     - `[workspace].members` 경로들(간단한 glob `crates/*`, `apps/*`, `examples/*` 및 직접 경로 지원)의 `<member>/Cargo.toml` `[package].name` 일치 시 반환.
  4. 외부 레지스트리(crates.io/Git) 캐시 폴백 (외부 사용자 프로젝트가 `krui-ui = "0.x"`로 설치한 경우 대비):
     - 인접 `Cargo.lock`에서 `[[package]] name == <crate-name>`의 `version`을 읽고, `$CARGO_HOME/registry/src/*/<crate-name>-<version>/`(또는 `$HOME/.cargo/registry/src/...`)를 조회한다.
  5. 해석된 경로는 모두 `read_text_with_virtual`로 읽어 IDE `VirtualBufferMap`(저장 전 버퍼)가 `crates/ui/components/*.krui`나 `crates/ui/themes/*.css`에도 즉시 적용되게 한다.
- **적용 대상**: `<link rel="stylesheet" href="pkg://..." />`, `<link rel="krui-kit" href="pkg://..." />`, CSS 내부 `@import "pkg://..."` 등 링크 리소스 경로, 그리고 `.krui` 컴포넌트 내부 정적/동적 `<svg src="pkg://..." />`는 추후 확장 여지를 두되 1차에서는 `pkg://` `<link>`(`stylesheet`, `krui-kit`)에 집중한다.

### `[설계자 결정]` 4 — `<link rel="krui-kit">` 온디맨드 로딩, CSS 스코핑, 공용 팩 스타일 (Builder Check 2번 해소)
1. **`html_lexer.rs` 확장**: `<link rel="...">` 허용 목록에 `krui-kit`(대소문자 무시)을 추가해 `(href, rel_kind, offset)`으로 분리 수집한다. (`stylesheet`, `krui-preset`, `krui-kit` 3종)
2. **`kit.krui` 매니페스트 조합**:
   - `crates/ui/kit.krui`는 6개 팩 파일(`components/actions.krui` .. `text_inputs.krui`)을 `<link rel="krui-kit" href="components/..." />`로 나열하는 순수 선언 파일이다.
   - `krui-kit` 로딩은 재귀 깊이 상한(`MAX_KIT_DEPTH = 4`)과 방문 경로 집합으로 순환 링크를 차단한다.
   - `<link rel="krui-kit">`가 가리키는 파일 자체도 `external_component_paths`에 기록되어 **`DevFileWatcher` / `krui serve` / `include_bytes!`**가 키트 파일 변경을 자동 감지한다.
3. **CSS 스코핑 규격 (`<template>` 외부 vs 내부 구분) 및 캐스케이드 순서 보존**:
   - `krui-kit` 팩 파일 내 `<template>` **바깥**의 최상위 `<style>` 블록과 팩 내부 `<link rel="stylesheet" href="...">`는 기존 `builtins.rs`와 100% 동일하게 **비-스코프(`comp_scope = None`) `@layer component { ... }`** 로 `collector.component_sheets`에 등록한다 (`data-krui-scope` 속성 미부착, `:where([data-krui-scope~="..."])` 미변환).
   - 반면 `<template name="Foo">` **내부**에 직접 포함된 `<style>`만 기존과 같이 `comp_scope = Some("Foo")`로 스코핑한다.
   - **왜 비-스코프 `@layer component`인가**: `Dialog`, `DatePicker`, `TimePicker`, `Carousel`, `Snackbar`, `SearchBar` 등이 `.krui-ui-btn`을 직접 렌더하고 `material.css`/`tailwind.css`도 `.krui-ui-btn`을 재정의하므로, 기존 `builtins.rs`와 동일한 IR/CSS 구조를 유지해야 M3 1.00px 지오메트리와 `0` relayout 테마 전환이 100% 유지된다.
   - 지연 팩 로딩 시 `kit.krui` 인덱싱 단계에서는 `stylesheet`와 최상위 `<style>` 적용을 보류했다가, 해당 팩의 컴포넌트가 최초 1회 인스턴스화될 때 `collector.component_sheets`에 삽입하고(이후 `author_sheets`가 뒤따름), 동일 `external_css_paths`는 중복 삽입하지 않는다.
4. **팩 간 공용 스타일 분리 (`actions_base.css`, 하드코딩 0건)**:
   - 기존 `builtins.rs`가 하드코딩하던 “다른 팩 로드 시 `actions.krui` 강제 선로드”를 없애기 위해, 공용 버튼·세그먼트 CSS(`.krui-ui-btn*`, `.krui-ui-seg-*`)를 `crates/ui/components/actions_base.css`로 추출하고 `actions.krui`, `communication.krui`, `containment.krui`, `selection.krui`, `text_inputs.krui` 상단에 `<link rel="stylesheet" href="actions_base.css" />`를 선언한다.
   - `<Button>`을 쓰지 않고 `<Dialog>`나 `<DatePicker>`만 쓰는 앱도 온디맨드로 `actions_base.css` 1회만 `@layer component`에 로드되어 버튼 스타일이 정상 적용된다.
5. **컴포넌트 해석 우선순위 (`ComponentExpander`)**:
   - 1순위: 현재 파일 내 인라인 `<template name="X">`
   - 2순위: 로컬 파일 (`X.krui`, `components/X.krui`, `icons/X.krui`) — **`krui-ui`의 `<Button>`을 로컬 파일로 오버라이드 가능**
   - 3순위: `<link rel="krui-kit">`로 등록된 키트 템플릿 (**나중에 선언된 `krui-kit`이 앞선 키트를 덮어씀**, 예: 유저 커스텀 키트가 `krui-ui` 뒤에 선언되어 `<Button>`만 재정의/확장 가능)
6. **에러 메시지 개선**: `<Button>` 등을 키트 링크 없이 썼을 때 `Unknown component \`<Button>\` (define \`<template name="Button">\`, add \`components/Button.krui\`, or link \`<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />\`)`로 친절히 안내한다.

### `[설계자 결정]` 5 — 테스트·예제·게이트 마이그레이션
- `apps/showcase/views/component_gallery.krui` 최상단에 아래 선언을 두고 테마 경로를 `pkg://krui-ui/themes/...`로 교체한다:
  ```html
  <link rel="krui-preset" href="krui://preset/unstyled" />
  <link rel="krui-kit" href="pkg://krui-ui/kit.krui" />
  <link rel="stylesheet" href="pkg://krui-ui/themes/material.css" />
  <link rel="stylesheet" href="pkg://krui-ui/themes/tailwind.css" />
  <link rel="stylesheet" href="pkg://krui-ui/themes/micl.css" />
  ```
- 모든 컨트롤러/테스트의 `use krui::*;` 옆에 위젯 컨트롤러용 `use krui_ui::*;`를 추가하고, `Roboto-Variable.ttf`/`OFL.txt` → `crates/ui/assets/fonts/`, `themes/*` → `crates/ui/themes/`로 중복 없이 이동한다.
- `<Button>`, `<Card>`, `<DatePicker>` 등 UI 킷 컴포넌트를 사용하는 테스트는 `<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />` 및 `crates/ui/...` / `apps/showcase/...` 경로(`tests/typography_metrics_and_ime_alignment.rs`의 `ROBOTO_TTF_PATH` 포함)로 갱신하고, 쇼케이스 전용 E2E 테스트 3종은 `apps/showcase/tests/`로 이관한다.
- **`probe_krui.ps1` & `tests/probe_and_bench_gates.rs` 강화**:
  - `cargo tree -p krui -e normal,no-proc-macro -i krui-ui`가 반드시 실패(미포함)해야 통과.
  - `cargo clippy --no-default-features --features web-dom -p krui --lib -- -D warnings` 및 `cargo clippy -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm -- -D warnings` 통과, `probe_krui.ps1` 헤드리스 게이트는 `cargo run --quiet -p krui-showcase --bin krui-showcase -- --headless`로 단일화.
  - `crates/ui` 및 `apps/showcase`(`apps/` 디렉터리 순회 추가)에 `#![forbid(unsafe_code)]`, 파일 `<= 500`줄 / 함수 `<= 60`줄 게이트 자동 적용.

---

## 6. 구현자에게 위임된 사항 (Left to the Builder)

- `crates/compiler/src/pkg_resolver.rs`와 `crates/compiler/src/kit_loader.rs`(또는 `components.rs` 하위 모듈)의 세부 함수 분리 및 500줄/60줄 budget 맞춤 분할.
- `crates/ui/src/` 내부 모듈 구조(`widgets/*` 이관 파일명 및 재수출 목록 정리).
- `pkg://` 단위 테스트 및 `krui` 순수 엔진(키트 미사용) 최소 컴파일/WASM 테스트 케이스 구성.
