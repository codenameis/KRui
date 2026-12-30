# KRui 현황 · 사용성 진단 · Frust 비교 및 향후 방향성 브리프

> **작성일**: 2026-12-01  
> **목적**: 코어 엔진을 수정하지 않은 현재 시점에서 KRui의 완료된 아키텍처, 사용성 문제(중구난방·HTML 스타일 깨짐), 현재 사용 가능한 개발 패턴, `frust-main`과의 비교, 그리고 지속/모바일 확장 시의 전략적 고민을 다른 AI와 편하게 검토·토론할 수 있도록 한 문서로 정리함.

---

## 1. KRui 현재까지 완료된 아키텍처 요약

### 1.1 핵심 철학과 파이프라인
KRui는 **웹뷰 없이 순수 Rust로 동작하는 HTML/CSS 선언형 GUI 프레임워크**입니다(MIT / Apache-2.0).

```text
.krui (HTML + <style>/외부 CSS + {expr})
  │  [컴파일 타임: krui-compiler + krui-macros]
  ▼
Slim DOM IR (`CompiledDocument`) / `StaticDocumentDesc`
  │  (릴리즈 빌드에는 HTML 파서 · 프리뷰 인터프리터 · lightningcss 미포함)
  ▼
ViewTree (`krui-core`) ◀── Fine-grained Signals (`krui-signals`, glitch-free batch, FrameClock, tokio)
  │
  ├── CSS 단일 소유 계층: `krui-stylo-bridge` (`stylo 0.22.0` + `stylo_taffy`)
  ├── 레이아웃: `krui-layout` (`taffy 0.15.1` Flexbox / Grid / Block)
  ├── 텍스트/IME: `krui-text` (`cosmic-text 0.12`, BiDi, CJK) + `krui-core` OS-owned IME 핀닝 & 두벌식 오토마타
  ├── 접근성: `krui-a11y` (`accesskit 0.17`)
  ▼
PaintScene (`krui-core`) ──▶ `krui-renderer` (`wgpu` GPU SDF/Kawase Blur + `tiny-skia` CPU 폴백)
  ▼
플랫폼 호스트 (`krui-winit`, `krui-engine-host`, `krui-bevy`, `krui-kms`, `krui-android-ffi`, `krui-web`)
```

### 1.2 워크스페이스 구성 (총 23개 패키지)

| 분류 | 크레이트 / 앱 | 역할 및 현재 완료 상태 |
|---|---|---|
| **파사드** | `krui` (루트) | 공개 API 통합 파사드, `HttpAssetLoader`, `krui-bench` |
| **반응형 & 패턴** | `krui-signals`, `krui-patterns` | 세션 격리 `Signal`/`Computed`/`Effect`/`Scope`, `FrameClock`, 내장 `tokio` 브리지 / `#[view_model]`, `Command`, `InputCommand`, `#[controller]`, `Store<State, Msg>`, `Effects<Msg>` |
| **컴파일러 & 매크로** | `krui-compiler`, `krui-macros` | 빌드 타임 HTML·컴포넌트(`<slot>`)·`<svg>`·`{expr}` 파서, `krui!`, `include_krui!`, 정적 IR 코드젠 |
| **CSS & 레이아웃** | `krui-style`, `krui-stylo-bridge`, `krui-layout` | `stylo 0.22.0` 단일 CSS 소유 계층 + `taffy 0.15.1`. `@media`, `@layer`, `@supports`, `@property`, `@keyframes`, `light-dark()`, CSS Color 4/5(`oklch`/`color-mix`), CSS 변수 상속, `:has()`/`:where()`/`:is()`/`::before`/`::after` 지원 |
| **코어 & 텍스트 & 접근성** | `krui-ui-types`, `krui-core`, `krui-text`, `krui-a11y` | 플랫폼 중립 `ViewTree`, 2계층 Fast-Path(PaintSlot vs LayoutSlot), 2D `<canvas>`, OS-owned CJK IME 핀닝(`ime_target`), 내장 두벌식 한글 오토마타, AccessKit |
| **렌더러** | `krui-renderer` | `WgpuRenderer`(인스턴싱 SDF, Kawase 블러, 듀얼 글리프 아틀라스, `<canvas>`, ExternalTexture) + `TinySkiaRenderer` CPU 폴백 |
| **호스트 (Production)** | `krui-winit`, `krui-engine-host`, `krui-bevy` | Win/macOS/Linux 멀티윈도우·트레이·IME·접근성, 외부 3D 엔진 인패스 호스트(`wgpu` 디바이스 공유), Bevy 0.15 ECS 연동 |
| **호스트 (Experimental)** | `krui-android-ffi`, `krui-kms`, `krui-web` | Android 안전 JNI + CPU `SurfaceView` 프레임버퍼 브리지 / Linux DRM `DIRTYFB`+`evdev` 키오스크 / 독립 브라우저 DOM 백엔드(`wasm32`) |
| **개발 도구** | `krui-preview`, `krui-cli`, `editors/vscode-krui` | dev 전용(`preview` feature) 상태 유지 TCP 핫리로드(`krui serve`), IDE 임베드 패널, VS Code 확장 |
| **UI 킷 · 차트 · 쇼케이스** | `krui-ui`, `krui-charts`, `apps/showcase` | 순수 엔진과 분리된 47개 M3/Tailwind 스타터 컴포넌트(`pkg://krui-ui/kit.krui`) + 헤드리스 위젯 컨트롤러(Date/Time/Tree/Split/Gizmo 등), GPU 가속 2D/3D 차트, 대형 쇼케이스 앱 |

