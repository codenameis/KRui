# KRui DSL v1 · 아키텍처 패턴 상세 규약 (`AGENTS.md` §3–§4 분리 문서)

> 루트 지침 요약은 [`../AGENTS.md`](../AGENTS.md), 전체 아키텍처 SSOT는 [`../ARCHITECTURE.md`](../ARCHITECTURE.md)를 참조하세요.

---

## 3. DSL 원칙 (KRui DSL v1 — `.krui` / `krui!`)

- 문법: HTML 태그 + `<style>` CSS + `{expr}` 바인딩. **HTML을 아는 사람이 처음 봐도 읽을 수 있어야 합니다.**
  - 정적 문자열 속성은 따옴표(`class="card"`, `type="password"`), 단일 표현식 속성은 **무따옴표 `{expr}`** 를 씁니다: `value={state.name}`, `disabled={!state.can_save}` (단일 표현식 따옴표 바인딩 `attr="{expr}"` 금지).
  - 이벤트는 소문자 HTML 이름을 씁니다: `onclick={...}`, `oninput={...}`, `onchange={...}`, `onkeydown={...}` (`on:*` 표기 금지).
  - 양방향 바인딩: `<input bind:value={sig} />`, `<input type="checkbox" bind:checked={flag} />` (`bind_value`/`bind-value` 금지).
  - 디렉티브: 조건부 클래스 `class:active={is_active}`, 단일 스타일 바인딩 `style:transform={tx}`, 액션 훅 `use:action={arg}`, 그리고 키 `<for each={...} key={...}>` 직계 항목 전용 `animate:flip`.
  - 텍스트 보간: `<p>안녕하세요, {state.name}님</p>`. 중괄호 문자 자체를 쓰려면 `{{`, `}}`를 씁니다.
  - 주석: `<!-- ... -->`
- **템플릿 식(`{...}`) 규칙:**
  - `.krui` 파일(`include_krui!`)과 프리뷰 인터프리터는 동일한 식 언어(경로 `state.cart.total`, 리터럴, `! && || == != < <= > >= + - * /`, 괄호, `<for>` 항목 변수, `Callback<T>`·등록된 메서드 호출, enum 경로)로 해석됩니다. 템플릿 내 `.set()` 상태 직접 변이와 비즈니스 분기는 금지합니다.
  - 트랙 2 인라인 `krui! { ... }` 매크로에서는 `on*={move || ...}` 클로저 바인딩을 직접 사용할 수 있습니다.
  - **무서비스 독립 프리뷰 & 일반 `impl` 핫패치 브리지**: `#[state_holder]`는 비공개 `service` 필드를 건너뛰고 `pub` 바인딩 필드 기본값(`PreviewDefault`)만으로 프리뷰 필드 레지스트리를 구성합니다(`Service` 목업·`State::new` 없이 단독 프리뷰 구동). `include_krui!`/`krui-compiler`는 동일 슬라이스 폴더 `state.rs` 일반 `impl`의 `pub fn(&self, ...)` 메서드를 정적 스캔해 핫패치 메서드 레지스트리를 자동 생성합니다(독립 프리뷰는 No-op 디버그 로거 연결).
- 제어 흐름은 **HTML 태그 형태**로 씁니다(템플릿 기호 `{#if}` 같은 것은 쓰지 않습니다).
  ```html
  <if test={state.is_logged_in}>
    <p>환영합니다, {state.user_name}님</p>
  <else-if test={state.is_loading}>
    <p>로그인 중...</p>
  <else>
    <button onclick={state.on_login}>로그인</button>
  </if>

  <ul>
    <for each={item in state.items} key={item.id}>
      <li class="row" animate:flip>{item.title}</li>
    </for>
    <empty>
      <li>항목이 없습니다</li>
    </empty>
  </ul>
  ```
  - `<else-if>`/`<else>`는 `<if>` 안에서 구분자 역할을 하며, 닫는 태그가 없습니다.
  - `<for>`의 `key`는 필수입니다. 키가 없으면 컴파일 에러를 냅니다(목록 갱신 성능과 입력 포커스 보존을 위해).
  - `<for>` 바로 뒤에 오는 `<empty>`는 목록이 비었을 때 표시됩니다.
  - `<if>`/`<for>`는 레이아웃 박스를 만들지 않습니다(자식이 부모에 직접 배치됨).
