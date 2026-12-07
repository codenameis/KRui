# KRui Architecture & Design Decisions

This document records the architecture of **KRui** across all 19 workspace crates and its compile-time HTML/CSS (`krui-compiler` -> slim DOM IR / `static_ir` -> `krui-stylo-bridge` + `taffy 0.15`) + live TCP hot-reload pipeline.

---

## 1. Workspace Layout (Domain-Oriented Crates)

Crates are organized strictly by domain capability (`DSL -> Slim IR / static_ir -> codegen/interpreter -> ViewTree -> Stylo Bridge -> Taffy 0.15 Layout -> PaintScene -> Renderer`), with a **single CSS owner** (`krui-stylo-bridge`) to prevent shotgun surgery:

| Crate | Domain Capability | `unsafe` Policy |
|---|---|---|
| [`signals`](crates/signals/src/lib.rs) | Session-isolated `!Send + !Sync` `Copy` handles (`Signal<T>`, `Computed<T>`, `Effect`, `Callback<T>`, `Resource<T>`, `Navigator<R>`, `Scope`), Setup-Once context hooks (`signal`/`computed`/`effect`/`resource`/`on_frame`/`provide_service`/`use_service`/`provide_shared`/`use_shared`/`use_navigator`), glitch-free `batch()`, `FrameClock`, `tokio` async bridge, `UiWaker` / `SessionWakeHandle`; Step 2 frozen contract adds `ReadSignal<T>`, `AsyncQuery<T, E>`, `AsyncCommand<T, E>`, `AsyncWatch<T>`, `AsyncSubscription` (§3.6) | `#![forbid(unsafe_code)]` |
| [`style`](crates/style/src/lib.rs) | Pure CSS data model (`LayoutStyle`, `PaintStyle`, `TextStyle`, `ColorScheme`, `Affine2`, SVG types, text sanitization — zero `TokenId`/`ThemePreset` tables) | `#![forbid(unsafe_code)]` |
| [`stylo-bridge`](crates/stylo-bridge/src/lib.rs) | **Sole CSS owner crate**: wraps `stylo` (`0.22.0`) + `stylo_taffy` (`0.3.0-beta.4`) for W3C cascade, `@media`, `@layer tokens, base, components, utilities;`, `@supports`, `@property`, `@keyframes`, container units (`cqw`/`cqh`/`cqi`/`cqb`), `content-visibility: auto`, transitions, custom properties, and `TaffyStyloStyle` | `#![deny(unsafe_code)]` (`0` `unsafe {}` blocks; `5` `TElement` trait `unsafe fn`s) |
| [`compiler`](crates/compiler/src/lib.rs) | Build-time KRui DSL v1 HTML parser, `<component name="..." />` expander (`<slot>` + lexical `:where([data-krui-scope~="..."])` `@layer components` scoping), `class:*`/`style:*`/`use:*`/`animate:flip` directives, `<svg>` compiler, and slim DOM-only `CompiledDocument` IR (no `lightningcss`) | `#![forbid(unsafe_code)]` |
| [`macros`](crates/macros/src/lib.rs) | Compile-time procedural macros `krui!(...)` / `krui! { ... }`, `include_krui!(...)`, `static_codegen` (`StaticDocumentDesc`), single-attribute Track 1 `#[state_holder]` on `struct` (`KruiBindingField` / `PreviewDefault` + plain `impl` hot-patch scan in Step 3), `#[derive(KruiValue)]`, `#[component]`, `#[on_frame]`, and Track 2 (`#[krui_fn]` / `#[component] pub fn`) | `#![forbid(unsafe_code)]` |
| [`layout`](crates/layout/src/lib.rs) | Taffy (`0.15.1`) Flexbox & CSS Grid layout solver consuming `krui-stylo-bridge` zero-copy `TaffyStyloStyle` and `LayoutStyle` overrides | `#![forbid(unsafe_code)]` |
| [`text`](crates/text/src/lib.rs) | `cosmic-text` (`0.12`) shaping, Unicode BiDi, CJK/Korean fallback, glyph rasterization, and `TextEditBuffer` | `#![forbid(unsafe_code)]` |
| [`a11y`](crates/a11y/src/lib.rs) | `accesskit` (`0.17`) semantic tree builder (`Role`, `Action`, `url`, focus order, password masking) | `#![forbid(unsafe_code)]` |
| [`core`](crates/core/src/lib.rs) | Platform-neutral `ViewTree` split into cohesive submodules (`view_tree/{dom,style_bridge,input,ime,controls,paint_scene}`), `static_ir`, `EditingState` + `TextInputHost`, `Hangul2BulsikAutomaton`, and `PaintScene` | `#![forbid(unsafe_code)]` |
| [`renderer`](crates/renderer/src/lib.rs) | `WgpuRenderer` (instanced SDF + Kawase dual-filter blur + premultiplied LRU texture cache + `<canvas>`) and `TinySkiaRenderer` CPU fallback | `#![forbid(unsafe_code)]` |
| [`winit`](crates/winit/src/lib.rs) | **Primary Production Host**: Desktop single/multi-window `winit` event loop, IME adapter, AccessKit bridge, and `KRUI_EMBED_PANEL` headless driver | `#![forbid(unsafe_code)]` |
| [`kms`](crates/kms/src/lib.rs) | **Experimental / Adapter Preview**: Trait-backed Linux DRM DumbBuffer (`RGB565`/`XRGB8888`) + `DIRTYFB` union-bbox commit planner, flush worker, and `evdev` kiosk router | `#![forbid(unsafe_code)]` |
| [`engine-host`](crates/engine-host/src/lib.rs) | **Primary Production Host**: In-pass 3D engine UI host (`EngineUiHost`) sharing external `wgpu::Device`/`Queue`, `tokio::runtime::Handle`, and ping-pong `PaintScenePool` | `#![forbid(unsafe_code)]` |
| [`web`](crates/web-dom/src/lib.rs) | **Experimental Prototype**: Standalone browser DOM + native CSS + `<canvas>` slot backend (`krui-web`, independent of `ViewTree`/`stylo`/`taffy`) | `#![forbid(unsafe_code)]` |
| [`patterns`](crates/patterns/src/lib.rs) | Track 1 Slim `#[state_holder]` (`struct`-only), `#[component]`, `#[on_frame]`, Track 2 (`#[krui_fn]`), `Callback<T>`, and `ClickActionResult` (legacy `FromAppState` / `AppStateExt` / `#[inject]` / `#[default]` / `#[state_holder(from)]` / `#[state_holder] impl` deprecated under §3) | `#![forbid(unsafe_code)]` |
| [`preview`](crates/preview/src/lib.rs) | Dev-only (`preview` feature) TCP framing, event-driven `PreviewTcpClient`, `DevFileWatcher`, `SyntheticRegistry` standalone mounter, `"KRFR"` RLE codec, and artboard/device bezels sharing `CompiledDocument` IR | `#![forbid(unsafe_code)]` |
| [`cli`](crates/cli/src/lib.rs) | `krui serve` live preview TCP server, PID-scoped Windows lock-free staged binary rebuilds, ADB port reverse, and `--panel` / `--studio` IDE studio bridge (artboard presets, box-model inspector, live `ScopeRegistry` editor) | `#![forbid(unsafe_code)]` |
| [`android-ffi`](crates/android-ffi/src/lib.rs) | **Experimental / Adapter Preview**: Safe Android JNI + Kotlin CPU `SurfaceView` / `Choreographer` / `InputConnection` bridge (`0` `unsafe {}` blocks, `5` `#[no_mangle]` exports) | `#![deny(unsafe_code)]` |
| [`krui` (root)](src/lib.rs) | Public facade, showcase application (`krui-showcase`), starter component gallery example (`component_gallery`), and controlled 120Hz release benchmark (`krui-bench`) | `#![forbid(unsafe_code)]` |