### 1.3 검증된 핵심 성과 지표
- **순수 CSS 호환성**: `@tailwindcss/cli@4.3.5` 실제 출력 픽스처 기준(Chromium 오라클 대비) **229/229 (100.0%)** 일치 (`tests/real_css_conformance.rs`).
- **릴리즈 경량성**: 릴리즈 의존성 그래프에 `krui-compiler`, `krui-preview`, `lightningcss` **0개**.
- **2계층 Fast-Path 성능**: `transform`/`opacity`/색상 등 컴포지터 애니메이션은 120프레임 동안 **Taffy relayout 0회**, 유휴 정적 UI는 **0% CPU**, 120Hz(`<= 8.33ms`) 예산 검증 체계 보유.
- **`unsafe` 통제**: 23개 패키지 중 21개 `#![forbid(unsafe_code)]`. 예외 2개(`krui-stylo-bridge`, `krui-android-ffi`)도 직접 작성한 `unsafe {}` 블록 **0줄**(`TElement` `unsafe fn` 5개 + JNI `#[no_mangle]` 7개만 유지).
- **CJK / 한국어 IME 최우선**: 조합 중 포커스 이동 시 조합 텍스트 보존(`ime_target` 핀닝), 후보창 위치 추적, 비밀번호 필드 IME 비활성화 검증.

---

## 2. 현재 고민 & 솔직한 사용성 진단

> **핵심 진단**: *엔진 코어(Stylo + Taffy + wgpu/TinySkia + Signals + IME)는 탄탄하게 완성됐지만, 개발자가 마주하는 표면(DSL + 상태 패턴 + 앱 배선)이 이것저것 다 열어둔 탓에 “중구난방”해지고 HTML 스타일도 슬슬 깨져 보임.*

### 2.1 HTML 스타일이 깨지기 시작하는 지점
1. **비표준 제어 태그 & 링크 프로토콜 증가**
   - `<if test="{...}">`, `<else-if test="{...}">`, 닫는 태그 없는 `<else>`, `<for each="{item in list}" key="{item.id}">`, `<empty>` → 일반 HTML 포매터/파서/에디터에서 깨진 HTML로 인식.
   - `<link rel="krui-preset" href="krui://preset/unstyled" />`, `<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />` 같은 비표준 `<link>` 오버로드.
   - `<template name="Button" variant="filled" onclick="">`처럼 표준 `<template>`을 prop 기본값 선언용(내부는 컴파일 타임 AST 치환)으로 오버로드.
   - `direction="row"`, `gap="12"`, `selectable="true"` 등 표준 HTML에 없는 레이아웃 속성과 `onclick`/`on:click`, `bind:value`/`bind-value`, `ondraw`/`on:draw`/`draw` 같은 별칭 난립.