- 컴포넌트: 순수 마크업 컴포넌트는 `<component name="Card">…</component>` 또는 파일 단위(`Card.krui` → `<Card title={...}>…</Card>`)로 선언합니다(대문자 시작 태그). Rust `#[component]` 구조체는 `#[prop]` / `#[prop(default = ...)]` 필드만 외부 태그 속성으로 노출하고 나머지 필드는 내부 전용으로 캡슐화합니다. 컴포넌트 스타일은 클래스명 해싱 없이 `:where()`/`@scope`와 표준 CSS 캐스케이드 계층 `@layer tokens, base, components, utilities;`로 정렬해 외부 `.css`가 예측 가능하게 덮어쓸 수 있게 합니다. `unstyled` 옵션과 `<slot/>`/`<slot name="..."/>`을 지원합니다.
- **표준 순수 CSS 호환(목표 100%, 현행 실측 229/229 [100.0%]) + 자동 Fast-Path 최적화 원칙**:
  - **셀렉터**: 태그·`.class`·`#id`·`*`, 후손(`A B`)·자식(`A > B`)·인접/일반 형제(`+`, `~`) 결합자, 속성 부분 일치(`[attr^=.../$=.../*=...]`), `:hover`, `:focus`, `:focus-within`, `:placeholder-shown`, `:active`, `:disabled`, `:checked`, `:nth-child`, `:not()`, `:is()`, `:where()`, `:has()` 의사 클래스, 그리고 독립 레이아웃·페인트·애니메이션 박스로 동작하는 `::before`/`::after` 및 `::placeholder`·`::selection`·모달 `::backdrop`을 지원합니다. 컴파일 타임에 **셀렉터 의존성 플래그(Invalidation Map)** 를 생성해 일반 노드는 Fast-Path를 유지하고 동적 상태가 걸린 부모·형제 노드만 런타임에 선택적으로 재평가합니다.
  - **규칙·색상·레이아웃·타이포 스펙**: `@media`(색상 스킴·모션 감소[`prefers-reduced-motion`는 웹 외 타깃에서 컴파일러가 `:root:where([data-krui-motion="reduce"])`로 재작성]·뷰포트·`hover`/`pointer`), `@layer tokens, base, components, utilities;`, `@import`(파일 기반 시트; 외부 링크 시트 내 중첩 `@import`는 엔진 백로그), `@supports`(선언 컴파일러 판정), `@property`, `@keyframes`, CSS Color 4/5(`oklch`/`oklab`/`hwb`, 공백·슬래시 알파, `color-mix`, 상대 색상 `from`, `light-dark()`, `currentColor`, wgpu 선형/sRGB 이중 감마 보정 방지), 단위·수식(`rem`/`em`/`vw`/`vh`/`vmin`/`vmax`/`dvh`/`svh`/`%`, 컨테이너 단위 `cqw`/`cqh`/`cqi`/`cqb`, `calc`/`min`/`max`/`clamp`), `block`/`inline-block`/`contents`(`display: table` 계열→Grid/Flex 매핑, `float`/`clear`→비차단 경고+폴백), `fixed`/`sticky`, `overflow-x`/`overflow-y`, `content-visibility: auto` + `contain-intrinsic-size`(오프스크린 스킵), `appearance: none`, `aspect-ratio`, 타이포그래피(`line-height`, `word-break`/`overflow-wrap`, `line-clamp`/`-webkit-line-clamp`, `font-variation-settings`, OpenType `liga`), `@container` 크기 쿼리, CSS `filter`를 구현하며, 복합 `clip-path`·`conic-gradient`·원근 3D 투영은 `docs/ENGINE_LIMITS.toml`에 추적합니다.
- 테마 스타일시트는 **토큰(CSS 변수)과 태그 기본값**만 정의합니다. `.row` 같은 앱 클래스를 넣지 않습니다.

---

## 4. 아키텍처 패턴 (Slim `#[state_holder]` 4계층 규약 · 상세 SSOT: `ARCHITECTURE.md` §3)

- **북극성 & 동결 코어**: `.krui`는 Rust 재컴파일 없는 즉시 핫패치·라이브 프리뷰와 수십 개 독립 패널의 수평 확장을 목표로 합니다. **`krui-core`, `krui-layout`, `krui-stylo-bridge`, `krui-renderer`는 변경 0개 동결**하며 모든 개편은 `krui-signals`, `krui-macros`, `krui-compiler`, `krui-preview`, `crates/ui`, `features/*` 내부에서만 완결합니다.
- **불변 4계층(+ 구역 조립 진입점)**:
  1. **View (`src/features/<name>/view.krui`)**: 레이아웃, `{state.*}` 바인딩, 순수 부품 및 데이터 조건 기반 하위 구역 마운트만 담당(`.set()` 변이·비즈니스 분기 금지).
  2. **Component 순수 부품 (`crates/ui/`, `src/ui/`)**: 범용 컨트롤(`Switch`, `Button` 등). 로컬 UI 상태(호버·포커스·애니메이션)와 외부 값 구독만 허용하며, **외부 바인딩 값 코드 갱신 시 이벤트를 재발생시키지 않고 실제 사용자 직접 조작 시에만 이벤트 발생**. `Service`·`#[state_holder]`·도메인 DTO 금지.
  3. **구역 진입점 (`src/features/<name>.rs`)**: 현행 `#[component]`를 유지하되 `crates/ui`와 엄격 분리. DI(`use_service`)에서 단일 조합 `Service`를 꺼내 `State::new`에 주입 후 `include_krui!("./view.krui")`로 마운트하며 `mod state;`는 항상 비공개(상위 대시보드 레이아웃은 `state.rs` 없이 조립만 가능; 신규·수정 슬라이스는 `mod.rs` 대신 파일 모듈 사용).
  4. **정통 Slim `#[state_holder]` (`src/features/<name>/state.rs`)**: MVU `Action` enum·`Callback` 나열형 배선판 기각. **`pub` 반응형 필드 + 일반 `impl` `pub fn(&self, ...)` + 비공개 단일 조합 `Service`(≤ 1)** 로 구성하고 독립 구역(섹션·패널) 단위로 수평 분할("1 화면 = 1 거대 홀더" 금지).
  5. **Service (`src/services/`)**: 순수 표준 Rust(`std::future::Future`, `futures_core::Stream`) 인터페이스만 노출(`tokio`는 인프라 구현체 내부 격리). `!Send + !Sync` 8바이트 창-세션 핸들인 `Signal`/`ReadSignal`을 `Send + Sync` `Service`가 보유·반환하는 것을 전면 금지.