---

## 2. Key Architectural Invariants

1. **Zero Build-Time Compiler or Preview Parser in Release**: `krui-compiler`, `krui-preview`, and `lightningcss` are excluded from default/release builds (`cargo tree -p krui -e normal,no-proc-macro -i krui-compiler` returns empty). Both proc-macro codegen and `--features preview` hot-reload consume the identical slim `CompiledDocument` IR.
2. **Single CSS Owner & Two-Track Damage Separation**: All CSS parsing, selector matching, custom-property inheritance, and transition/keyframe cascade live exclusively inside `krui-stylo-bridge`. `StyloDamage` routes paint-only changes directly to GPU/CPU fast-path compositing (`0` relayout passes over 120+ animation frames), while Tier-2 layout property transitions dirty only the affected node. Layout and hit-testing share the exact parent-to-child center-origin `Affine2` / 4x4 matrix.
3. **OS-Owned IME Pinning**: Active preedit composition pins `ime_target` until `FinishComposing` or `Commit`, preserving composed Korean/Japanese text even across mid-composition focus transitions.
4. **Non-Blocking UI Thread**: Clipboard uses native `arboard`, dynamic `<img src={...}>` file reads/decodes run on `tokio::task::spawn_blocking` guarded by owner `Scope` disposal, and live TCP preview clients wake the event loop via blocking background listener threads (`0%` idle CPU).