2. **표현식 제약 때문에 생긴 “클래스명 문자열 접합” 꼼수**
   - `{...}` 안에 삼항 연산자나 `if` 식이 없어, 쇼케이스와 `krui-ui`가 조건부 스타일을 **`class="m3-rail-btn m3-rail-btn-{controller.active_section == 0}"`** (`...-true`/`...-false`)처럼 우회 작성함.
   - 정작 컴파일러는 `data-*`/`aria-*` 동적 바인딩과 Stylo `[data-active="true"]` 셀렉터를 이미 지원하는데도 비표준 클래스 접합 패턴이 퍼져 있음.
3. **깊은 경로 체이닝 & 매직 넘버**
   - `controller.w4.studio.charts.stock.tooltip_x`, `active_section == 3` 같은 장황한 경로와 숫자 비교가 마크업을 덮어 HTML 가독성을 떨어뜨림.

### 2.2 Rust API / 상태 패턴이 “중구난방”한 지점
1. **`#[view_model]` 매크로의 이중 동작**: 필드에 `#[state]`/`#[computed]`/`#[command]`가 하나라도 있으면 구조체를 `Signal<T>`로 **제자리 변환**하고, 하나도 없으면 원본 구조체를 유지한 채 별도의 **`*ViewModel` 동반 구조체**(`into_view_model()`/`snapshot()`)를 생성함.
2. **이벤트 바인딩 방식이 5갈래로 공존**: `Command`, `InputCommand`, `#[controller]` 메서드 호출, `Store::on`/`on_input`, `bind:value`/`bind:checked`가 한 프로젝트 안에 섞임.
3. **창 수명주기 배선 보일러플레이트**: 단순 앱은 `run_app_window` 한 줄이지만, 다크모드/단축키/트레이/3D가 들어가면 `WindowEventHooks` 안에서 `get_untracked()`로 수동 폴링 동기화해야 함.
4. **소형 패턴 예제(`examples/`) 부재**: 거대한 MVC 기반 `apps/showcase` 하나만 남아 있어 초심자가 표준 패턴을 한눈에 파악하기 어려움.

---

## 3. 코어 수정 없이 현재 사용 가능한 개발 패턴 6가지

| # | 패턴 | 핵심 API | 특징 및 권장 용도 |
|---|---|---|---|
| **1** | **Direct Signals** | `Signal`, `Computed`, `Command`, `bind:value`, `krui!` | 가장 단순. 소형 툴·프로토타입 추천 |
| **2** | **MVVM** | `#[view_model]`, `Command::from_future().when()`, `FromAppState` DI | 비동기 버튼(`is_running` → `:disabled` 자동 연동)과 폼 검증에 강함 |
| **3** | **MVC** | `#[controller]` (struct + impl), `onclick="{ctrl.buy(5)}"` | 현재 `apps/showcase` 방식. `Command` 필드 없이 `&self` 메서드 직접 호출 |
| **4** | **Flux / Elm / MVI** | `Store<State, Msg>`, `Effects<Msg>`, `#[store_msg]`, `store.select(...)` | **대규모 앱에서 중구난방을 가장 잘 방지**. 단방향 흐름 + 메모이즈 슬라이스 구독 |
| **5** | **순수 HTML/CSS 분리** | `include_krui!`, `krui://preset/unstyled`, 외부 `.css`, `data-*`/`aria-*`, `components/Card.krui` + `<slot/>` | **HTML 감각을 최대한 살리는 패턴**. 필요 시 `krui-ui` 헤드리스 컨트롤러만 결합 |
| **6** | **Canvas / 3D + Hooks** | `<canvas ondraw="{draw}" />`, `ExternalTexture`, `WindowEventHooks` | 커스텀 차트·에디터·3D 뷰포트·전역 단축키·트레이 앱 |

### 대표 비교 스니펫 (가장 깔끔한 2개 축)

