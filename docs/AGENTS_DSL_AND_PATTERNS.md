# KRui `.htmlx` DSL · 단방향 `Widget`/`View` 규약 (`AGENTS.md` §3 분리 문서)

> 루트 지침 요약은 [`../AGENTS.md`](../AGENTS.md), 전체 아키텍처 SSOT는 [`../ARCHITECTURE.md`](../ARCHITECTURE.md)를 참조하세요.

---

## 1. `.htmlx` 템플릿 문법 규약

- 각 컴포넌트 파일(`<name>.rs`)은 같은 디렉터리의 형제 `<name>.htmlx` 및 선택적 `<name>.css`와 1:1로 짝을 이룹니다.
- **단일 루트 요소**: 최상위 루트는 정확히 하나의 HTML5 요소여야 합니다(`<template>` 루트·복수 루트·`<ui-control>` 같은 가짜 래퍼 태그·`<style>` 태그·레거시 `gap="..."` 속성 금지).
- **텍스트 보간 & 속성 바인딩**:
  - 텍스트: `{expr}` (정체 불명 필드나 루프 변수 오타는 컴파일 에러; 리터럴 중괄호는 `&lbrace;` / `&rbrace;`).
  - 정적 문자열 속성: `type="password"`, `variant="primary"`, `label="저장"`, `placeholder="핀 입력"`. 커스텀 컴포넌트에서 비문자열 `Prop<T>`에 따옴표 문자열을 쓰면 `StaticStrPropTarget` 컴파일 에러로 차단됩니다.
  - 동적 속성/프롭: `id={item.id}`, `value={text}`, `checked={agreed}`, `disabled={fetching}`, `class={extra_class}`, `class.is-active={active}`, `style.--pct={pct_css}`, `ref={node_ref}`.
  - 디자인 프리뷰 전용 속성(`d:*`): 항상 따옴표 `"..."` (`d:text`, `d:value`, `d:src`, `d:if`, `d:count`, `d:class.<name>`, `d:prop.<name>`).
- **이벤트 바인딩**:
  - 지원 이벤트(`UiDomEventKind`): `@click`, `@input`, `@change`, `@keydown`, `@keyup`, `@focus`, `@blur`, `@submit`, `@reset`, `@pointerdown`/`@pointermove`/`@pointerup`/`@pointercancel`, `@dblclick`, `@contextmenu`, `@wheel` (와일드카드 허용 없음).
  - `@click.stop={handler}` / `@wheel.prevent={handler}` 수식어 지원.
  - 자동 디스패치 & 명시적 인자: `@select={on_chip_select}` (`fn(&mut self)`, `fn(&mut self, Payload)`, `KeyEvent` → `fn(&mut self, String)` 자동 연결) 또는 `@click={select_tab(0)}` (`$value`/`$event`, `bind:*`, 선행 `:`, `{{ }}` 전면 제거).
- **제어 흐름**:
  ```html
  <button type="button" disabled={fetching} @click={on_request_click}>
    <template if={fetching}>서비스 통신 중...</template>
    <template else>+ 새 컨트롤 받아오기</template>
  </button>

  <ul>
    <template each={item in items} key={item.id}>
      <item-chip id={item.id} title={item.title} @select={on_chip_select} />
    </template>
  </ul>
  ```
  - `<template each={...}>`는 `key={...}`가 필수입니다. 누락 시 컴파일 에러로 차단하며, 키 재정렬 시 `KeyedListState<AnyListKey, S>`가 기존 자식 상태와 DOM 노드를 보존합니다.

---

## 2. 단방향 `#[derive(Widget)]` / `#[derive(View)]` 컴포넌트 규약

| 구분 | 역할 | 허용 필드 | 금지 사항 |
|---|---|---|---|
| `#[derive(Widget)]` | 순수 UI 부품 (재사용 가능) | `Prop<T>`, `Emit<T>`, 로컬 UI 상태 | `Use<S>` 서비스 주입, `#[derive(View)]` 중첩 |
| `#[derive(View)]` | 화면/도메인 구역 조립 진입점 | `Use<dyn Svc>`, `Job<Self>`, `Prop<T>`, `Emit<T>`(중첩 자식 View용), 로컬 뷰 상태, 자식 `Widget`, 자식 `View` | 루트 `View`로 `launch` 시 `Emit<T>` 선언, 파일당 복수 컴포넌트 |

