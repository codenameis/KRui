<div align="center">
  <img src="assets/krui_icon.png" alt="KRui Logo" width="64" height="64" />
  <h1>KRui</h1>
  <p><strong>컴파일 타임 HTML5 스타일 템플릿과 단방향 컴포넌트 모델 기반의 크로스 플랫폼 Rust GUI 프레임워크</strong></p>
  <p>Compile-time <code>.htmlx</code> and scoped <code>.css</code> expanded into a native Rust DOM without a webview or runtime HTML parser.</p>
  <p>
    <img src="https://img.shields.io/badge/Rust-Edition%202024-1B365D?style=flat-square" alt="Rust Edition 2024" />
    <img src="https://img.shields.io/badge/MSRV-1.91-1B365D?style=flat-square" alt="MSRV 1.91" />
    <img src="https://img.shields.io/badge/Unsafe-forbid%20(29%2F30%20crates)-2E6B4E?style=flat-square" alt="forbid unsafe_code" />
    <img src="https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-3B4252?style=flat-square" alt="MIT / Apache-2.0" />
  </p>
  <p><strong>Language:</strong> <a href="README.md">English</a> | 한국어</p>
  <p>
    <a href="#핵심-역량">핵심 역량</a> |
    <a href="#showcase-ui">Showcase UI</a> |
    <a href="#vs-code-live-preview">VS Code Live Preview</a> |
    <a href="#실전-데모-커스텀-폼-위젯">실전 데모</a> |
    <a href="#아키텍처-개요">아키텍처</a> |
    <a href="#플랫폼-지원-티어-및-메모리-안전성">지원 티어</a> |
    <a href="#빠른-시작">빠른 시작</a>
  </p>
</div>

---

KRui는 HTML5 표준 태그 기반의 `.htmlx` 템플릿과 동반 `.css` 파일을 `ui-macros` 프로시저 매크로로 컴파일 타임에 전개하는 순수 Rust GUI 프레임워크입니다. 런타임 HTML 파서나 내장 웹뷰 없이 `wgpu`와 `tiny-skia` 백엔드로 네이티브 픽셀을 렌더링하며, 한국어와 CJK 입력기(IME) 안정성, 정적 UI 유휴 상태의 0% CPU 점유, 엄격한 단방향 의존성 경계를 설계 기준으로 삼습니다.

## 핵심 역량

| 영역 | 기술 사양 | 설계 효과 |
|---|---|---|
| CJK 및 한국어 IME | OS 소유 조합 상태 연동, `Hangul2BulsikAutomaton`, 조합 중 `ime_target` 고정, `InputKind::Password` 조합 차단 | 조합 중 포커스 이동과 후보창 위치 이탈 방지 |
| 컴파일 타임 DSL | 형제 `.htmlx` 및 `.css` 파일의 `include_bytes!` 기반 컴파일 타임 전개, 단일 중괄호 `{ }` 바인딩 | 릴리즈 바이너리의 런타임 마크업 파서 제거 및 오타 컴파일 시점 차단 |
| 단방향 컴포넌트 포트 | `Prop<T>`, `Emit<T>`, `Use<S>`, `Provide<S>`, `Job<C>`, `Async<T>`, `#[ui(two_way = "...")]` | Sealed 토큰 기반 데이터 흐름 강제 및 4단계 `UiTurnDriver` 턴 루프 수렴 |
| 2계층 컴포지터 Fast-Path | Tier-1(`transform`, `opacity`, 색상, 테두리, 그림자) 무재배치 WGSL SDF 배칭, Tier-2 국소 Taffy dirty 전파 | 애니메이션 중 불필요한 레이아웃 재계산 0회 유지 |
| 단일 CSS 및 레이아웃 소유 | `krui-css-engine`(`cssparser` 및 선택적 `taffy 0.15`, `#![forbid(unsafe_code)]`) 단독 처리 | 캐스케이드, 변수, `@layer`, `:has()`, `::part()` 스코핑 일관성 확보 |
| 이중 경계 계약 | `RetainedTreeBridge`(`ViewTreeBridge` / `WebDomTreeBridge`), `HostedApp`(`CoreApp` / `NativeApp`) | 프런트엔드 로직과 플랫폼 호스트 셸의 완전 분리 |
| 무웹뷰 네이티브 렌더링 | `wgpu`(Vulkan / DX12) GPU 가속 및 `tiny-skia` CPU 폴백, 브라우저 대상 `krui-web` DOM 브리지 | 단일 소스 구조로 데스크톱과 웹 타깃 대응 |

---

## Showcase UI