**① 기본형 (Direct Signals + 순수 CSS `aria-selected`)**
```rust
let active = Signal::new(0_i32);
let is_home = Computed::new_memoized(move || active.get() == 0);
let go_home = Command::new(move || active.set(0));

session.tree.mount_with(move || {
    krui!(r#"
        <button class="tab" aria-selected="{is_home}" onclick="{go_home}">홈</button>
    "#)
});
```

**② 대형/예측성 중시형 (`Store<State, Msg>` + `Effects::future`)**
```rust
#[store_msg]
#[derive(Clone)]
enum Msg { SetDraft(String), Submit, Done(String) }

let store = Store::new(AppState::default(), |state, msg| match msg {
    Msg::SetDraft(s) => { state.draft = s; Effects::none() }
    Msg::Submit => Effects::future(async { Msg::Done("ok".into()) }),
    Msg::Done(res) => { state.status = res; Effects::none() }
});
let draft = store.select(|s| s.draft.clone());

// 단방향: bind:value 대신 value + oninput
// <input value="{draft}" oninput="{store.on_input(Msg::SetDraft)}" />
// <button onclick="{store.on(Msg::Submit)}">전송</button>
```

---

## 4. `frust-main` 프로젝트 비교 분석

로컬 `C:\Users\Kim Bohyun\Desktop\Projects\frust-main\frust-main`을 직접 확인한 결과입니다.

### 4.1 Frust의 강점
- **모바일 퍼스트 완성도**: Android / iOS / Desktop / Web 원코드, `frust::app!(MyApp)` 한 줄로 모든 플랫폼 진입점(Android JNI, iOS C-ABI, Wasm, Desktop) 자동 생성.
- **도구 & 플러그인 생태계**: `frust` TUI 워크벤치(툴체인 위자드·DevTools 인스펙터·MCP/DAP 내장), 실기기 핫패치(`frust run --watch`), 25개+ 독립 OS 플러그인(`frust-plugin` 기반 `jni`/`objc2` FFI: 카메라·SQLite/Turso·ONNX·IAP·OAuth·Native Widgets 등), 5종 디자인 시스템(`material`, `cupertino`, `shadcn`, `glyph`, `beui`).
- **규율과 일관성**: `Component` + `View` 단일 모델, 386개 한계점을 증거와 함께 공개하는 `docs/LIMITATIONS.md`, 목적별 소형 `examples/`.

### 4.2 Frust의 약점 (그리고 사용자가 “플러터 스타일이 어렵다”고 느낀 이유)
- **Flutter 트리 중첩 + Rust 제네릭의 이중 진입장벽**: 간격 하나에도 `.child(gap(6.0))`(`SizedBox`) 삽입, `impl View<State> + use<>`, `ViewSeq<State, M>`, `either(cond, || a, || b)`, 3분기/동적 리스트에서 `any()` 타입 소거(`// erasure: keep ...`), 튜플 12개 제한 중첩 등을 앱 개발자가 직접 다뤄야 함.
- **CSS 부재**: 레이아웃·디자인·로직이 전부 Rust 코드에 결합되어 웹 개발자·디자이너가 Tailwind/외부 `.css`를 그대로 쓸 수 없음.
- **렌더링·데스크탑 한계**: 현재 부분 리페인트(damage region)가 없어 매 프레임 전체 표면을 재래스터화하며, 멀티윈도우 백 라우팅 미지원.

### 4.3 한눈에 보는 포지션 비교

| 비교 축 | Frust (`frust-main`) | KRui |
|---|---|---|
| **UI 패러다임** | 순수 Rust Flutter/Xilem 빌더 | **HTML + 진짜 CSS (Stylo 0.22 + Taffy 0.15)** |
| **진입 장벽** | Rust 제네릭 + Flutter 트리 사고 필요 | **웹 개발자/Rust 입문자 친화** (화면·스타일 분리) |
| **CSS/디자인 생태계** | 없음 (Rust 테마 크레이트 직접 구현) | Tailwind v4 등 순수 외부 CSS 100% 호환 실측 |
| **강한 영역** | iOS/Android 모바일 앱 + OS 플러그인 + TUI/CLI | 데스크탑/도구/키오스크/엔진 인패스 UI + 120Hz Fast-Path + CJK IME |
| **현재 가장 큰 약점** | 코드 작성 난이도, CSS 부재 | **DSL·상태 패턴의 중구난방** + **모바일 GPU 셸/CLI 온보딩 부족** |