- **God Presenter 원천 차단 6대 물리 강제 장치**:
  1. `pub` 필드 화이트리스트(`KruiBindingField`): `Signal`, `ReadSignal`, `Computed`, `AsyncQuery`, `AsyncCommand`, `AsyncWatch` 6종만 허용(중첩 홀더·`Vec`/`HashMap` 캐시 금지).
  2. 단일 홀더 `pub` 필드 하드 상한 **최대 6개** 초과 시 컴파일 에러.
  3. 비공개 `Service` 필드 **최대 1개**(`Arc<dyn ...>`) 초과 시 컴파일 차단.
  4. **단일 어트리뷰트화 & 레거시 폐기**: `#[state_holder]`는 `struct`에만 1줄 부착(`Clone` 자동 도출). `#[state_holder] impl`, `#[inject]`, `#[default = ...]`, `#[state_holder(from = ...)]`, `FromAppState` 주입, 행 DTO `#[state_holder]` 부착은 전면 폐기하고 `<for>` 행 DTO·도메인 Enum은 `#[derive(KruiValue)]` 전용으로 분리.
  5. 외부 Props 상태 변이 차단: 읽기 전용 `ReadSignal<T>`(`Copy`, 0-alloc)만 전달 허용.
  6. 정적 게이트(`tests/probe_and_bench_gates.rs`): `features/*/state.rs` 내 `spawn_tokio_task` 직접 호출, `crates/ui`의 `services`/`features` import·`use_service` 호출, `AppServices` 통째 보유, 전역 God-Object(`ShowcaseState` 형태) 금지.
- **홀더 간 통신 3대 허용 경로 & 무서비스 프리뷰/핫패치**:
  - (1) 1~2단계 구역은 Props로 `ReadSignal<T>`/`Callback<T>`/원시 ID만 전달(부모의 자식 홀더 소유 금지), (2) 3단계+ 트리는 좁은 Scoped 핸들만 서브트리 `Scope`에 지역 제공, (3) 다중 패널 공유 시 홀더 간 직접 참조 대신 공유 서비스 스트림을 각 세션에서 `AsyncWatch`(최신값 병합) / `AsyncSubscription`(단발 알림)으로 구독.
  - `#[state_holder]`는 비공개 `service`를 스킵하고 `PreviewDefault`로 무서비스 독립 프리뷰를 구동하며, `include_krui!`/`krui-compiler`는 동일 폴더 `state.rs` 일반 `impl` `pub fn(&self, ...)`를 정적 스캔해 핫패치 메서드 레지스트리를 자동 브리지합니다.
- **트랙 2 · 비동기(Step 2 계약) · 라우터 코어**:
  - **트랙 2 (`#[krui_fn] pub fn` / `#[component] pub fn`)**: Setup-Once 함수 컴포넌트(`signal`/`computed`/`effect`/`resource`/`on_frame`/`provide_service`/`use_service`/`provide_shared`/`use_shared`/`use_navigator`, 인라인 `krui! { ... }`).
  - **비동기 프리미티브 계약**: `ReadSignal<T>`, `AsyncQuery<T, E>`(Latest-Wins 세대 토큰·즉시 Abort·`refetch`), `AsyncCommand<T, E>`(`DropWhilePending`/`CancelPrevious`·UI 로컬 `!Send` `on_done`), `AsyncWatch<T>`(최신값 1개 병합·`Scope` 해제 시 스트림 Drop), `AsyncSubscription`은 모두 `Copy + !Send + !Sync` 핸들. 생성 시 `ScopeId`·`SessionWakeHandle`을 캡처해 프리미티브당 단일 취소 슬롯만 재사용하고 `scope.dispose()` 후 지연 결과의 죽은 `SignalId` 갱신을 차단하며 `tokio` + `wasm32` 양쪽 호환.
  - **라우터**: Keep-Alive `Router<R>` / `Navigator<R>` / `<RouterOutlet router={router} />`.