기본 제공되는 3개 테마는 모두 순수 CSS 스타일시트로 정의되며 런타임에 `StylesheetSlot`을 통해 교체됩니다. 모든 스크린샷은 `krui-showcase --capture-screenshots` 헤드리스 렌더러 경로로 실제 프레임을 캡처한 결과입니다.

### 1. Material 3 Expressive

다이나믹 톤 팔레트, 컨테이너 계층, 스낵바, 스플릿 버튼, 레일 및 캐러셀 등 Material 3 Expressive 위젯 구성을 보여줍니다.

![Material 3 Expressive Theme Showcase](docs/assets/showcase-material3.png)

### 2. Tailwind CSS

유틸리티 중심의 간결한 표면 대비, 다크/라이트 중립 팔레트, 폼 위젯 및 커맨드 팔레트 레이아웃을 검증하는 테마입니다.

![Tailwind CSS Theme Showcase](docs/assets/showcase-tailwind.png)

### 3. 글래스 모피즘 (Glassmorphism)

외부 SVG 변위 필터 없이 네이티브 `backdrop-filter: blur(...)`와 다층 inset 스페큘러 그림자만으로 반투명 패널, 슬라이더, 아코디언(Disclosure), 팝오버, OTP 입력 및 트리 뷰를 구현한 테마입니다.

![Glassmorphism Theme Showcase](docs/assets/showcase-glassmorphism.png)

---

## VS Code Live Preview

`editors/vscode-krui` 확장은 `krui lsp`와 `krui serve --panel` 백엔드를 결합하여 단일 `.htmlx` 파일을 즉시 렌더링하고 편집 상태를 양방향으로 동기화합니다. 아래 화면은 `<ui-button>`의 Light/Dark 분할 Variant Matrix 모드에서 실시간 State 드로어와 Usage Snippet을 동시에 표시한 실제 캡처입니다.

![VS Code Live Preview Component Workbench](docs/assets/vscode-live-preview.png)

| 기능 | 동작 설명 |
|---|---|
| Component Workbench | `Fit`(자연 크기 측정), `Matrix`(변형 조합 및 Light/Dark 분할 비교), `Context`(`Card`, `Form`, `Toolbar`), `In Host`(실제 호출 페이지 내 렌더링) 모드 전환 지원 |
| 실시간 State 드로어 | `Prop<T>` 및 상태 필드의 bool 토글, 문자열/수치 편집, 리스트 항목 추가 및 제거, `IconName` 선택(`(none)` 포함) 즉시 반영 |
| Usage Snippet 복사 | 현재 편집된 상태 값을 반영한 단일 중괄호 `.htmlx` 호출 스니펫 생성 및 복사 제공 |
| LSP 지능형 지원 | `ComponentContract` 기반 속성 및 이벤트 자동완성, 다단계 도트 체인 완성, 레거시 문법 진단, Quick Fix, `Widgets` 카탈로그 탐색 및 삽입 지원 |
| CSS 핫패치 | 마크업 변경이 없는 `.css` 수정 시 전체 트리 재마운트 없이 스타일시트만 즉시 교체 |

---

## 실전 데모: 커스텀 폼 위젯

`examples/form_demo/` 예제는 `TextBox`와 `ActionButton` 두 개의 커스텀 위젯을 정의하고 이를 `FormDemoPage` 뷰에 연결하여 필수 입력 검증, 한국어 텍스트 입력, 항목 등록, 목록 갱신 및 초기화를 수행합니다.

### 커스텀 위젯 1: TextBox

`#[ui(two_way = "change")]` 어트리뷰트로 `value` 프롭과 `change` 이벤트를 연결합니다. 상위 페이지는 `value={user_name}` 단일 바인딩만으로 양방향 동기화를 선언합니다.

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

### 커스텀 위젯 2: ActionButton

`#[ui(default = "primary")]`로 기본 변형을 지정하고 비활성화 상태에서 `press` 이벤트 방출을 차단합니다.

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

### 페이지 연결: FormDemoPage

`#[ui(on_init = "init")]` 훅으로 초기 안내 문구와 시퀀스를 설정하고, 두 위젯의 상태와 `@press` 핸들러를 연결합니다.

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

실행 및 엔드투엔드 테스트 명령:

```bash
cargo run --example form_demo
cargo test --example form_demo
```

---

## 아키텍처 개요

KRui는 컴파일 타임 마크업 전개, 플랫폼 독립 코어(`krui-core`), 이중 경계 계약(`RetainedTreeBridge` 및 `HostedApp`), 백엔드 셸 어댑터를 엄격한 단방향 DAG로 분리합니다.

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