---

## 5. 나의(Antigravity) 솔직한 의견 및 전략 제안

### 5.1 “KRui를 폐기해야 하는가?”
**아니오 — 폐기하기엔 KRui 코어의 희소성과 완성도가 너무 아깝습니다.**
- Frust는 “Flutter를 Rust로 잘 만든 프로젝트”이지, **“Flutter가 어려운 사람을 위한 HTML/CSS 네이티브 Rust GUI”**가 아닙니다.
- `Stylo 0.22 (Tailwind v4 100%) + Taffy 0.15 + wgpu/TinySkia + 제로 웹뷰 + 제로 런타임 파서 + 120Hz Fast-Path + CJK IME` 조합은 Rust 생태계 전체에서도 매우 드문 차별점입니다.
- 지금 느끼는 피로감은 엔진의 실패가 아니라 **“Frust는 하나의 방식으로 잠가둔 반면, KRui는 모든 문법과 패턴을 다 열어둬서 생긴 DX 혼란”** 때문입니다.

### 5.2 “유저 유입을 위해 Frust의 모바일 기능도 가져와야 한다”에 대한 현실적 해법
유저를 모으고 피드백을 받으려면 **“HTML+CSS 하나로 Desktop + Android + iOS + Web까지”**가 강한 무기가 되는 건 맞습니다. 단, **순서가 뒤집히면 100% 지칩니다.**

Frust의 모바일 기능은 **① 셸 + 원커맨드 DX**와 **② OS 플러그인 25종**으로 분리해서 봐야 합니다.

#### 추천 3단계 로드맵
1. **1단계 — DSL & 앱 계약 고정 (가장 먼저, 필수)**
   - `.krui` 문법과 공식 Rust 상태 패턴을 **1~2개로 과감히 고정(Freeze)**.
   - Frust의 `frust::app!(MyApp)`처럼 **플랫폼 독립적인 단일 앱 진입점(`krui::app!` 스타일)** 을 정의해야 Desktop/Android/iOS/Web 셸이 하나의 앱 코드를 공유할 수 있음(현재의 수동 `EngineSession` + `WindowEventHooks` 배선은 멀티플랫폼에 불리).
2. **2단계 — 모바일 최소 생존 셸 + 5분 온보딩 완성 (유저 유입 시작점)**
   - `krui create` → `krui run -d <device>` 원커맨드 템플릿/실행 경험 구축.
   - Android GPU 렌더링(`ANativeWindow` → `wgpu`) + iOS 최소 셸(`CAMetalLayer` → `wgpu`) + 터치 관성 스크롤 + 소프트 키보드 회피 + CSS `env(safe-area-inset-*)`.
   - 거대한 쇼케이스 대신 **50~100줄짜리 모범 `examples/` 4~5개** 배치.
3. **3단계 — `krui-plugin` 경계만 열고 핵심 플러그인 4~5개부터 점진 확장**
   - 처음부터 Frust처럼 25개 플러그인을 다 만들지 말 것.
   - 플랫폼 컨텍스트 핸들(`krui-plugin`) 경계만 깔끔하게 분리해두고, 초기에는 **저장소 / 클립보드 / 파일·공유 / URL 열기 / 권한** 4~5개만 제공한 뒤 실제 유저 요청에 맞춰 확장(Frust 역시 MIT/Apache-2.0이고 많은 OS 플러그인이 UI 무관 순수 Rust FFI 구조).