---

## 3. Slim `#[state_holder]` 아키텍처 규약 (Step 1 SSOT 동결)

> **구현 경계 구분:** 아래 3.1~3.6은 Step 1에서 동결한 단일 진실 공급원(SSOT) 규약입니다. 현행 `krui-signals`의 `Signal<T>`/`Scope`(!Send + !Sync `Copy` 핸들, `Scope::dispose()` 정리 모델, `SessionWakeHandle::post_to_ui`, `provide_service`/`use_service`)은 실코드 기반 사실이며, `ReadSignal<T>`, `AsyncQuery<T, E>`, `AsyncCommand<T, E>`, `AsyncWatch<T>`, `AsyncSubscription`, `KruiBindingField`, `PreviewDefault`, `#[derive(KruiValue)]`, 단일 `#[state_holder]` 제약, 일반 `impl` 정적 스캔 브리지, 신규 정적 게이트는 Step 2~4에서 순차 구현됩니다.

### 3.1 아키텍처 북극성 및 코어 격리 원칙

- **북극성:** `.krui` DSL은 HTML/CSS 스타일 레이아웃 생산성과 XAML식 강타입 부품·바인딩을 결합해 **Rust 재컴파일 없는 즉시 UI 핫패치 및 라이브 프리뷰**를 보장하며, 향후 수십 개의 독립 패널이 동시에 구동되는 **대시보드 및 대규모 에디터(게임 엔진 툴 등)**까지 단일 상태 객체 비대화 없이 수평 확장되어야 합니다.
- **수정 금지 동결 코어 (변경 0개 유지):** `krui-core`, `krui-layout`, `krui-stylo-bridge`, `krui-renderer`.
- 모든 Slim `#[state_holder]`·비동기·프리뷰·UI 킷 개편은 `krui-signals`, `krui-macros`, `krui-compiler`, `krui-preview`, `crates/ui`, `features/*` 내부에서만 완결합니다.

### 3.2 불변 4계층(+ 구역 조립 진입점) 책임 분리

기존에 순수 부품과 도메인 화면 진입점을 모두 `Component`로 혼용해 발생하던 규칙 모순을 아래 4계층 + 조립 경계로 분리 고정합니다.

| 계층 / 경계 | 위치 | 책임과 허용 범위 | 절대 금지 사항 |
|---|---|---|---|
| **1. View** | `src/features/<name>/view.krui` | 선언적 레이아웃, `{state.*}` 상태·메서드 바인딩, 순수 부품 및 데이터 조건 기반 하위 구역 마운트 | 템플릿 내 `.set()` 상태 직접 변이, 비즈니스 분기 |
| **2. Component (순수 UI 부품)** | `crates/ui/`, `src/ui/` | C#/XAML `UserControl`에 대응하는 범용 컨트롤(`Switch`, `Button` 등). 순수 로컬 UI 상태(호버·포커스·애니메이션)와 외부 값 구독만 허용. **외부 바인딩 값이 코드로 갱신될 때는 이벤트를 재발생시키지 않고 실제 사용자 직접 조작 시에만 이벤트 발생** | `Service` 참조(`use_service` 포함), `#[state_holder]` 소유, 도메인 DTO 참조 |
| **3. 구역 진입점 (조립 경계)** | `src/features/<name>/mod.rs` | 현행 `#[component]` 어트리뷰트 유지(역할상 `crates/ui` 순수 부품과 엄격 구분). DI(`use_service`)에서 단일 도메인 조합 `Service`를 꺼내 `State::new`에 주입하고 `include_krui!("./view.krui")`로 마운트. `mod state;`는 항상 비공개(private). *(상위 대시보드 레이아웃 페이지는 `state.rs` 없이 하위 패널 조립만 수행 가능)* | `#[state_holder]` 내부 `pub` 공개 재노출, 복수 도메인 서비스 조립, UI 부품 내 도메인 로직 침투 |
| **4. 정통 Slim `#[state_holder]`** | `src/features/<name>/state.rs` | **반응형 상태(`pub` 필드) + 일반 `impl` 블록의 행위(`pub fn(&self, ...)`) + 단일 조합 `Service`(비공개 필드 최대 1개)** 캡슐화. 화면 내 독립 구역(섹션·패널) 단위로 수평 분할 | MVU `Action` enum 중재자, `Callback` 필드 나열형 배선판, "1 화면 = 1 거대 홀더", `#[on_frame]`, `spawn_tokio_task` 직접 호출 |
| **5. Service (순수 도메인)** | `src/services/` | 트레이트 인터페이스는 `tokio` 런타임 타입이나 UI/렌더링 타입에 비의존적인 순수 표준 Rust(`std::future::Future`, `futures_core::Stream`)로 정의하며 다중 하위 서비스 조합·검증·트랜잭션을 내부 완결(`tokio`는 인프라 구현체 내부로만 격리) | `!Send + !Sync`인 `Signal`/`ReadSignal`(창별 `ReactiveSession` 귀속 8바이트 핸들)을 `Send + Sync` `Service`가 직접 보유·반환 |