- **자식 `View` 중첩 & 통신 원칙**: 자식 `View`의 `Use<dyn Svc>` 바운드는 부모 `View`를 거쳐 루트 `ctx`의 `Provide<S>`로 컴파일 타임 전파됩니다. 자식 `View` → 부모 `View` 통보는 `Emit<T>` → `@event={handler}`(같은 턴 ②단계 드레인) 또는 `#[ui(two_way = "emit")]` 암시적 양방향(`active={tab}`)으로 처리하며, 형제 컴포넌트 간 통신은 공통 조상 `View`로 상태를 끌어올립니다(`Use<dyn Svc>`를 숨은 형제 이벤트 버스로 남용 금지).
- **초기화·기본값 매크로**: `#[ui(default = <expr>)]`(로컬/`Prop<T>`, 문자열 리터럴 자동 `String::from`)와 `#[ui(on_init = "method")]`(`create()` 직후·`mount()` 직전 1회 실행)를 지원합니다.
- **루트 `View` `Emit<T>` 차단**: 받을 부모가 없는 루트 `View`가 `Emit<T>`를 선언하면 `krui::launch` / `NativeApp::builder`에서 `RootViewHasNoEmit` 컴파일 에러로 차단됩니다.

- **포트 보호**: `Prop<T>`는 `Deref<Target = T>`만 구현해 자식의 외부 변이를 차단하며, 생성된 `__ui_set_prop_*` / `__ui_prop_slot_*` / `__ui_drain_emit_*` 메서드는 sealed `PortAccessToken`으로 외부 직접 호출을 막습니다.
- **가시성 격리**: `ui-macros`가 생성하는 `UiMountState*`와 `impl ComponentInstance`는 `const _: () = { ... };` 내부에 감싸여 모듈 네임스페이스를 오염시키지 않습니다.
- **비동기 & 협력적 취소**: 서비스 메서드는 `Async<T>`를 반환합니다. 장시간 작업은 `Async::new_cancellable(|flag: CancelFlag| async move { ... })`를 사용해 `Job::run` 재실행이나 컴포넌트 언마운트 시 즉시 작업을 중단합니다.

---

## 3. 동반 `.css` 스코핑 규칙 (`ui-macros::css_scope`)

- 컴포넌트 스타일시트는 `krui-css-engine`(`#![forbid(unsafe_code)]`)이 단독 파싱·캐스케이드합니다.
- `css_scope`는 다음 구문을 안전하게 스코핑합니다.
  - `;` 종료 구문형 at-rule(`@layer reset, components;`, `@import ...;`)이 뒤따르는 규칙을 삼키지 않도록 분리 처리.
  - 함수형 의사 클래스(`:is()`, `:where()`, `:not()`, `:has()`) 재귀 스코핑.
  - `:host` 및 커스텀 호스트 태그, `data-host-c`/`data-tag` 기반 `::part(name)` 격리(동일 `part` 속성을 가진 비호스트 형제 노드로의 누수 차단).
- 자식 컴포넌트에 외부 `:class`와 `Prop<T>`를 동시에 바인딩할 때 내부 클래스와 외부 클래스가 한 턴 안에 합쳐져 유지됩니다.

---

## 4. `UiTurnDriver` 4단계 턴 루프 & 이중 백엔드

`UiTurnDriver`는 `RetainedTreeBridge`를 통해 `ViewTreeBridge`(`krui-core::ViewTree`)와 `WebDomTreeBridge`(`krui-web::WebDomTree`)를 동일한 흐름으로 구동합니다.

1. 버퍼된 DOM 이벤트(`UiDomEventKind`) 및 완료된 `Job` 적용(`Job` 슬롯을 콜백 전에 먼저 비움).
2. 자식 `Emit<T>` 큐를 상위 핸들러로 드레인(`MAX_EMIT_DRAIN_PASSES = 32` 도달 시 `clear_pending_emits`로 잔여 큐 정리 및 `last_flush_hit_emit_cap()` 설정).
3. 변경된 `Prop<T>`·바인딩·키 `<template each>` 리스트 diff 반영.
4. 호스트(`ViewTree` 또는 `WebDomTree`)의 CSS restyle·레이아웃·프레젠테이션 수행.