#### 미리 짚고 넘어가야 할 현실적 제약 1가지 (`unsafe` 정책)
- 현재 KRui `AGENTS.md`의 “예외 크레이트도 `unsafe {}` 0줄 / `#[no_mangle]` 10개 이내” 규칙은 Android CPU `SurfaceView` 복사까지는 가능했지만, **Android GPU(`ANativeWindow`→`wgpu`)와 iOS(`CAMetalLayer`/`objc2`)**로 가려면 현실적으로 **`krui-shell-android` / `krui-shell-ios` 크레이트만 `sanctioned-unsafe` 격리 구역**으로 인정하는 정책 조정이 필요합니다(Frust도 동일한 방식 채택).

---

## 6. DSL 고정 방향 선택지 (결정 필요)

### 선택지 A: 현행 문법 정리형 (DSL v1 Freeze — 빠른 실행)
- `<if test="{...}">`/`<else-if>`/`<else>`, `<for each="{item in list}" key="{item.id}">`, `{expr}`, `bind:value` 유지.
- **금지/정리**: `on:*`, `bind-*`, `direction`/`gap`/`selectable` 비표준 속성, `class="x-{bool}"` 문자열 접합(→ `data-*`/`aria-*`로 통일), 인라인 `<template>` 남발(→ 파일 컴포넌트 `Card.krui` + `<slot/>` 기본).
- **장점**: 코어 수정 거의 없이 즉시 깔끔해짐.
- **단점**: `<if>`/`<else>` 때문에 일반 HTML 포매터·린터와 완전 호환되지는 않음.

### 선택지 B: 100% 유효 HTML 속성형 (DSL v2 — Vue/Alpine 스타일)
```html
<template k-if="{is_logged_in}">
  <p>환영합니다, {user_name}님</p>
</template>
<ul>
  <li k-for="item in items" k-key="{item.id}" data-done="{item.done}">{item.title}</li>
</ul>
```
- **장점**: VS Code HTML 포매터·Emmet·파서가 `.krui`를 **100% 정상 HTML5**로 인식. “HTML 스타일이 깨진다”는 문제가 근본적으로 해소됨.
- **단점**: 컴파일러 프론트엔드(`krui-compiler`) 문법 전환 작업이 필요.

### 선택지 C: 공식 상태 패턴 고정
- **후보 1**: 기본 `Signal + Command` + 대형 `Store<State, Msg>` (`#[controller]`·`#[view_model]`은 선택/축소)
- **후보 2**: 기본 `#[controller]` (메서드 호출 중심) + 대형 `Store<State, Msg>`
- **후보 3**: 단일 `Component` + `Signal` 모델 (Frust처럼 패턴을 아예 하나로 통일)

---

## 7. 다른 AI와 이어서 토론해보면 좋은 핵심 질문 5가지

1. **포지셔닝**: KRui가 Dioxus(Blitz), Slint, Iced, GPUI, Frust 사이에서 가장 확실하게 이길 수 있는 한 줄 포지션은 무엇인가? (예: *"HTML + Tailwind CSS 그대로 쓰는 제로-웹뷰 크로스플랫폼 Rust GUI"*)
2. **DSL 선택**: 지금 시점에서 **선택지 A(현행 `<if>`/`<for>` 정리)** 로 빨리 고정하고 모바일·예제로 넘어가는 게 나을까, 아니면 지금 **선택지 B(`k-if`/`k-for` 100% 유효 HTML5)** 로 한 번 꺾고 가는 게 장기적으로 나을까?
3. **상태 패턴 & 진입점**: 초심자 기준에서 가장 덜 헷갈리는 Rust 상태 패턴 1개 + `krui::app!` 단일 진입점 API 모양은 어떻게 설계하는 게 베스트인가?
4. **모바일 스코프 컷라인**: 초기 오픈소스 공개(v0.1/v0.2)에서 유저가 “써볼 만하다”고 느끼기 위한 Android/iOS 최소 기능 컷라인은 어디까지인가?
5. **지속 가능성(1인/소수 개발 기준)**: Frust처럼 25개 OS 플러그인을 다 품지 않고도 모바일 유저를 유지할 수 있는 플러그인 전략(외부 크레이트 생태계 활용, `krui-plugin` 최소 인터페이스 등)은 무엇인가?