### 3.3 God Presenter(비대화) 원천 차단 6대 물리 강제 장치

1. **`pub` 필드 바인딩 화이트리스트 강제 (`KruiBindingField`):** `#[state_holder]`의 `pub` 필드는 `Signal`, `ReadSignal`, `Computed`, `AsyncQuery`, `AsyncCommand`, `AsyncWatch` **6종만 허용**합니다. 타 `#[state_holder]` 중첩 소유나 일반 컬렉션(`Vec`, `HashMap` 캐시) 적재는 매크로/타입 바운드로 컴파일 에러 처리합니다.
2. **단일 홀더 `pub` 필드 하드 상한 (최대 6개):** 한 `#[state_holder]`의 `pub` 필드가 6개를 초과하면 매크로가 컴파일 에러를 발생시켜 하위 구역 수평 분할 또는 순수 부품 로컬 상태 하향을 강제합니다.
3. **비공개 `Service` 필드 상한 (최대 1개):** 홀더 내 비공개 필드는 도메인 조합 `Service`(`Arc<dyn ...>`) **최대 1개**만 허용하며, 2개 이상 선언 시 컴파일 차단합니다.
4. **단일 어트리뷰트화 및 값 DTO 분리 (레거시 전면 폐기):** `#[state_holder]`는 `struct`에만 1줄 부착(`Clone` 자동 도출)합니다. 기존 `#[state_holder] impl`, `#[inject]`, `#[default = ...]`, `#[state_holder(from = ...)]`, `FromAppState` 기반 상태 홀더 자동 조립, 행 DTO에 대한 `#[state_holder]` 부착은 전면 폐기합니다. `<for>` 행 DTO와 도메인 Enum은 `#[derive(KruiValue)]` 전용으로 분리합니다.
5. **외부 상태 변이 차단:** 하위 구역이나 외부로 전달하는 상태 Props는 읽기 전용 `ReadSignal<T>`(`Copy`, 0-alloc)만 허용해 외부 `.set()`을 컴파일 타임에 차단합니다.
6. **수동 비동기 스폰 금지 및 정적 게이트:** `features/*/state.rs` 내 `spawn_tokio_task` 직접 호출, `crates/ui`의 `services`/`features` import 및 `use_service` 호출, `AppServices` 통째 보유, 루트 전역 God-Object(`ShowcaseState` 형태) 생성을 `crates/integration-tests/tests/probe_and_bench_gates.rs`로 차단합니다.

### 3.4 홀더 간 통신 및 멀티 패널(대시보드/에디터) 상태 공유 3대 허용 경로

1. **1~2단계 부모-자식 및 수평 분할 구역:** 부모 홀더의 자식 홀더 소유를 금지하고 `.krui` 마운트 시 `ReadSignal<T>`, `Callback<T>`, 또는 원시 데이터 태그(ID)만 Props로 전달합니다.
2. **3단계 이상 깊은 구역 트리:** 전체 홀더 대신 좁은 Scoped 핸들만 서브트리 `Scope`에 지역 제공(`provide_service` / `with_service`)합니다.
3. **다중 패널 공유 및 서비스 역방향 푸시(Push):** 여러 하위 패널(예: 대시보드 내 3개 구역)이 하나의 `Arc<dyn Service>`를 공유할 때 홀더끼리는 직접 참조하지 않습니다. 서비스가 노출하는 스트림을 각 구역 홀더가 자기 세션에서 `AsyncWatch`(최신 상태 동기화) 또는 `AsyncSubscription`(단발성 알림)으로 구독합니다.