| 경계 계약 | 구현체 | 역할 |
|---|---|---|
| `RetainedTreeBridge` | `krui-native::ViewTreeBridge`, `krui-web::WebDomTreeBridge` | `UiTurnDriver`와 네이티브 `ViewTree` 또는 브라우저 DOM 사이의 트리 변형 경계 |
| `HostedApp` | `krui-core::CoreApp`, `krui-native::NativeApp` | 윈도우, 입력, 프레임 커밋, 콜드 큐 예산을 호스트 셸에 노출하는 실행 경계 |

---

## 플랫폼 지원 티어 및 메모리 안전성

### 플랫폼 지원 티어

| 티어 | 대상 크레이트 | 성숙도 및 현재 범위 |
|---|---|---|
| Primary Production | `krui-winit`, `krui-renderer`, `krui-engine-host` | Windows, macOS, Linux 데스크톱 단일 및 다중 윈도우, OS 소유 CJK/한국어 IME, AccessKit 접근성, DisplayNative vsync 페이싱, 3D 엔진 공유 장치 HUD 오버레이 지원 |
| Experimental Preview | `krui-kms`, `krui-android-ffi`, `krui-web` | `krui-kms`: DRM dumb buffer, `DIRTYFB` 플래너, `evdev`/한글 라우터. `krui-android-ffi`: 안전 JNI 및 CPU 프레임버퍼 브리지. `krui-web`: 브라우저 DOM 및 `<canvas>` 브리지 |
| Planned | `krui-shell-ios` | 향후 `CAMetalLayer` 및 `UITextInput` 기반 iOS 셸 지원 예정 |
| Sans-IO Widgets | `krui-widgets`, `krui-charts`, `krui-bevy` | 호스트 셸과 분리된 표준 위젯 및 기본 테마, 독립 차트, 게임 엔진 연동 크레이트 |

### `unsafe` 감사 결과

전체 워크스페이스 30개 멤버 중 29개 크레이트가 `#![forbid(unsafe_code)]`를 선언합니다. 유일한 예외인 [`crates/android-ffi`](crates/android-ffi/README.md)는 `#![deny(unsafe_code)]`를 적용하며 현재 **`unsafe {}` 블록 0개** 및 **`#[unsafe(no_mangle)]` JNI 엔트리포인트 7개**(상한 10개)를 유지합니다. 해당 정책은 `crates/integration-tests/tests/probe_and_bench_gates.rs` AST 게이트가 자동 검증합니다.

---

## 빠른 시작

### 주요 실행 명령

```bash
# 데스크톱 인터랙티브 Showcase 실행
cargo run -p krui-showcase --bin krui-showcase

# 커스텀 TextBox 및 ActionButton 폼 데모 실행 및 테스트
cargo run --example form_demo
cargo test --example form_demo

# Showcase 3개 테마 스크린샷 헤드리스 캡처
cargo run -p krui-showcase --features krui/image-decode -- --capture-screenshots docs/assets
```

### 품질 검증 게이트

```bash
# 포맷 및 전체 타깃 Clippy 엄격 검사
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# 전체 워크스페이스 및 핵심 아키텍처 게이트 검증
cargo test --workspace
cargo test -p krui-integration-tests --test architecture_dependency_gate --test change_locality_gate --test probe_and_bench_gates --test anti_hardcode_lint_gate
cargo test --doc --workspace

# VS Code 확장 테스트
npm --prefix editors/vscode-krui test
```

---

## 관련 문서

- [ARCHITECTURE.md](ARCHITECTURE.md): 전체 크레이트 구조 및 이중 경계 설계 상세
- [docs/BUILD_OPTIONS.md](docs/BUILD_OPTIONS.md): 피처 플래그 및 빌드 옵션 안내
- [AGENTS.md](AGENTS.md): 프레임워크 불변식 및 자동화 게이트 규칙 요약
- [docs/AGENTS_DSL_AND_PATTERNS.md](docs/AGENTS_DSL_AND_PATTERNS.md): `.htmlx` 문법, 포트 계약, CSS 스코핑 규약
- [docs/AGENTS_WORKFLOW_AND_GATES.md](docs/AGENTS_WORKFLOW_AND_GATES.md): 검증 명령 및 CI 게이트 매트릭스
- [crates/android-ffi/README.md](crates/android-ffi/README.md): Android JNI 브리지 상세

---

## 라이선스

KRui는 [MIT](LICENSE-MIT) 또는 [Apache-2.0](LICENSE-APACHE) 듀얼 라이선스로 배포됩니다. 사용자는 두 라이선스 중 원하는 조건을 선택하여 이용할 수 있습니다.