### 3.5 무서비스 라이브 프리뷰 및 일반 `impl` 핫패치 엔진 규약

1. **무서비스 독립 프리뷰:** `#[state_holder]` 매크로는 비공개 `service` 필드를 건너뛰고 `pub` 바인딩 필드들의 기본값(`PreviewDefault`)만으로 프리뷰 필드 레지스트리를 구성합니다. 백엔드 `Service` 목업이나 `State::new` 호출 없이 모든 구역의 `.krui` 단독 프리뷰가 즉시 구동되어야 합니다.
2. **일반 `impl` 핫패치 자동 브리지:** `include_krui!` / `krui-compiler`가 동일 슬라이스 폴더 `state.rs`의 일반 `impl` 블록 내 `pub fn(&self, ...)` 메서드를 정적 스캔해 핫패치 메서드 레지스트리를 자동 생성합니다(런타임 핫패치 시 `UnknownMethod` 원천 제거, 독립 프리뷰에서는 No-op 디버그 로거 연결).

### 3.6 Step 2 리액티브·비동기 프리미티브 계약 명세 (계약·불변식 동결)

- **공통 핸들 불변식:** `ReadSignal<T>`, `AsyncQuery<T, E>`, `AsyncCommand<T, E>`, `AsyncWatch<T>`(및 `AsyncSubscription`)는 모두 현행 `Signal<T>`와 동일한 **아레나 기반 `Copy` + `!Send + !Sync` 핸들**이어야 합니다.
- **수명 및 누수 방지 불변식:** 현행 `Scope`는 `Drop`이 아니라 `scope.dispose()` 시점에 정리(`runtime.rs` `dispose_scope_recursive` + `scope_cleanups`)되므로, 모든 비동기 프리미티브는 **생성 시점**에 소유 `ScopeId`와 `SessionWakeHandle`을 캡처해야 합니다.
  - `fetch`/`run`을 반복 호출할 때 `scope_cleanups`에 클로저가 계속 누적되지 않도록 **프리미티브당 단일 취소 슬롯만 등록해 재사용**해야 합니다.
  - `scope.dispose()` 이후 지연 도착한 비동기 결과가 죽은 `SignalId`를 갱신하지 못하도록 차단해야 합니다.
- **프리미티브 역할 분담:**
  - **`ReadSignal<T>`**: `Signal<T>`(또는 `Computed<T>`)의 읽기 전용 뷰(`get`/`get_untracked`/`with`/`with_untracked`/`try_get`/`try_with`/`is_alive`); `.set()`/`.update()` 미노출로 외부 변이 컴파일 차단.
  - **`AsyncQuery<T, E>`**: 조회 전용. Latest-Wins 세대(Generation) 토큰 및 직전 진행 중 요청 즉시 Abort, `refetch` 지원, `data`/`error`/`is_loading`/`status` 읽기 전용 노출.
  - **`AsyncCommand<T, E>`**: 변경 전용. 중복 클릭 차단(`DropWhilePending`) 및 이전 작업 취소(`CancelPrevious`) 정책 지원, `is_pending`/`error`/`last_value`/`status` 읽기 전용 노출. 완료 콜백(`on_done`)은 UI 스레드 로컬에 보관되어 `!Send`인 형제 `AsyncQuery`/`Signal`을 직접 캡처 가능.
  - **`AsyncWatch<T>` & `AsyncSubscription`**: 서비스 역방향 스트림 구독 전용. `AsyncWatch`는 백그라운드 고속 푸시 시 큐 적체 없이 **최신값 1개만 병합(Coalescing)** 하여 `SessionWakeHandle`로 UI 스레드를 기상시키고 `scope.dispose()` 시 내부 스트림을 즉시 `Drop`하여 송신 측 구독을 해제해야 함. `AsyncSubscription`은 단발성 알림 스트림 처리.
- **멀티 타깃 호환:** 데스크톱(`tokio` feature + `SessionWakeHandle`/`poll_async_tasks`)과 웹(`wasm32` 로컬 스포너 `register_local_future_spawner`) 양쪽 빌드 호환성을 유지합니다.
