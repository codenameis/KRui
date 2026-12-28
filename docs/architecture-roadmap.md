# KRui 아키텍처 전수 감사 및 리팩터링 로드맵 (`Architecture Audit & Roadmap`)

> 본 문서는 **Read-Only 정적 전수 감사** 결과물이며, 추측이나 교과서적 이상향 없이 실제 `cargo metadata` 및 워크스페이스 내 모든 `src/**/*.rs` 소스 코드에서 검증된 의존성과 결함만을 기록합니다.

---

## 1. 문서 메타데이터 & 감사 기준점

### 1.1 감사 스냅샷 메타데이터

| 항목 | 기준값 | 검증 명령 / 근거 |
|---|---|---|
| **감사 일시** | `2026-12-27 10:38 KST` (`2026-12-27T10:38:00+09:00`) | 로컬 시스템 시각 |
| **기준 브랜치 / 커밋** | `main` @ `0594e8c` | `git branch --show-current` / `git rev-parse --short HEAD` |
| **워킹트리 변경 상태** | 추적 파일 `527`개 수정 상태 (`M`) | `git status --porcelain` (본 감사는 `.rs`/`Cargo.toml` 무수정 Read-Only 수행) |
| **워크스페이스 멤버 수** | **총 `21`개 크레이트** (루트 `krui` + `apps/showcase` + `crates/*` 19개) | `cargo metadata --no-deps --format-version 1` |
| **정적 분석 보조 도구** | `cargo metadata` (사용), `cargo-modules`/`arch-lint`/`boundary`/`a2m` (`NOT_FOUND`) | `Get-Command` 확인 (임의 설치 없음, 자체 AST/정규식 전수 스캐너 병행) |
| **추론된 아키텍처 기준 모델** | **4-Layer Functional-Core / Imperative-Shell (이중 백엔드 Retained UI 아키텍처)** | `L4 Host/App Shell` -> `L3 Frontend & Infra Adapter` -> `L2 Retained Domain/Engine Core` -> `L1 Pure Foundation` |

### 1.2 기대 의존 방향 및 계층 정의

프로젝트 실제 구조(`RetainedTreeBridge` 기반 네이티브 `ViewTree` + 브라우저 `WebDomTree` 이중 백엔드)에서 도출된 기준 계층은 아래 4계층(표준 3계층 `Shell/Interface -> Infra/Adapter -> Core/Domain`에 순수 값·반응형 커널 `Foundation`을 분리한 형태)이다.

1. **L4 — App & Platform Host Shells (`Shell / Entrypoints`):** 애플리케이션 진입점(`krui-showcase`, `krui-bench`) 및 OS/엔진 이벤트 루프·스왑체인 호스트(`krui-winit`, `krui-engine-host`, `krui-bevy`, `krui-kms`, `krui-android-ffi`). DI 조립부(`main.rs`)의 와이어링은 레이어 우회 예외로 인정한다.
2. **L3 — Declarative Frontend & Infra Adapters (`Interface / Adapter`):** `.htmlx` 단방향 컴포넌트 런타임(`ui`) 및 컴파일 타임 매크로(`ui-macros`), GPU/CPU 렌더러 어댑터(`krui-renderer`), 브라우저 DOM 어댑터(`krui-web`), HTTP/디스크 에셋 로더(`krui::http_asset_loader`). 하위 L2/L1 계약에만 의존해야 하며 L4 특정 플랫폼 호스트를 역참조해서는 안 된다.
3. **L2 — Retained Domain & Engine Core (`Core / Domain`):** 플랫폼 중립 뷰 트리·입력·IME·장면 조립(`krui-core`), 단일 CSS 엔진(`krui-css-engine`), 레이아웃 솔버(`krui-layout`), 텍스트 셰이핑(`krui-text`), 접근성 트리(`krui-a11y`), 차트 도메인(`krui-charts`). 파일시스템·네트워크·환경변수·전역 OS 스레드에 직접 결합되지 않아야 한다.
4. **L1 — Pure Foundation Primitives (`Foundation`):** 순수 CSS 값·기하 모델(`krui-style`), 세션 격리 반응형 프리미티브(`krui-signals`), 백엔드 중립 공유 데이터·이벤트 계약(`krui-ui-types`). 상위 어떤 계층도 역참조하지 않는다.

### 1.3 누락 검증 카운트 (`전체 모듈 수 == 매핑 완료 + 미분류`)

- **검증 공식:** **`전체 src/**/*.rs 모듈 수 (658) == 계층 매핑 완료 (655) + 미분류·경계 모호 (3)`** (오차 `0`, 누락 `0`)
- 참고: `src/` 외부의 통합 테스트·벤치마크 파일(`tests/**/*.rs`, `crates/*/tests/**/*.rs`, `crates/*/benches/**/*.rs`)은 총 `90`개이며, 저장소 전체 `.rs` 파일 총합은 `658 + 90 = 748`개다.

| 계층 구분 | 소속 크레이트 / 서브트리 | `src/**/*.rs` 모듈 수 | 비고 |
|---|---|---:|---|
| **L4. App & Host Shells** | `krui-showcase`(13), `krui-winit`(23), `krui-engine-host`(3), `krui-bevy`(5), `krui-kms`(7), `krui-android-ffi`(8), `krui` `src/bin/krui-bench/*`(6) | **65** | 실행 진입점 및 OS/3D 호스트 셸 |
| **L3. Frontend & Infra Adapters** | `ui` 코어·브리지·데스크톱 런처(9), `ui-macros`(15), `krui-renderer`(79), `krui-web`(32), `krui` `src/http_asset_loader*`(5) | **140** | `ui/src/desktop.rs`(1)는 `A-01` 경계 위반으로 적발 |
| **L2. Retained Domain & Engine Core** | `krui-core`(146), `krui-css-engine`(96), `krui-layout`(5), `krui-text`(33), `krui-a11y`(1), `krui-charts`(58) | **339** | 순수 도메인/엔진 코어 (`A-02`~`A-06` 적발 구간) |
| **L1. Pure Foundation Primitives** | `krui-style`(49), `krui-signals`(30), `krui-ui-types`(32) | **111** | 값 모델·반응형 아레나·공유 타입 (`B-01`/`B-03` 적발) |
| **미분류 · 경계 모호 (`Ambiguous`)** | `src/lib.rs`(1), `crates/ui/src/harness.rs`(1), `crates/integration-tests/src/lib.rs`(1) | **3** | §7에 미분류 사유 및 처리 방향 상세 기술 |
| **합계 (검증 완료)** | **21개 워크스페이스 크레이트 전수** | **658** | **`658 == 655 + 3` 일치 확인** |

### 1.4 양축(Axis A vs Axis B) 이슈 현황 및 종합 균형 판정

| 진단 축 | Critical | High | Medium | 합계 | `Do Now` (즉시 개선) | `Leave As-Is` (유지 권고) |
|---|---:|---:|---:|---:|---:|---:|
| **Axis A (경계 붕괴 · 순환 · 코어 I/O 오염)** | 2 | 4 | 2 | **8** | **7** (`A-01`~`A-07`) | **1** (`A-08`) |
| **Axis B (과잉 계층 · 통과 래퍼 · 고아 트레이트)** | 0 | 2 | 3 | **5** | **5** (`B-01`~`B-05`) | **0** *(정당 추상화 4군 §4.3 별도 분류)* |
| **총계** | **2** | **6** | **5** | **13** | **12** | **1 (+ 정당 추상화 4군)** |

**종합 균형 판정:**
KRui는 21개 크레이트 수준에서는 순환 의존이 0건이고 `#![forbid(unsafe_code)]`(유일 예외 `krui-android-ffi` `#![deny(unsafe_code)]`, 직접 `unsafe {}` 0블록)와 프로덕션 파일당 `<= 450` LOC 규율을 매우 엄격하게 지키고 있다. 그러나 실제 결함 분포는 **Axis A(코어 내부 경계 침식 및 호스트 역참조) 60% : Axis B(전환기 잔존 래퍼 및 다단계 위임) 40%** 의 불균형을 보인다. 구체적으로 **Axis A**에서는 ① `krui-core`가 `AssetLoader` 경계를 우회해 `std::fs`·`std::env`·`Instant::now` 및 영구 전역 `OnceLock` 스레드 풀을 직접 호출하고(`A-02`, `A-03`), ② `view_tree` 내부 6개 형제 서브시스템 130개 파일이 단일 강결합 순환(SCC)으로 얽혀 있으며(`A-04`), ③ `ui -> krui-winit` 호스트 역참조(`A-01`) 및 `krui-a11y`/`krui-renderer -> krui-layout`/`krui-core` 과잉 결합(`A-05`)이 컴파일 경계를 무너뜨리고 있다. 동시에 **Axis B**에서는 구형 `.krui` 컴파일러 폐기 후 남은 미사용 호환 트레이트 4개 모듈(`B-01`), `EngineUiHost`를 77% 그대로 위임하는 `BevyInPassHudHost` 래퍼(`B-02`), 4~5단계 중복 `pub use` 재노출(`B-04`), 그리고 `ViewTree -> ViewTreeInner -> DomStore(79%) -> ElementNode(85%) -> NodeFlags`로 이어지는 5단계 얇은 프록시 체인(`B-05`)이 변경 증폭을 유발하므로, **코어 순수성·단방향 경계 복원(Phase 1~2) 후 전환기 껍데기 평탄화(Phase 3)** 순서로 최소 침습 정비하는 것이 최적이다.

---

## 2. As-Is vs To-Be 한눈에 비교

### 2.1 [L1 As-Is] 현재 전체 구조 및 문제점

```mermaid
flowchart TB
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87
    classDef improved fill:#d1fae5,stroke:#059669,stroke-width:2px,color:#065f46
    classDef ambiguous fill:#fef3c7,stroke:#d97706,stroke-width:2px,color:#78350f

    subgraph L4["L4. App & Platform Host Shells (65 modules)"]
        krui_showcase["krui-showcase (13)"]
        krui_bench["krui::bin/krui-bench (6)"]
        krui_winit["krui-winit (23)"]
        krui_engine_host["krui-engine-host (3)"]
        krui_bevy["krui-bevy (5) [B-02]"]:::bloat
        krui_kms["krui-kms (7)"]
        krui_android_ffi["krui-android-ffi (8)"]
    end

    subgraph AMB["Ambiguous / Multi-Layer & Verification (3 modules)"]
        krui_root["krui src/lib.rs (1) [A-07]"]:::ambiguous
        ui_harness["ui::harness (1) [A-07]"]:::ambiguous
        krui_integration_tests["krui-integration-tests (1)"]:::ambiguous
    end

    subgraph L3["L3. Declarative Frontend & Infra Adapters (140 modules)"]
        ui["ui (9) [A-01: desktop.rs]"]:::violation
        ui_macros["ui-macros (15)"]
        krui_renderer["krui-renderer (79) [A-05]"]:::violation
        krui_web["krui-web (32)"]
        http_loader["krui::http_asset_loader (5) [A-07]"]:::ambiguous
    end

    subgraph L2["L2. Retained Domain & Engine Core (339 modules)"]
        krui_core["krui-core (146) [A-02/03/04, B-04/05]"]:::violation
        krui_layout["krui-layout (5)"]
        krui_css_engine["krui-css-engine (96) [A-06]"]:::violation
        krui_text["krui-text (33) [A-03]"]:::violation
        krui_a11y["krui-a11y (1) [A-05]"]:::violation
        krui_charts["krui-charts (58)"]
    end

    subgraph L1["L1. Pure Foundation Primitives (111 modules)"]
        krui_ui_types["krui-ui-types (32) [B-01/B-03]"]:::bloat
        krui_signals["krui-signals (30)"]
        krui_style["krui-style (49)"]
    end

    os_io["OS FS / Env / WallClock / Global Threads"]:::violation

    krui_showcase --> ui
    krui_showcase --> krui_web
    krui_bench --> krui_root
    krui_winit --> krui_core
    krui_winit --> krui_renderer
    krui_winit --> krui_a11y
    krui_engine_host --> krui_core
    krui_engine_host --> krui_renderer
    krui_kms --> krui_core
    krui_kms --> krui_renderer
    krui_android_ffi --> krui_core
    krui_android_ffi --> krui_renderer
    ui --> ui_macros
    ui --> krui_core
    ui --> krui_web
    ui --> ui_harness
    ui_macros --> krui_css_engine
    krui_web --> krui_ui_types
    krui_web --> krui_signals
    krui_web --> krui_style
    http_loader --> krui_ui_types
    krui_core --> krui_css_engine
    krui_core --> krui_layout
    krui_core --> krui_text
    krui_core --> krui_a11y
    krui_core --> krui_signals
    krui_core --> krui_style
    krui_layout --> krui_css_engine
    krui_layout --> krui_style
    krui_css_engine --> krui_style
    krui_text --> krui_style
    krui_charts --> krui_ui_types
    krui_charts --> krui_signals
    krui_charts --> krui_style
    krui_ui_types --> krui_style
    krui_integration_tests --> krui_root
    krui_integration_tests --> ui
    ui -. "A-01: 역방향 호스트 참조 (desktop.rs)" .-> krui_winit
    krui_core -. "A-02: 직접 std::fs + 전역 OnceLock 스레드풀" .-> os_io
    krui_core -. "A-03: 암묵적 std::env + Instant::now" .-> os_io
    krui_text -. "A-03: OS 폰트 std::fs/env 직접 스캔" .-> os_io
    krui_core -. "A-04: view_tree 6서브시스템 130파일 순환" .-> krui_core
    krui_a11y -. "A-05: LayoutRect 1개 때문에 결합" .-> krui_layout
    krui_renderer -. "A-05: PaintScene 때문에 코어 전체 결합" .-> krui_core
    krui_renderer -. "A-05: LayoutRect 재노출 경유 결합" .-> krui_layout
    krui_css_engine -. "A-06: cascade-computed_style-prop 6모듈 순환" .-> krui_css_engine
    krui_root -. "A-07: L1~L4 전 계층 파사드+HTTP+벤치 혼재" .-> krui_winit
    krui_ui_types -. "B-01/B-03: 미사용 .krui 트레이트 + FrameClockExt" .-> krui_signals
    krui_bevy -. "B-02: mode_b 77% 통과 래퍼 + 중복 DTO" .-> krui_engine_host
    krui_core -. "B-04: canvas_2d/media 다중 재노출 바운싱" .-> krui_ui_types
    krui_core -. "B-05: DomStore(79%)/ElementNode(85%) 5단 위임" .-> krui_core

    linkStyle 37 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 38 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 39 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 40 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 41 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 42 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 43 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 44 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 45 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 46 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 47 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 48 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 49 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 50 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
```

### 2.2 [L1 To-Be] 개선 후 목표 구조 (`Do Now` 12건 최소 침습 해결)

```mermaid
flowchart TB
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87
    classDef improved fill:#d1fae5,stroke:#059669,stroke-width:2px,color:#065f46
    classDef ambiguous fill:#fef3c7,stroke:#d97706,stroke-width:2px,color:#78350f

    subgraph L4["L4. App & Platform Host Shells (Env/FS/Clock Config 주입)"]
        krui_showcase["krui-showcase"]:::improved
        krui_bench["krui-bench"]
        krui_winit["krui-winit (+ ui desktop launcher)"]:::improved
        krui_engine_host["krui-engine-host"]
        krui_bevy["krui-bevy (mode_a ECS + EngineUiHost 직접 재노출)"]:::improved
        krui_kms["krui-kms"]
        krui_android_ffi["krui-android-ffi"]
    end

    subgraph VERIFY["Verification & Explicit Facade"]
        krui_root["krui (순수 재노출 파사드, HTTP 어댑터 분리)"]:::improved
        krui_integration_tests["krui-integration-tests (+ ui/test-harness)"]:::improved
    end

    subgraph L3["L3. Declarative Frontend & Infra Adapters"]
        ui["ui (순수 프런트엔드 런타임, winit 제거)"]:::improved
        ui_macros["ui-macros"]
        krui_renderer["krui-renderer (krui-layout/core 결합 해제)"]:::improved
        krui_web["krui-web"]
        asset_adapters["http_asset_loader + FsAssetLoader (AssetLoader 구현)"]:::improved
    end

    subgraph L2["L2. Retained Domain & Engine Core (100% Sans-IO & Acyclic Subsystems)"]
        krui_core["krui-core (Sans-IO, 6서브시스템 DAG, 2~3단 접근)"]:::improved
        krui_layout["krui-layout"]
        krui_css_engine["krui-css-engine (cascade-style 순환 제거)"]:::improved
        krui_text["krui-text (폰트 바이트/경로 외부 주입)"]:::improved
        krui_a11y["krui-a11y (krui-style 직접 참조)"]:::improved
        krui_charts["krui-charts"]
    end

    subgraph L1["L1. Pure Foundation Primitives (레거시 .krui 트레이트 제거)"]
        krui_ui_types["krui-ui-types (+ 순수 PaintScene 계약, 레거시 제거)"]:::improved
        krui_signals["krui-signals"]
        krui_style["krui-style"]
    end

    krui_showcase == "T-06: winit 호스트 정방향 런처 호출" ==> krui_winit
    krui_showcase --> ui
    krui_showcase --> krui_web
    krui_bench --> krui_root
    krui_winit == "T-06: ui ViewRoot 정방향 호스팅" ==> ui
    krui_winit == "T-01/T-02: FsAssetLoader + Env/Clock Config 주입" ==> krui_core
    krui_winit --> krui_renderer
    krui_winit --> krui_a11y
    krui_winit --> asset_adapters
    krui_engine_host --> krui_core
    krui_engine_host --> krui_renderer
    krui_bevy == "T-09: mode_b 통과 래퍼 제거 후 직접 재노출" ==> krui_engine_host
    krui_kms --> krui_core
    krui_kms --> krui_renderer
    krui_android_ffi --> krui_core
    krui_android_ffi --> krui_renderer
    ui --> ui_macros
    ui --> krui_core
    ui --> krui_web
    ui_macros --> krui_css_engine
    krui_renderer == "T-05: 순수 PaintScene 계약만 소비" ==> krui_ui_types
    krui_renderer == "T-05: LayoutRect 정본 직접 참조" ==> krui_style
    krui_renderer --> krui_text
    krui_web --> krui_ui_types
    krui_web --> krui_signals
    krui_web --> krui_style
    asset_adapters == "T-01/T-07: 로컬/원격 AssetLoader 단일 구현 경계" ==> krui_ui_types
    krui_core --> krui_css_engine
    krui_core --> krui_layout
    krui_core --> krui_text
    krui_core --> krui_a11y
    krui_core == "T-01/T-03/T-10: AssetLoader 위임 + 내부 DAG/평탄화" ==> krui_ui_types
    krui_core --> krui_signals
    krui_core --> krui_style
    krui_layout --> krui_css_engine
    krui_layout --> krui_style
    krui_css_engine == "T-04: OutlineMeta/logical_prop 분리로 무순환" ==> krui_style
    krui_text == "T-02: 호스트 폰트 소스 주입으로 FS/Env 분리" ==> krui_style
    krui_a11y == "T-05: krui-layout 끊고 LayoutRect 직접 참조" ==> krui_style
    krui_charts --> krui_ui_types
    krui_charts --> krui_signals
    krui_charts --> krui_style
    krui_ui_types == "T-08: 레거시 .krui 트레이트 4종 제거" ==> krui_style
    krui_ui_types --> krui_signals
    krui_integration_tests == "T-07: test-harness 피처 전용 활성화" ==> ui
    krui_integration_tests --> krui_root

    linkStyle 0 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 4 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 5 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 11 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 20 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 21 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 26 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 31 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 36 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 37 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 38 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 42 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 44 stroke:#059669,stroke-width:3px,color:#059669
```

### 2.3 구조 변경 매핑 표 (Traceability Matrix)

| 태스크 ID | 해결 이슈 | As-Is (현재) | To-Be (목표) | 기대 효과 |
|---|---|---|---|---|
| **T-01** | `A-02` | `krui-core`가 `image_load.rs`·`svg_loader.rs`·`primitives.rs`에서 직접 `std::fs` 호출 및 `asset_pool.rs`에 전역 `OnceLock` 4-워커 OS 스레드 생성 | 로컬 파일 읽기·경로 검증을 `AssetLoader` 구현체(`FsAssetLoader`)로 통합하고 비동기 스케줄링을 호스트 실행기 인터페이스로 위임 | `krui-core` 내 `std::fs`·전역 OS 스레드 0건 달성, 임베디드/VR/모바일 샌드박스 이식성 확보 |
| **T-02** | `A-03` | `ViewTree::new()` 및 `krui-text`가 암묵적으로 `std::env::var` 6종, `Instant::now()`, OS 폰트 디렉터리 `std::fs::read_dir` 호출 | 환경변수·시계·시스템 폰트 탐색을 L4 호스트 초기화로 이동하고 코어에는 명시적 `ResolvedMemoryBudget`·타임스탬프·폰트 소스 주입 | 동일 입력 100% 결정론적 테스트 보장 및 도메인 코어의 환경 의존성 제거 |
| **T-03** | `A-04` | `krui-core::view_tree` 내 6개 형제 서브시스템(`dom`, `style_bridge`, `ime`, `input`, `controls`, `paint_scene`) 130개 파일이 상호 참조해 단일 SCC 형성 | `TextEditData`·`ScrollData`·`StackingCounterDelta`·`range_math`·3D 히트 기하를 하위로 내리고 `dom <- style_bridge <- {ime,controls} <- input <- paint_scene` 단방향화 | 서브시스템 단위 독립 추론·리팩터링 가능, 코어 내부 순환 SCC `130 -> 0` 해소 |
| **T-04** | `A-06` | `krui-css-engine`의 `computed_style -> prop_paint::OutlineMeta` 및 `prop_paint -> cascade::canonical_physical_prop` 역참조로 6개 탑레벨 모듈 순환 | `OutlineMeta`를 `computed_style`로, 논리-물리 속성 매핑 함수를 리프 모듈로 이동 | `krui-css-engine` 탑레벨 서브시스템 완전 무순환(Acyclic) 달성 |
| **T-05** | `A-05`, `B-04` | `krui-a11y`와 `krui-renderer`가 `LayoutRect` 1개 때문에 `krui-layout`(`+ krui-css-engine`) 의존, `krui-renderer`가 `PaintScene` 때문에 `krui-core` 전체 의존 및 다중 재노출 | `krui-a11y`·`krui-renderer`가 `krui-style::LayoutRect` 직접 참조, 순수 `PaintScene` 계약을 `krui-ui-types`로 하향 이동, `krui-core::{canvas_2d, media}` 빈 재노출 제거 | `krui-a11y` 컴파일 트리에서 CSS/Taffy 완전 제거, `krui-core`와 `krui-renderer` 병렬 빌드 가능 |
| **T-06** | `A-01` | `crates/ui/src/desktop.rs`가 `krui-winit`·`tokio`를 하위 의존성으로 참조(`Frontend L3 -> Host L4` 역전) | `desktop.rs` 런처를 상위 `krui-winit`(선택 피처 `ui-host`)로 이동해 `L4 krui-winit -> L3 ui -> L2 krui-core` 정방향 복원 | `ui` 크레이트가 OS 창 시스템(`winit`)과 완전 분리된 순수 프런트엔드 런타임으로 정화 |
| **T-07** | `A-07` | `ui::harness`(`tokio::runtime::Builder` 포함)가 프로덕션 `ui`에 상시 노출, 루트 `krui`에 파사드·`http_asset_loader`(`ureq`/FS)·`krui-bench` 혼재 | `ui::harness`를 `test-harness` 피처로 게이팅하고, `http_asset_loader`를 인프라 어댑터 모듈/크레이트 경계로 분리 | 프로덕션 빌드 바이너리·의존성 오염 차단 및 루트 파사드 단일 책임 회복 |
| **T-08** | `B-01`, `B-03` | 폐기된 구형 `.krui` 전용 트레이트·모듈(`binding_field`, `template_scalar`, `for_key`, `FallbackDirectiveArg`) 잔존 및 단일 구현 `FrameClockTransformExt` 유지 | 프로덕션 호출처 0곳인 레거시 `.krui` 호환 모듈 4종 삭제 및 `FrameClockTransformExt`를 일반 함수로 인라인 | 불필요한 공개 타입·트레이트 약 750 LOC 제거 및 `krui-ui-types <-> krui-signals` 결합 최소화 |
| **T-09** | `B-02` | `krui-bevy::mode_b`의 `BevyInPassHudHost`(통과 비율 `77%`)가 `EngineUiHost`를 1줄 단순 위임하고 `BevyHudConfig`가 `EngineHostConfig`를 1:1 복사 | `mode_b.rs` 껍데기 래퍼·중복 DTO를 제거하고 `krui_engine_host::{EngineUiHost, EngineHostConfig}` 직접 재노출(포인터 보조만 통합) | 중복 호스트 래퍼 계층 1개 완전 제거, `EngineUiHost` API 변경 시 이중 수정 방지 |
| **T-10** | `B-05` | `ViewTreeBridge -> ViewTree -> ViewTreeInner -> DomStore(sparse_ops 79%) -> ElementNode(node 85%) -> NodeFlags` 5~6단계 얇은 위임 체인 | 크레이트 내부(`pub(crate)`)에서 `sparse_ops.rs` 1줄 프록시 22개 및 `ElementNode` 플래그 프록시 34개를 필드/`NodeFlags` 직접 접근으로 평탄화 | 노드 플래그/희소 컴포넌트 추가 시 수정 파일 수 `5개 -> 2개`로 감소, 호출 깊이 `5단 -> 2~3단` 단축 |

---

## 3. 상세 진단 다이어그램 (현재 기준)

### 3.1 [L2 As-Is] 계층별 내부 상세도 (전 크레이트 · 658개 모듈 매핑)

#### (1) L4 — App & Platform Host Shells (`65` modules) + Ambiguous/Verification (`3` modules)

```mermaid
flowchart TB
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87
    classDef ambiguous fill:#fef3c7,stroke:#d97706,stroke-width:2px,color:#78350f

    subgraph SHOWCASE["krui-showcase (13 modules)"]
        sc_bins["main.rs + bin/krui-showcase-wasm (2)"]
        sc_lib["lib.rs: ShowcaseApp DI (1)"]
        sc_pages["ui/pages: main_page, stress_panel + mod (4)"]
        sc_ctrls["ui/controls: item_chip, stress_metric_card + mod (3)"]
        sc_bench["stress_bench + grid_view + wasm_chunked (3)"]
    end

    subgraph WINIT["krui-winit (23 modules)"]
        wi_entry["lib.rs + launch.rs + session.rs (3)"]
        wi_loop["window_loop* (4) + multi_window* (3) (7)"]
        wi_frame["frame_pacing* (4) + cursor_routing* (2) (6)"]
        wi_os["ime_adapter + clipboard + softbuffer_presenter (3)"]
        wi_tray["app_icon* (2) + tray + tray_host (4)"]
    end

    subgraph ENG_BEVY["krui-engine-host (3) & krui-bevy (5)"]
        eh_all["engine-host: lib, raw_wgpu, main (3)"]
        bv_core["bevy: lib, ecs_sync, bevy_world, mode_a (4)"]
        bv_mode_b["bevy::mode_b: BevyInPassHudHost (1) [B-02: 77% 통과]"]:::bloat
    end

    subgraph KMS_AND["krui-kms (7) & krui-android-ffi (8) & krui-bench (6)"]
        kms_all["kms: lib, main, host, commit_planner, drm_sink, evdev_input, flush_worker (7)"]
        and_all["android-ffi: lib, jni_entrypoints, owner, session*(2), ime_bridge, wear_host, widget_host (8)"]
        bench_all["krui::bin/krui-bench: main, css_stress*(2), stress*(3) (6)"]
    end

    subgraph AMB_L2["미분류·경계 모호 (3 modules)"]
        amb_root["krui src/lib.rs (1) [A-07: 전 계층 파사드]"]:::ambiguous
        amb_harness["ui::harness (1) [A-07: 프로덕션 내 테스트 하네스]"]:::ambiguous
        amb_itests["krui-integration-tests src/lib.rs (1)"]:::ambiguous
    end

    sc_bins --> sc_lib
    sc_lib --> sc_pages
    sc_pages --> sc_ctrls
    sc_lib --> sc_bench
    wi_entry --> wi_loop
    wi_loop --> wi_frame
    wi_loop --> wi_os
    wi_loop --> wi_tray
    bv_core --> eh_all
    bench_all --> amb_root
    amb_itests --> amb_root
    amb_itests --> amb_harness
    bv_mode_b -. "B-02: 10/13 메서드 1줄 통과 위임 + 중복 DTO" .-> eh_all
    amb_root -. "A-07: L1~L4 심볼 일괄 재노출" .-> wi_entry

    linkStyle 12 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 13 stroke:#e11d48,stroke-width:3px,color:#e11d48
```

#### (2) L3 — Declarative Frontend & Infra Adapters (`140` modules)

```mermaid
flowchart TB
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef ambiguous fill:#fef3c7,stroke:#d97706,stroke-width:2px,color:#78350f

    subgraph UI_CRATE["ui (9 mapped modules; harness.rs in Ambiguous)"]
        ui_core["lib, component, ports, keyed_list, runtime_handle (5)"]
        ui_turn["runtime.rs: UiTurnDriver 4-step turn loop (1)"]
        ui_bridges["bridge.rs (ViewTreeBridge) + web_bridge.rs (WebDomTreeBridge) (2)"]
        ui_desktop["desktop.rs: TokioWinitBridge + launch (1) [A-01]"]:::violation
    end

    subgraph UI_MACROS["ui-macros (15 modules)"]
        um_entry["lib.rs + struct_analyze.rs + expr_parse.rs (3)"]
        um_parse["htmlx_parse* (4): reader, rules, attr_safety"]
        um_scope["css_scope.rs (1)"]
        um_gen["codegen* (7): nodes, component_node, control_flow, each_gen, emit_ctx, expr_gen"]
    end

    subgraph RENDERER["krui-renderer (79 modules)"]
        rn_api["lib, adaptive, hybrid, damage_expand, radii (5) [A-05]"]:::violation
        rn_wgpu["gpu_context*(3), presenter*(3), wgpu_backend*(3), wgpu_pipeline*(2), wgpu_compositor*(13), wgpu_blur/damage/scroll(4) (28)"]
        rn_cache["dual_atlas*(2), blur_pass*(2), image_cache*(2), canvas_cache, gradient_lut_cache, sdf_instance*(3), lean_instance (12)"]
        rn_tess["tessellate*(3) + tessellate_aa*(2) + tessellate_batch*(4) + grad/prims(2) (11)"]
        rn_skia["tiny_skia_backend* (23): raster, blur, canvas, radial/conic, clip/shadow, rgb565"]
    end

    subgraph WEBDOM_HTTP["krui-web (32 modules) & krui::http_asset_loader (5 modules)"]
        wb_core["lib, backend, tree*(2), retained_ops, slots, ua_css, events, control_flow, for_reconcile, bindings*(5), canvas_raf, svg_attr_policy (17)"]
        wb_wasm["browser_backend*(2), browser_canvas2d*(4), browser_events*(3), browser_gestures, browser_svg*(2) (12)"]
        wb_mock["mock_backend*(2) + mock_dispatch (3)"]
        http_mod["krui::http_asset_loader + cache*(2) + sha256 + ssrf (5) [A-07]"]:::ambiguous
    end

    ext_winit["L4 krui-winit"]:::violation
    ext_core_layout["L2 krui-core & krui-layout"]:::violation

    ui_turn --> ui_core
    ui_turn --> ui_bridges
    ui_core --> um_entry
    um_entry --> um_parse
    um_entry --> um_scope
    um_entry --> um_gen
    rn_api --> rn_wgpu
    rn_api --> rn_skia
    rn_wgpu --> rn_cache
    rn_wgpu --> rn_tess
    wb_core --> wb_wasm
    wb_core --> wb_mock
    ui_desktop -. "A-01: L3 프런트엔드가 L4 winit 호스트 역참조" .-> ext_winit
    rn_api -. "A-05: PaintScene/LayoutRect 때문에 core·layout 결합" .-> ext_core_layout

    linkStyle 12 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 13 stroke:#e11d48,stroke-width:3px,color:#e11d48
```

#### (3) L2 — Retained Domain & Engine Core (`339` modules)

```mermaid
flowchart TB
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87

    subgraph CORE["krui-core (146 modules)"]
        co_top["lib.rs(1), scene*(2), scene_snapshot(1), app_widget(1), view_tree.rs+facade.rs(2) (7)"]:::violation
        co_dom["view_tree::dom* (23): dom_store*(4), node*(3), media_nodes*(3), svg_loader, asset_pool, router_outlet*(3), bindings*(2), dom_attrs*(2), control_flow, for_reconcile, directives, lifecycle"]:::violation
        co_style["view_tree::style_bridge* (28): restyle_sync*(3), transitions*(4), style_state*(2), pseudo_sync*(2), keyframes*(2), pointer_vars*(2), viewport_quarantine*(2), clip/flip/insets/sync(11)"]:::violation
        co_ime["view_tree::ime* (12): ime_host*(2), ime_actions*(2), text_edit*(2), cursor_nav*(2), grapheme*(2), granularity, mod"]:::violation
        co_input["view_tree::input* (21): hit_test*(2), focus_pointer*(2), pointer_events*(2), pointer_capture*(2), interaction_state*(2), scroll*(2), touch*(3), key_routing/dispatch(2), events, focus_transition, spatial_focus, mod"]:::violation
        co_ctrl["view_tree::controls* (16): forms*(2), form_submit*(2), select_popup*(3), widgets*(3), semantics*(2), a11y*(2), mod(2)"]:::violation
        co_paint["view_tree::paint_scene* (39): stacking*(8), paint*(2), dirty/damage/retained/slot_patch(13), paint_box/text/canvas/3d/sticky/tooltip(15), incremental_state(1)"]:::violation
    end

    subgraph CSS_LAYOUT["krui-css-engine (96) & krui-layout (5)"]
        css_front["lib, atoms, css_split, css_scope*(2), layer_prelude, sheet_parse*(6), selector_parse*(5), selector_match*(4), rule_index*(2), media_query*(3), color_parse*(2), calc_expr*(3), custom_props*(4) (35)"]
        css_cycle["cascade*(14) + computed_style(1) + prop_paint*(12) + prop_layout*(4) + prop_text(1) (32) [A-06]"]:::violation
        css_restyle["dom*(4), engine*(6), restyle*(11), layout_to_taffy(1), taffy_host*(4), taffy_adapter*(3) (29)"]
        lay_all["krui-layout (5): lib, host, tree, measure, quarantine"]
    end

    subgraph TEXT_A11Y_CHARTS["krui-text (33) & krui-a11y (1) & krui-charts (58)"]
        txt_pure["krui-text 순수 셰이핑/래스터/편집 (30)"]
        txt_os["krui-text OS 로더: windows_font_loader, linux_font_loader, font_presets/resolve (3) [A-03]"]:::violation
        a11y_mod["krui-a11y: lib.rs (1) [A-05]"]:::violation
        ch_all["krui-charts (58): data*(3), scale/viewport/pane*(4), controller*(4), decimate*(2), indicators, hit_test*(2), pivot*(4), render_2d*(11), 3d_model/mesh/raster/render*(22), theme/style/color/tooltip/ids/lib(5)"]
    end

    os_env_fs["OS std::fs / std::env / Instant::now / OnceLock ThreadPool"]:::violation

    co_top --> co_dom
    co_top --> co_paint
    co_paint --> co_style
    co_style --> lay_all
    co_style --> css_restyle
    css_restyle --> css_cycle
    css_cycle --> css_front
    lay_all --> css_restyle
    co_paint --> txt_pure
    co_ctrl --> a11y_mod
    co_dom -. "A-02: 직접 File::open + 전역 스레드풀" .-> os_env_fs
    co_top -. "A-03: KRUI_LOW_MEMORY env 조회" .-> os_env_fs
    txt_os -. "A-03: WINDIR/HOME/read_dir 직접 조회" .-> os_env_fs
    co_dom -. "A-04: dom <-> controls/ime/input/paint/style 130파일 상호 순환" .-> co_ctrl
    co_input -. "A-04: hit_test -> paint_3d_hit 역참조" .-> co_paint
    css_cycle -. "A-06: computed_style <-> prop_paint <-> cascade 순환" .-> css_cycle
    a11y_mod -. "A-05: LayoutRect 1개 때문에 krui-layout 참조" .-> lay_all
    co_dom -. "B-05: sparse_ops(79%)/node(85%) 다단계 1줄 프록시" .-> co_dom

    linkStyle 10 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 11 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 12 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 13 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 14 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 15 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 16 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 17 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
```

#### (4) L1 — Pure Foundation Primitives (`111` modules)

```mermaid
flowchart TB
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87

    subgraph UI_TYPES["krui-ui-types (32 modules)"]
        ut_active["활성 공유 계약 (25): lib, asset_loader, canvas_2d*(8), media*(2), events*(3), gestures*(2), hangul_automaton, svg_*(5), control_flow, for_reconcile*(2)"]
        ut_legacy["레거시 .krui 호환 계층 (6): binding_field(1), for_key(1), template_scalar*(2), directive(1), + 재노출 [B-01]"]:::bloat
        ut_ext["단일 구현 확장 트레이트 (1): fast_path_anim.rs (FrameClockTransformExt) [B-03]"]:::bloat
    end

    subgraph SIGNALS["krui-signals (30 modules)"]
        sg_core["반응형 아레나 커널 (18): lib, arena, runtime*(8), read_signal, derived, signal_methods, signal_ops, update_guard, callback, context, waker"]
        sg_anim_async["프레임/비동기 프리미티브 (12): frame_clock, spring, resource, async_backbone, async_local, async_query, async_command*(2), async_watch, async_subscription, tokio_bridge*(2)"]
    end

    subgraph STYLE["krui-style (49 modules)"]
        st_geom["기하·변환 (11): layout_rect, box_edges, origin_axis, affine*(2), fast_path_transform, standalone_transform, transform3d*(4), homography3d"]
        st_box_typo["레이아웃·타이포 (11): box_layout*(3), grid, calc_len, html_tag, profile, font, font_face, typography*(2), rich_span"]
        st_paint_anim["페인트·전환 (27): lib, compiled_style, color, cursor, paint_style*(2), gradient_*(2), box_shadow, shadow_stack, clip_path, filter, class_patch*(2), animation_spec, keyframes, easing*(2), transition*(3), transition_layout, transition_lerp*(3)"]
    end

    sg_anim_async --> sg_core
    ut_active --> st_geom
    ut_active --> st_paint_anim
    ut_active --> sg_core
    st_box_typo --> st_geom
    st_paint_anim --> st_geom
    ut_legacy -. "B-01: 프로덕션 호출 0곳인 레거시 트레이트 때문에 비동기 시그널 결합" .-> sg_anim_async
    ut_ext -. "B-03: 구현체 1개뿐인 FrameClockTransformExt 분리" .-> sg_anim_async

    linkStyle 6 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 7 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
```

---

### 3.2 [L3-A] 경계 붕괴 집중도 (`Axis A`: 역방향 의존 · 코어 I/O 오염 · 내부 거대 순환)

```mermaid
flowchart LR
    classDef violation fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
    classDef improved fill:#d1fae5,stroke:#059669,stroke-width:2px,color:#065f46

    subgraph HOST_CHAIN["체인 1. 프런트엔드 -> 호스트 역참조 (A-01)"]
        ui_pkg["L3 ui::desktop.rs"]:::violation
        winit_pkg["L4 krui-winit"]:::violation
    end

    subgraph IO_CHAIN["체인 2. 코어 I/O · 환경 · 스레드 오염 (A-02, A-03)"]
        vt_dom["L2 krui-core (image_load / svg_loader / scene / asset_pool)"]:::violation
        txt_ldr["L2 krui-text (windows/linux_font_loader)"]:::violation
        raw_os["OS std::fs / std::env / Instant::now / OnceLock Thread"]:::violation
        asset_port["L1 AssetLoader + Host Config (To-Be 경계)"]:::improved
    end

    subgraph CYCLE_CHAIN["체인 3. view_tree 130파일 순환 & 교차 결합 (A-04, A-05)"]
        dom_sub["view_tree::dom"]:::violation
        ctrl_ime["view_tree::{controls, ime}"]:::violation
        inp_sub["view_tree::input"]:::violation
        paint_sub["view_tree::paint_scene"]:::violation
        a11y_cr["L2 krui-a11y"]:::violation
        rend_cr["L3 krui-renderer"]:::violation
        lay_cr["L2 krui-layout (+ css-engine)"]:::violation
        style_rect["L1 krui-style::LayoutRect + Pure PaintScene"]:::improved
    end

    ui_pkg -. "A-01 Before: ui가 krui-winit 의존 (After T-06: winit -> ui로 역전)" .-> winit_pkg
    vt_dom -. "A-02/03 Before: AssetLoader 우회 직접 File::open/env/스레드" .-> raw_os
    txt_ldr -. "A-03 Before: 코어 내부 OS 폰트 폴더 직접 스캔" .-> raw_os
    vt_dom == "After T-01/T-02: 호스트 주입 포트/설정만 참조" ==> asset_port
    dom_sub -. "A-04: sparse.rs/bindings.rs 상위 타입 역참조" .-> ctrl_ime
    ctrl_ime -. "A-04: dom_attrs 역호출" .-> dom_sub
    inp_sub -. "A-04: hit_test -> paint_3d_hit" .-> paint_sub
    paint_sub -. "A-04: paint_canvas -> controls" .-> ctrl_ime
    a11y_cr -. "A-05 Before: LayoutRect 1개 때문에 결합" .-> lay_cr
    rend_cr -. "A-05 Before: LayoutRect/PaintScene 때문에 결합" .-> lay_cr
    a11y_cr == "After T-05: 정본 직접 참조" ==> style_rect
    rend_cr == "After T-05: 순수 장면 계약만 참조" ==> style_rect

    linkStyle 0 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 1 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 2 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 3 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 4 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 5 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 6 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 7 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 8 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 9 stroke:#e11d48,stroke-width:3px,color:#e11d48
    linkStyle 10 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 11 stroke:#059669,stroke-width:3px,color:#059669
```

### 3.3 [L3-B] 과잉 계층 집중도 (`Axis B`: 통과 래퍼 · 고아 트레이트 · 5단계 위임 체인)

```mermaid
flowchart LR
    classDef bloat fill:#f3e8ff,stroke:#9333ea,stroke-width:2px,color:#581c87
    classDef improved fill:#d1fae5,stroke:#059669,stroke-width:2px,color:#065f46

    subgraph BEVY_WRAP["평탄화 1. Bevy HUD 통과 래퍼 제거 (B-02)"]
        bevy_caller["호출자 (Bevy HUD 사용자)"]
        bevy_hud["BevyInPassHudHost + BevyHudConfig (77% 단순 위임)"]:::bloat
        eng_host["krui_engine_host::EngineUiHost + EngineHostConfig"]:::improved
    end

    subgraph DEEP_CHAIN["평탄화 2. 5단계 얇은 프록시 호출 체인 단축 (B-05)"]
        hop1["1. ViewTreeBridge::set_disabled"]
        hop2["2. ViewTree::set_disabled"]
        hop3["3. ViewTreeInner::node_mut / media_mut"]:::bloat
        hop4["4. DomStore::sparse_ops (22/28 = 79% 통과)"]:::bloat
        hop5["5. ElementNode 플래그 래퍼 (34/40 = 85% 통과)"]:::bloat
        hop6["6. SparseComponents / NodeFlags 실제 상태"]:::improved
    end

    subgraph REEXPORT_LEGACY["평탄화 3. 다중 재노출 & 고아 레거시 계층 삭제 (B-01, B-03, B-04)"]
        orphan_tr["binding_field / template_scalar / for_key / FallbackDirectiveArg (호출처 0)"]:::bloat
        fc_ext["FrameClockTransformExt (구현체 1개, 호출처 bench 1곳)"]:::bloat
        re_style["krui-style::LayoutRect / krui-ui-types::canvas_2d"]:::improved
        re_mid1["krui-layout + krui-core::{canvas_2d, media} 껍데기 mod"]:::bloat
        re_mid2["krui-renderer + krui 루트 중복 pub use"]:::bloat
    end

    bevy_caller -. "B-02: 10/13 메서드 1줄 전달" .-> bevy_hud
    bevy_hud -. "B-02: self.host.* 그대로 호출" .-> eng_host
    bevy_caller == "After T-09: EngineUiHost 직접 사용" ==> eng_host
    hop1 --> hop2
    hop2 -. "B-05: 1줄 전달" .-> hop3
    hop3 -. "B-05: 1줄 전달" .-> hop4
    hop4 -. "B-05: 1줄 전달" .-> hop5
    hop5 -. "B-05: self.flags.set" .-> hop6
    hop2 == "After T-10: pub(crate) 직접 접근 (5단 -> 2단)" ==> hop6
    re_style -. "B-04: 껍데기 재노출 1단" .-> re_mid1
    re_mid1 -. "B-04: 중복 재노출 2~3단 + 고아 심볼 전파" .-> re_mid2
    orphan_tr -. "B-01: T-08에서 삭제 대상" .-> re_mid2
    fc_ext -. "B-03: T-08에서 일반 함수 인라인" .-> re_mid2

    linkStyle 0 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 1 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 2 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 4 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 5 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 6 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 7 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 8 stroke:#059669,stroke-width:3px,color:#059669
    linkStyle 9 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 10 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 11 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
    linkStyle 12 stroke:#9333ea,stroke-width:2px,stroke-dasharray:5 5,color:#7e22ce
```

---

## 4. 이슈 상세 리포트

### 4.1 Axis A — 분리·역전이 필요한 경계 오류 (`A-01` ~ `A-08`)

| ID | 유형 | 심각도 | 파일:라인 | 대상 | 근거 코드 | 해결 방향 |
|---|---|---|---|---|---|---|
| **A-01** | 역방향 의존 (`L3 -> L4`) | **High** (`Do Now`) | `crates/ui/Cargo.toml:10,18`<br>`crates/ui/src/desktop.rs:7-8,118,141`<br>`crates/ui/src/lib.rs:21,37` | `ui` -> `krui-winit`, `tokio` | `use krui_winit::{run_app_window_with_hooks, EngineSession, WindowEventHooks, WinitWakeHandle};` | `desktop.rs`(`TokioWinitBridge`, `launch*`, `run_headless`)를 상위 호스트 `krui-winit`(선택 피처 `ui-host`)로 역전 이동해 `ui`에서 `krui-winit` 의존성 제거 (`T-06`) |
| **A-02** | 순수 코어 I/O 오염 & 전역 스레드 | **Critical** (`Do Now`) | `crates/core/src/view_tree/dom/media_nodes/image_load.rs:63-64`<br>`crates/core/src/view_tree/dom/svg_loader.rs:368`<br>`crates/core/src/scene/primitives.rs:191`<br>`crates/core/src/view_tree/dom/asset_pool.rs:37,70` | `krui-core` -> `std::fs`, `std::thread`, `OnceLock` | `std::fs::File::open(path)`, `std::fs::canonicalize(untrusted_path)`, `static POOL: OnceLock<BoundedAssetPool>` (`std::thread::Builder::new().spawn`) | 로컬 에셋 파일 읽기·경로 정규화를 호스트가 주입하는 `AssetLoader` 구현체(`FsAssetLoader`)로 일원화하고 `krui-core` 내부 직접 `std::fs` 및 전역 스레드 풀 제거 (`T-01`) |
| **A-03** | 순수 코어 환경·시계·OS 폰트 FS 결합 | **High** (`Do Now`) | `crates/core/src/scene.rs:122`<br>`crates/core/src/view_tree/style_bridge/viewport_quarantine.rs:99`<br>`crates/core/src/view_tree/paint_scene/incremental_state.rs:25`<br>`crates/text/src/font_presets/resolve.rs:109`<br>`crates/text/src/windows_font_loader.rs:15,40`<br>`crates/text/src/linux_font_loader.rs:28,68` | `krui-core`, `krui-text` -> `std::env`, `Instant::now`, `std::fs::read_dir` | `std::env::var("KRUI_LOW_MEMORY")`, `std::env::var("KRUI_AUTO_QUARANTINE")`, `std::time::Instant::now()`, `std::fs::read_dir(dir)` | 환경변수 파싱과 OS 폰트 디렉터리 탐색을 L4 호스트 초기화 단계로 끌어올리고, 코어에는 명시적 설정 구조체(`ResolvedMemoryBudget`, 폰트 소스, 측정 클록)만 주입 (`T-02`) |
| **A-04** | 내부 거대 순환 & God Module (`130`파일 SCC) | **Critical** (`Do Now`) | `crates/core/src/view_tree.rs:3-32`<br>`crates/core/src/view_tree/dom/dom_store/sparse.rs:6-7`<br>`crates/core/src/view_tree/dom/dom_store/cache_compact.rs:3`<br>`crates/core/src/view_tree/dom/bindings.rs:44`<br>`crates/core/src/view_tree/input/hit_test.rs:146`<br>`crates/core/src/view_tree/style_bridge/restyle_sync.rs:212` | `view_tree::{dom, style_bridge, ime, input, controls, paint_scene}` 상호 순환 | `dom/sparse.rs`가 상위 `ime::TextEditData`·`input::ScrollData` 참조, `dom/bindings.rs`가 `controls::format_range_value` 참조, `input/hit_test.rs`가 `paint_scene::paint_3d_hit` 참조 | 순수 상태 데이터(`TextEditData`, `ScrollData`, `StackingCounterDelta`, `range_math`, 3D 투영 히트 수학)를 하위로 추출해 6개 서브시스템을 `dom <- style_bridge <- {ime,controls} <- input <- paint_scene` 단방향 DAG로 분리 (`T-03`) |
| **A-05** | 레이어 우회 및 불필요 교차 크레이트 결합 | **High** (`Do Now`) | `crates/a11y/Cargo.toml:10` & `src/lib.rs:21`<br>`crates/renderer/Cargo.toml:13,15` & `src/lib.rs:98-104`, `src/tessellate.rs:7` 외 25곳 | `krui-a11y -> krui-layout` (`-> css-engine`), `krui-renderer -> krui-layout` + `krui-core` | `use krui_layout::LayoutRect;` (`a11y/src/lib.rs:21` 유일한 import), `use krui_core::{PaintScene, DrawPrimitive, ...};` (`ViewTree` 미사용) | `krui-a11y`와 `krui-renderer`가 `krui-style::LayoutRect`을 직접 참조해 `krui-layout` 의존성 즉시 제거, 순수 `PaintScene` 데이터 계약을 `krui-ui-types`로 하향 이동해 `krui-renderer -> krui-core` 결합 해제 (`T-05`) |
| **A-06** | 서브시스템 순환 의존 (`krui-css-engine`) | **Medium** (`Do Now`) | `crates/css-engine/src/computed_style.rs:163`<br>`crates/css-engine/src/prop_paint/borders.rs:67`<br>`crates/css-engine/src/cascade.rs:17-24` | `cascade <-> prop_paint <-> computed_style` (6개 탑레벨 그룹 순환) | `pub(crate) outline_meta: crate::prop_paint::borders::OutlineMeta`, `crate::cascade::reverts::canonical_physical_prop(...)` | 값 타입 `OutlineMeta`를 `computed_style`로 이동하고 `canonical_physical_prop`을 무의존 리프 모듈로 분리해 6모듈 순환 제거 (`T-04`) |
| **A-07** | 다중 책임 파사드 & 테스트 하네스 상시 노출 | **High** (`Do Now`) | `Cargo.toml:11-57` & `src/lib.rs:25-161` & `src/http_asset_loader.rs:1-150`<br>`crates/ui/src/lib.rs:22,38` & `crates/ui/src/harness.rs:96,192` | 루트 `krui` (L1~L4 파사드 + `ureq` HTTP/FS 어댑터 + CLI 벤치) 및 `ui::harness` | `pub use krui_winit::{...}; pub use tokio;`, `pub use harness::{ManualAsyncBridge, TestHarness};` (`tokio::runtime::Builder` 내장) | `ui::harness`를 `#[cfg(any(test, feature = "test-harness"))]`로 격리하고, 루트 `krui`의 `http_asset_loader` 인프라 어댑터를 에셋 어댑터 경계로 분리 (`T-07`) |
| **A-08** | 리프 모듈 파일 분할형 형제 순환 | **Medium** (`Leave As-Is`) | `crates/renderer/src/tessellate*.rs`, `wgpu_compositor*.rs`<br>`crates/charts/src/mesh3d*.rs`<br>`crates/ui-types/src/{canvas_2d, media, events, gestures}`<br>`crates/winit/src/{tray*, frame_pacing*, session}` | 리프 서브시스템 내부 헬퍼 파일 간 상호 `use` | `mesh3d.rs:6 <-> mesh3d_primitives.rs:4`, `wgpu_compositor_exec.rs:76 <-> wgpu_compositor_wave4/stencil_composite.rs:279` | `<= 450` LOC 파일 게이트 준수를 위해 단일 알고리즘을 분할하며 발생한 크레이트 내부 국소 참조로, 외부 경계를 침범하지 않으므로 현 상태 유지 (§4.3 참조) |

---

### 4.2 Axis B — 통합·평탄화가 필요한 과잉 계층 (`B-01` ~ `B-05`)

| ID | 유형 | 심각도 | 파일:라인 | 얕은 추상화 근거 | 통합 방향 |
|---|---|---|---|---|---|
| **B-01** | 고아 단일 구현 트레이트 & 폐기 DSL 호환층 | **High** (`Do Now`) | `crates/ui-types/src/binding_field.rs:34,39`<br>`crates/ui-types/src/for_key.rs:22,109`<br>`crates/ui-types/src/template_scalar.rs:7,51` & `conversions.rs:1-257`<br>`crates/ui-types/src/directive.rs:97-115`<br>`crates/core/src/view_tree/dom/directives.rs:52` | 구형 `.krui` 매크로 컴파일러 폐기 후에도 `KruiBindingField`, `PreviewDefault`, `KruiFallbackForKey`(통과 비율 `7/8 = 88%`), `KruiFallbackEq`, `IntoKruiTemplateScalar`(통과 비율 `3/4 = 75%`), `FallbackDirectiveArg`(구현체 1개, 테스트/동적 디스패치 0건) 등 프로덕션 실호출처 **0곳**인 호환 계층이 `krui-ui-types -> krui`까지 재노출되며 `krui-signals` 비동기 타입 결합까지 유발함 | 미사용 레거시 `.krui` 호환 모듈·트레이트 4종(`binding_field.rs`, `for_key.rs`, `template_scalar*`, `FallbackDirectiveArg`) 삭제 및 루트 `pub use` 정리 (`T-08`) |
| **B-02** | 통과 레이어 (`77%`) & 중복 DTO 1:1 복사 | **High** (`Do Now`) | `crates/bevy/src/mode_b.rs:12-142` | `BevyInPassHudHost`는 `EngineUiHost` 단일 필드를 감싸며 공개 메서드 **13개 중 10개(`76.9%`, 기준치 `>= 70%` 초과)** 가 분기·검증·에러 매핑 없는 1줄 위임(`self.host.*`)임. `BevyHudConfig`는 `EngineHostConfig`의 4개 필드를 검증 승격 없이 1:1 복사하며 실제 `bevy_ecs` 타입도 전혀 사용하지 않음 | `BevyInPassHudHost`·`BevyHudConfig` 래퍼 계층을 제거하고 `krui-bevy`에서 `krui_engine_host::{EngineUiHost, EngineHostConfig}`를 직접 재노출(유한값 가드 2개는 `EngineUiHost`에 통합) (`T-09`) |
| **B-03** | 근거 없는 단일 구현 트레이트 | **Medium** (`Do Now`) | `crates/ui-types/src/fast_path_anim.rs:13-181` | `pub trait FrameClockTransformExt`는 `FrameClock` 단 1개 타입에만 구현(`prod_impls = 1`, `test_impls = 0`, `dyn = 0`)되고 테스트 모킹·다형성·의존성 역전 어느 곳에도 쓰이지 않으며, 전체 워크스페이스에서 벤치마크 바이너리(`src/bin/krui-bench/main.rs:51`) 단 1곳만 호출함 | 별도 extension trait을 폐지하고 일반 순수 애니메이션 생성 함수로 인라인(또는 `krui-signals::FrameClock` 고유 메서드로 흡수) (`T-08`) |
| **B-04** | 다단계 재노출 바운싱 (`4~5`단 `pub use` 체인) | **Medium** (`Do Now`) | `crates/core/src/lib.rs:23-39,45-61`<br>`crates/core/src/scene.rs:3-7`<br>`crates/layout/src/lib.rs:33`<br>`crates/renderer/src/lib.rs:98-104`<br>`src/lib.rs:36-96` | `krui-style::LayoutRect`이 `ui-types`·`layout`·`core`·`krui` 5곳에 중복 재노출되고, `krui-ui-types::{canvas_2d, media}`가 `krui-core` 내부 빈 껍데기 모듈(`pub mod canvas_2d`, `pub mod media`) -> `scene.rs` -> `krui-core` 루트 -> `krui-renderer` -> `krui` 루트로 5단계 연쇄 복사 노출되어 `A-05` 오참조를 유발함 | `krui-core`의 빈 껍데기 `pub mod canvas_2d`·`pub mod media` 및 `krui-renderer`의 `krui-core` 재노출을 제거하고 각 크레이트가 정본(`krui-style`, `krui-ui-types`)을 직접 참조하도록 정리 (`T-05`) |
| **B-05** | 변경 증폭 5단계 얇은 위임 호출 체인 | **Medium** (`Do Now`) | `crates/ui/src/bridge.rs:208-239`<br>`crates/core/src/view_tree.rs:78-86`<br>`crates/core/src/view_tree/paint_scene/incremental_state.rs:47-98`<br>`crates/core/src/view_tree/dom/dom_store/sparse_ops.rs:14-203`<br>`crates/core/src/view_tree/dom/node.rs:212-385` | `DomStore`의 `sparse_ops.rs`가 **22/28(`79%`)** 1줄 `HashMap` 프록시이고 `ElementNode`(`node.rs`)가 **34/40(`85%`)** 1줄 `NodeFlags` 비트플래그 프록시임. 그 위에 `ViewTreeInner` 1줄 위임과 `ViewTree`/`ViewTreeBridge`가 겹쳐 단순 플래그·희소 속성 접근이 5~6단계를 거치며 필드 1개 추가 시 4~5개 파일을 동시 편집해야 함 | `krui-core` 내부(`pub(crate)`)에서 `sparse_ops.rs` 1:1 래퍼 22개와 `ElementNode` 플래그 래퍼 34개를 제거하고 `dom.sparse.*` 및 `node.flags`(타입 안전 `NodeFlags`) 직접 접근으로 호출 깊이를 `5단 -> 2~3단`으로 평탄화 (`T-10`) |

---

### 4.3 Leave As-Is (현 상태 유지 권고)

수치 휴리스틱(통과 비율 `>= 70%`, 프로덕션 단일 구현 트레이트, 국소 상호 참조)에 포착되었으나 실제 코드 검증 결과 **명확한 아키텍처 불변식이나 경계 보호 목적을 수행하고 있어 건드리면 오히려 손해인 항목**은 아래와 같이 현 상태 유지를 권고한다.

| 구분 | 대상 위치 | 표면적 징후 | 유지 권고 사유 (건드리면 손해인 이유) |
|---|---|---|---|
| **L-01** | `krui-signals`: `ReadSignal<T>`(`read_signal.rs`, 통과 `10/10 = 100%`), `AsyncWatch<T>`(`async_watch.rs`, `89%`), `Resource<T>`(`resource.rs`, `86%`) | 내부 `Signal<T>`로 1줄 위임 비율이 86~100%로 높음 | `#[repr(transparent)]` 제로 오버헤드 뉴타입으로서 하위 소비자의 변이(`set`/`update`) 및 스레드 전파(`!Send + !Sync`)를 컴파일 타임에 차단(`compile_fail` 독테스트 검증)하는 **권한 축소(Capability Restriction) 타입 경계**임. 제거 시 단방향 상태 불변성이 붕괴함 |
| **L-02** | 정당한 경계 역전·테스트 격리 단일 구현 트레이트 6종:<br>- `TaffyLayoutHost` (`css-engine/src/taffy_host.rs:28`)<br>- `AssetLoader` (`ui-types/src/asset_loader.rs:7`)<br>- `WindowEventHooks` (`winit/src/frame_pacing/hooks.rs:11`)<br>- `DrmPresentSink` (`kms/src/drm_sink.rs:28`)<br>- `EcsSyncBridge` (`bevy/src/ecs_sync.rs:77`)<br>- `ItemService` / `StressBenchService` (`apps/showcase`) | 프로덕션 구현체가 각 1개뿐임 | 모두 Axis B 예외 조건을 충족함: ① `TaffyLayoutHost`는 하위 `krui-css-engine`이 상위 `krui-layout` 역참조 없이 제로카피 레이아웃을 수행하는 **크레이트 경계 역전(DIP)** + 테스트 더블 4개 보유, ② `AssetLoader`는 `dyn` 디스패치 13곳 및 `A-02` 코어 I/O 분리의 핵심 포트, ③ `WindowEventHooks`(`test_impls=2`)·`DrmPresentSink`(`test_impls=6`)·`EcsSyncBridge`(`test_impls=1`)는 하드웨어 창/DRM ioctl/외부 ECS 없이 헤드리스 검증을 가능케 하는 Sans-IO 테스트 경계, ④ 쇼케이스 서비스 2종은 `#[derive(View)]`의 `Use<dyn Svc>` DI 규약 검증용 레퍼런스임 |
| **L-03** | `ui`: `RetainedTreeBridge` + `ViewTreeBridge`(`bridge.rs`) + `WebDomTreeBridge`(`web_bridge.rs`) | 브리지 메서드가 대부분 `ViewTree`/`WebDomTree` 1줄 어댑터 호출임 | 네이티브 엔진(`krui-core`)과 브라우저 DOM(`krui-web`) **2개 활성 백엔드 다형성**을 단일 `UiTurnDriver`와 `.htmlx` 생성 코드로 구동하고 재진입 `RefCell` 패닉을 이벤트 큐 버퍼링으로 차단하는 핵심 아키텍처 축임 |
| **L-04 (`A-08`)** | 리프 크레이트 내부 파일 분할형 형제 참조(`krui-renderer::tessellate*`, `krui-charts::mesh3d*`, `krui-winit::tray*`) 및 피처 격리된 `krui-signals::tokio_bridge` | 크레이트 내부 형제 파일 간 상호 `use` 및 전역 `OnceLock<TokioBackend>` 존재 | 워크스페이스 정적 게이트(`probe_and_bench_gates.rs`: 프로덕션 파일 `<= 450` LOC 목표 / `<= 800` LOC 상한)를 지키기 위해 응집된 단일 렌더 패스·기하 알고리즘을 분할한 결과이며 공개 API 경계를 침범하지 않음. `tokio_bridge` 또한 선택 피처(`tokio`) 뒤에 격리되어 있어 대규모 재작성 대비 ROI가 낮음 |

---

## 5. 다음 작업용 리팩터링 로드맵 (체크리스트)

### Phase 1. 순환 절단 및 순수 코어 I/O 격리 (`T-01` ~ `T-04`)

- [x] **T-01** [해결: A-02] `krui-core` 내부 직접 `std::fs` 호출 및 전역 `OnceLock` OS 워커 스레드 풀을 `AssetLoader`/비동기 실행기 경계로 격리
  - **대상 파일:** `crates/ui-types/src/asset_loader.rs`, `crates/core/src/view_tree/dom/media_nodes/image_load.rs`, `crates/core/src/view_tree/dom/svg_loader.rs`, `crates/core/src/view_tree/dom/asset_pool.rs`, `crates/core/src/scene/primitives.rs`, `crates/winit/src/session.rs`
  - **선행 조건:** 없음
  - **구체 작업:** `AssetLoader` 계약(또는 동반 `LocalAssetResolver`)이 로컬 파일 바이트 제한 읽기 및 경로 정규화(`validate_external_file_path`)를 담당하도록 확장하고, 기본 호스트용 `FsAssetLoader`는 호스트/어댑터 계층에 배치한다. `image_load.rs`와 `svg_loader.rs`의 `std::fs::File::open` 직접 분기를 `AssetLoader` 호출로 일원화하고 `asset_pool.rs`의 영구 전역 `OnceLock<BoundedAssetPool>`을 주입 가능한 백그라운드 작업 스포너로 대체한다.
  - **완료 검증:** `crates/core/src` 내 `std::fs` 및 `std::thread::Builder` 참조 검색 결과 `0`건 확인, `cargo test -p krui-core` 및 `cargo test -p krui-integration-tests` 통과.

- [x] **T-02** [해결: A-03] `krui-core` 및 `krui-text`의 암묵적 `std::env`·`Instant::now`·OS 폰트 디렉터리 직접 스캔을 호스트 설정 주입으로 분리
  - **대상 파일:** `crates/core/src/scene.rs`, `crates/core/src/view_tree.rs`, `crates/core/src/view_tree/style_bridge/viewport_quarantine.rs`, `crates/core/src/view_tree/paint_scene/incremental_state.rs`, `crates/text/src/font_presets/resolve.rs`, `crates/text/src/windows_font_loader.rs`, `crates/text/src/linux_font_loader.rs`, `crates/winit/src/session.rs`
  - **선행 조건:** `T-01 완료 후`
  - **구체 작업:** `MemoryBudgetProfile::Auto`의 `KRUI_LOW_MEMORY` 파싱과 `KRUI_AUTO_QUARANTINE`·`KRUI_FULL_SYSTEM_FONTS` 환경변수 읽기를 L4 호스트(`krui-winit`, `krui-kms`, `krui-bench`) 부트스트랩 코드로 이동하고, `ViewTree`와 `TextEngine`은 순수 설정값(`ViewTreeConfig` / 폰트 경로 또는 바이트 슬라이스 / 선택적 프로브 타임스탬프 콜백)만 받도록 정리한다.
  - **완료 검증:** `crates/core/src` 내 `std::env` 및 `Instant::now` 참조 `0`건 확인, `cargo test -p krui-core -p krui-text -p krui-winit` 통과.

- [x] **T-03** [해결: A-04] `krui-core::view_tree` 공유 데이터 모델 하향 추출로 6개 형제 서브시스템(`130`파일) 순환 의존 단절
  - **대상 파일:** `crates/core/src/view_tree.rs`, `crates/core/src/view_tree/dom/dom_store/sparse.rs`, `crates/core/src/view_tree/dom/dom_store/cache_compact.rs`, `crates/core/src/view_tree/dom/bindings.rs`, `crates/core/src/view_tree/controls/widgets/range_math.rs`, `crates/core/src/view_tree/input/hit_test.rs`, `crates/core/src/view_tree/paint_scene/paint_3d_hit.rs`, `crates/core/src/view_tree/style_bridge/restyle_sync.rs`
  - **선행 조건:** `T-02 완료 후`
  - **구체 작업:** 하위 `dom`과 `input`이 상위 서브시스템을 역참조하게 만드는 순수 값/수학 요소(`TextEditData` 데이터 구조체, `ScrollData`, `StackingCounterDelta`, `format_range_value` 순수 수치 포매터, `node_contains_point_3d` 순수 기하 히트 함수, 프로브 타이머 헬퍼)를 최하위 `dom`(또는 `view_tree` 리프 모델 모듈)로 이동하여 `dom <- style_bridge <- {ime, controls} <- input <- paint_scene` 단방향 의존 그래프를 확립한다.
  - **완료 검증:** `view_tree::dom`에서 `controls`/`ime`/`input`/`paint_scene` 참조 `0`건 및 `view_tree::input`에서 `paint_scene` 참조 `0`건 확인, `cargo test -p krui-core` 및 `cargo test -p krui-integration-tests` 전체 통과.

- [x] **T-04** [해결: A-06] `krui-css-engine` 내 `OutlineMeta` 및 논리 속성 매핑 분리로 6개 탑레벨 모듈 순환 해소
  - **대상 파일:** `crates/css-engine/src/computed_style.rs`, `crates/css-engine/src/prop_paint/borders.rs`, `crates/css-engine/src/cascade/reverts.rs`, `crates/css-engine/src/cascade.rs`
  - **선행 조건:** 없음 (`T-01`~`T-03`과 독립)
  - **구체 작업:** `prop_paint::borders::OutlineMeta` 순수 데이터 구조체를 `computed_style.rs`로 이동해 `computed_style -> prop_paint` 역방향 참조를 제거하고, `cascade::reverts::canonical_physical_prop` 순수 문자열 매핑 함수를 리프 헬퍼로 이동해 `prop_paint -> cascade` 역참조를 끊는다.
  - **완료 검증:** `computed_style.rs` 내 `crate::prop_paint` 참조 `0`건 및 `prop_paint` 내 `crate::cascade` 참조 `0`건 확인, `cargo test -p krui-css-engine` 전체 통과.

---

### Phase 2. 크레이트 · 레이어 경계 위반 정리 (`T-05` ~ `T-07`)

- [x] **T-05** [해결: A-05, B-04] `krui-a11y`·`krui-renderer`의 불필요 `krui-layout`/`krui-core` 결합 제거 및 다중 재노출 정리
  - **대상 파일:** `crates/a11y/Cargo.toml`, `crates/a11y/src/lib.rs`, `crates/renderer/Cargo.toml`, `crates/renderer/src/lib.rs` 외 `LayoutRect` import 파일 26개, `crates/ui-types/src/lib.rs`, `crates/core/src/lib.rs`, `crates/core/src/scene.rs`
  - **선행 조건:** `T-01`, `T-02 완료 후` (`scene.rs` 내 `std::fs`/`std::env` 제거 상태)
  - **구체 작업:** ① `krui-a11y`의 의존성을 `krui-layout`에서 `krui-style`로 교체(`use krui_style::LayoutRect;`)하고, ② `krui-renderer`의 `krui-layout` 의존성을 제거해 `krui-style::LayoutRect`을 직접 사용한다. ③ 순수 장면 데이터(`PaintScene`, `DrawPrimitive`, `MemoryBudgetProfile`, `GpuResourceLimits`, `ScrollShiftHint` 등)를 `krui-ui-types`로 하향 이동하여 `krui-renderer -> krui-core` 의존성을 끊고, `krui-core/src/lib.rs`의 껍데기 모듈(`pub mod canvas_2d`, `pub mod media`)을 정리한다.
  - **완료 검증:** `cargo tree -p krui-a11y`에 `krui-layout`/`krui-css-engine`/`taffy` 미포함 확인, `cargo tree -p krui-renderer`에 `krui-core`/`krui-layout` 미포함 확인, `cargo test --workspace` 통과.

- [x] **T-06** [해결: A-01] `crates/ui/src/desktop.rs` 데스크톱 런처를 상위 `krui-winit` 호스트 계층으로 역전 이동
  - **대상 파일:** `crates/ui/Cargo.toml`, `crates/ui/src/lib.rs`, `crates/ui/src/desktop.rs`, `crates/winit/Cargo.toml`, `crates/winit/src/lib.rs`, `apps/showcase/Cargo.toml`, `apps/showcase/src/main.rs`
  - **선행 조건:** 없음
  - **구체 작업:** `crates/ui/src/desktop.rs`(`TokioWinitBridge`, `launch`, `launch_with_title`, `try_launch_with_title`, `run_headless`)를 `krui-winit`의 선택 피처(예: `ui-host = ["dep:ui", "krui-signals/tokio", "dep:tokio"]`) 모듈로 이동하고 `crates/ui/Cargo.toml`에서 `krui-winit` 의존성을 완전히 삭제한다. `apps/showcase` 데스크톱 바이너리가 `krui-winit` 런처를 정방향 호출하도록 갱신한다.
  - **완료 검증:** `cargo tree -p ui --all-features` 출력에 `krui-winit` 및 `winit`이 `0`건임을 확인하고, `cargo test -p ui` · `cargo test -p krui-winit` · `cargo run -p krui-showcase -- --headless` 통과 확인.

- [x] **T-07** [해결: A-07] `ui::harness`의 테스트 전용 피처 격리 및 루트 `krui` 내 `http_asset_loader` 인프라 경계 분리
  - **대상 파일:** `crates/ui/Cargo.toml`, `crates/ui/src/lib.rs`, `crates/ui/src/harness.rs`, `crates/integration-tests/Cargo.toml`, `Cargo.toml`, `src/lib.rs`, `src/http_asset_loader.rs`
  - **선행 조건:** `T-06 완료 후`
  - **구체 작업:** `crates/ui/src/harness.rs`(`TestHarness`, `ManualAsyncBridge` 및 내부 `tokio::runtime::Builder`)를 `#[cfg(any(test, feature = "test-harness"))]`로 게이팅해 일반 프로덕션 `ui` 빌드에서 제외(`crates/integration-tests`에서만 `ui/test-harness` 활성화)하고, 루트 `krui`의 `http_asset_loader`를 선택적 인프라 어댑터 경계로 명확히 격리하여 기본 파사드 오염을 줄인다.
  - **완료 검증:** `cargo check -p ui --no-default-features --features native-engine` 및 `--features web-dom`에서 `tokio` 미포함 확인, `cargo test -p krui-integration-tests` 통과.

---

### Phase 3. 과잉 계층 통합 및 평탄화 (`T-08` ~ `T-10`)

- [x] **T-08** [해결: B-01, B-03] 미사용 레거시 `.krui` 호환 트레이트 4종 삭제 및 단일 구현 `FrameClockTransformExt` 인라인
  - **대상 파일:** `crates/ui-types/src/lib.rs`, `crates/ui-types/src/binding_field.rs`, `crates/ui-types/src/for_key.rs`, `crates/ui-types/src/template_scalar.rs`, `crates/ui-types/src/template_scalar/conversions.rs`, `crates/ui-types/src/fast_path_anim.rs`, `crates/core/src/view_tree/dom/directives.rs`, `crates/core/src/view_tree.rs`, `crates/core/src/lib.rs`, `src/lib.rs`, `src/bin/krui-bench/main.rs`
  - **선행 조건:** `T-05 완료 후`
  - **구체 작업:** 프로덕션 호출처가 전무한 구형 `.krui` 매크로 보조 모듈(`binding_field.rs`, `for_key.rs`, `template_scalar*`) 및 미사용 `FallbackDirectiveArg`/`DirectiveArgProbe`를 삭제하고 관련 레거시 단위 테스트를 정리한다. `FrameClockTransformExt`(`shake`, `nudge`)는 단일 구현 트레이트를 제거하고 일반 순수 헬퍼 함수로 인라인한다.
  - **완료 검증:** 삭제된 심볼(`KruiBindingField`, `PreviewDefault`, `KruiFallbackForKey`, `IntoKruiTemplateScalar`, `FallbackDirectiveArg`, `FrameClockTransformExt`) 워크스페이스 검색 `0`건 확인, `cargo check --workspace --all-targets` 및 `cargo test --workspace` 통과.

- [x] **T-09** [해결: B-02] `krui-bevy::mode_b`의 77% 통과 래퍼 `BevyInPassHudHost` 및 중복 DTO `BevyHudConfig` 평탄화
  - **대상 파일:** `crates/engine-host/src/lib.rs`, `crates/bevy/src/lib.rs`, `crates/bevy/src/mode_b.rs`, `crates/bevy/tests/bevy_modes_integration.rs`
  - **선행 조건:** 없음
  - **구체 작업:** `mode_b.rs`가 유일하게 추가하던 포인터/휠 좌표 `is_finite()` 방어 헬퍼 2개를 `krui_engine_host::EngineUiHost` 본체에 통합한 뒤, 1:1 위임 래퍼인 `BevyInPassHudHost`와 중복 DTO `BevyHudConfig`를 제거하고 `krui-bevy`에서 `krui_engine_host::{EngineUiHost, EngineHostConfig}`를 직접 재노출(또는 타입 별칭 최소화)한다.
  - **완료 검증:** `crates/bevy/src/mode_b.rs` 제거 확인, `cargo test -p krui-engine-host -p krui-bevy` 전체 통과.

- [x] **T-10** [해결: B-05] `krui-core` 내부 `DomStore`(`sparse_ops.rs` 79%) · `ElementNode`(`node.rs` 85%) 5단계 얇은 프록시 체인 평탄화
  - **대상 파일:** `crates/core/src/view_tree.rs`, `crates/core/src/view_tree/dom/dom_store.rs`, `crates/core/src/view_tree/dom/dom_store/sparse.rs`, `crates/core/src/view_tree/dom/dom_store/sparse_ops.rs`, `crates/core/src/view_tree/dom/node.rs`, `crates/core/src/view_tree/dom/node/flags.rs`, `crates/core/src/view_tree/paint_scene/incremental_state.rs`
  - **선행 조건:** `T-03 완료 후`
  - **구체 작업:** `krui-core` 내부 전용(`pub(crate)`)인 `DomStore::sparse`와 `ElementNode::flags`(`NodeFlags`)를 서브시스템에 직접 노출하고, 실질 불변식 검증이 없는 `sparse_ops.rs`의 1줄 `HashMap` 전달 메서드 22개 및 `ElementNode`의 1줄 비트플래그 래퍼 34개를 제거해 `ViewTree -> dom.sparse / node.flags` 2~3단계 호출로 단축한다(`sync_last_target_style`처럼 실제 복합 조건을 가진 메서드만 유지).
  - **완료 검증:** `sparse_ops.rs` 제거(또는 복합 로직만 `sparse.rs`에 병합) 확인, `cargo clippy --workspace --all-targets -- -D warnings` 및 `cargo test -p krui-core -p krui-integration-tests` 통과.

---

## 6. 다음 세션 재개 가이드 (`Resume Protocol`)

### 6.1 진행 상태 요약 표 (Superseded by [ADR-0002](decisions/0002-final-architecture-freeze.md))

| Phase | 단계 목표 | 전체 | 완료 | 진행 중 | 남음 |
|---|---|---:|---:|---:|---:|
| **Phase 1** | 순환 절단 및 순수 코어 I/O 격리 (`T-01` ~ `T-04`) | 4 | 4 | 0 | 0 |
| **Phase 2** | 크레이트 · 레이어 경계 위반 정리 (`T-05` ~ `T-07`) | 3 | 3 | 0 | 0 |
| **Phase 3** | 과잉 계층 통합 및 평탄화 (`T-08` ~ `T-10`) | 3 | 3 | 0 | 0 |
| **총계** | **전수 감사 기반 High-ROI 아키텍처 정비** | **10** | **10** | **0** | **0** |

### 6.2 `As-Is` 기준점 및 변경 이력 로그

| 일시 | 기준 커밋 | 완료 태스크 | 구조 변경 요약 | 검증 결과 |
|---|---|---|---|---|
| `2026-12-27` | `0594e8c` (`main`) | 초기 전수 감사 | 21개 크레이트 · `src/**/*.rs` 658개 모듈 전수 매핑, Axis A 8건 · Axis B 5건 진단 및 `T-01`~`T-10` 로드맵 수립 (소스 무수정) | Read-Only 감사 완료 |
| `2026-12-28` | `10c9dd5` (`main`) | `T-01` ~ `T-10` 일괄 완료 (Step 1~6) | `krui-assets`·`krui-scene`·`krui-host-api`·`krui-native`·`krui-bench` 분리(26개 멤버), `krui-core` Sans-IO 순수화 및 `view_tree`/CSS 순환 절단, `HostedApp`/`RetainedTreeBridge` 이중 경계 및 §4 직접 의존 게이트 확립 | `architecture_dependency_gate` 및 전체 워크스페이스 통과 |
| `2026-12-28` | `10c9dd5+` (`main`) | 후속 보완 `N-01` ~ `N-03` | `krui-ui-reactive` 분리(27개 멤버), `UiWaker` 정본 `krui-ui-types` 이동 및 `krui-signals::WakeCallback` 순수화, §4 전이 도달 금지 게이트(`Shells`/`host-api`/`renderer`/`scene`/`assets`/`ui` -/-> `krui-signals`) 추가 및 문서 동기화 | `cargo tree` 전이 0건, §4 게이트·전체 테스트 통과 |
| `2026-12-28` | `249b8ee+` (`main`) | 최종 동결 `P0` ~ `P7` (`ADR-0002`) | `krui-layout`→`krui-css-engine::layout` 병합(26개 멤버), `ExternalViewport`→`krui-renderer`, `krui-bevy` Sans-IO 컨트롤 재분류, `input_translate.rs` 통합, R1~R5 + `only_facade_reexports_workspace_crates` + `wasm_footprint_gate` + Edition 2024 전환 + `SANCTIONED_UNSAFE_SHELLS` 일반화 | `just verify`(869 nextest) · `just targets` · raw wasm `1,172,446` B 통과 |

### 6.3 복사해서 바로 쓰는 Antigravity 세션 재개 프롬프트

```markdown
`docs/architecture-roadmap.md` 파일을 먼저 읽고 아키텍처 리팩터링 세션을 재개하라.

[실행 프로토콜 — 엄격 준수]
1. 드리프트 확인: 문서 §1.1 및 §6.2에 기록된 기준 커밋(`0594e8c`) 이후 변경 사항을 `git log --oneline 0594e8c..HEAD` 및 `git diff --stat`으로 먼저 확인하라. 외부 커밋으로 대상 파일 구조가 바뀌었다면 작업 전 차이점을 먼저 보고하라.
2. 단일 태스크 실행: §5 체크리스트에서 선행 조건이 충족된 **미완료(`[ ]`) 최상단 태스크 딱 1개(`T-xx`)만** 선택해 최소 침습으로 수행하라. 한 세션에서 여러 태스크를 한꺼번에 묶어 대규모 변경을 일으키지 마라.
3. 워크스페이스 불변식 준수:
   - `#![forbid(unsafe_code)]`, `#[allow(...)]` 금지, 프로덕션 `unwrap`/`expect`/`panic!` 금지, 파일당 프로덕션 `<= 450` LOC(총 `<= 800` LOC), `mod.rs`/`utils.rs` 생성 금지를 엄수하라.
   - 기존 테스트 단언문을 약화·삭제(`#[ignore]`)하지 마라(단, `T-08`처럼 삭제 합의된 죽은 레거시 타입 전용 단위 테스트 정리는 사유를 명시).
4. 검증 게이트 통과:
   - 해당 태스크의 `완료 검증` 항목, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, 관련 크레이트 `cargo test` 및 `cargo test -p krui-integration-tests`가 모두 종료 코드 0으로 통과하는지 직접 실행해 증명하라.
5. 로드맵 상태 갱신:
   - 모든 검증이 통과하면 `docs/architecture-roadmap.md`의 해당 태스크 체크박스를 `[x]`로 바꾸고, §6.1 진행 상태 요약 표 카운트와 §6.2 `As-Is` 변경 이력 로그(일시, 현재 커밋, 완료 태스크 ID, 변경 요약, 검증 명령 결과)를 최신 상태로 업데이트하라.
```

---

## 7. 미분류 모듈 & 정적 분석 한계 구간

### 7.1 미분류 · 경계 모호 모듈 상세 (`3`개 모듈)

| 모듈 경로 | 소속 크레이트 | 미분류(경계 모호) 판정 사유 | 향후 귀속 방향 |
|---|---|---|---|
| `src/lib.rs` | `krui` (루트) | L1(`krui-signals`, `krui-style`, `krui-ui-types`), L2(`krui-core`, `krui-layout`, `krui-text`, `krui-a11y`, `krui-charts`), L3(`krui-renderer`, `krui-web`, `HttpAssetLoader`), L4(`krui-winit`, `tokio`)를 한 파일에서 동시 `pub use` 재노출하는 전 계층 우산 파사드로 단일 계층 귀속이 불가능함(`A-07`) | `T-07`에서 `http_asset_loader` 인프라 어댑터를 분리한 뒤, 외부 사용자용 최상위 `Public SDK Umbrella Facade`로 역할 단일화 |
| `crates/ui/src/harness.rs` | `ui` | 헤드리스 테스트 더블(`ManualAsyncBridge`, `TestHarness`)과 테스트용 `tokio::runtime::Builder`를 담고 있으나 `#[cfg(test)]`나 피처 게이트 없이 L3 프로덕션 `ui` 라이브러리에 상시 컴파일·공개됨(`A-07`) | `T-07`에서 `#[cfg(any(test, feature = "test-harness"))]`로 전환해 검증 계층 전용으로 격리 |
| `crates/integration-tests/src/lib.rs` | `krui-integration-tests` | `publish = false` 검증 전용 크레이트의 경로 유틸리티(`workspace_root()`) 1개만 담는 보조 모듈로 런타임 L1~L4 계층에 속하지 않음 | 현행 격리된 워크스페이스 검증 하네스 계층 유지 (`Leave As-Is`) |

---

### 7.2 전 크레이트 · 전 모듈(`21`개 크레이트 / `658`개 `src/**/*.rs`) 매핑 전수 대조표

| # | 크레이트 (`경로`) | 계층 | `src/**/*.rs` 수 | 내부 모듈 전수 구성 (`모듈 그룹(파일 수)`) | `tests/`·`benches/` `.rs` 수 |
|---:|---|---|---:|---|---:|
| 1 | `krui-showcase` (`apps/showcase`) | **L4** | **13** | `lib.rs`(1), `main.rs`(1), `bin/krui-showcase-wasm/main.rs`(1), `stress_bench*`(3), `ui*`(7: `ui.rs`, `controls*` 3, `pages*` 3) | 0 |
| 2 | `krui-winit` (`crates/winit`) | **L4** | **23** | `lib.rs`(1), `launch.rs`(1), `session.rs`(1), `window_loop*`(4), `multi_window.rs`(1), `multi_window_runner*`(2), `frame_pacing*`(4), `cursor_routing*`(2), `ime_adapter.rs`(1), `clipboard.rs`(1), `softbuffer_presenter.rs`(1), `app_icon*`(2), `tray.rs`(1), `tray_host.rs`(1) | 3 |
| 3 | `krui-engine-host` (`crates/engine-host`) | **L4** | **3** | `lib.rs`(1), `raw_wgpu.rs`(1), `main.rs`(1) | 0 |
| 4 | `krui-bevy` (`crates/bevy`) | **L4** | **5** | `lib.rs`(1), `ecs_sync.rs`(1), `bevy_world.rs`(1), `mode_a.rs`(1), `mode_b.rs`(1) | 1 |
| 5 | `krui-kms` (`crates/kms`) | **L4** | **7** | `lib.rs`(1), `main.rs`(1), `host.rs`(1), `commit_planner.rs`(1), `drm_sink.rs`(1), `evdev_input.rs`(1), `flush_worker.rs`(1) | 0 |
| 6 | `krui-android-ffi` (`crates/android-ffi`) | **L4** | **8** | `lib.rs`(1), `jni_entrypoints.rs`(1), `owner.rs`(1), `session*`(2), `ime_bridge.rs`(1), `wear_host.rs`(1), `widget_host.rs`(1) | 2 |
| 7 | `krui` (`Cargo.toml` 루트 `.`) | **L4(6) + L3(5) + 미분류(1)** | **12** | **L4**: `bin/krui-bench*`(6: `main`, `css_stress*` 2, `stress*` 3) · **L3**: `http_asset_loader*`(5: `http_asset_loader`, `cache*` 2, `sha256`, `ssrf`) · **미분류**: `lib.rs`(1) | 17 *(루트 `tests/*.rs`)* |
| 8 | `ui` (`crates/ui`) | **L3(9) + 미분류(1)** | **10** | **L3**: `lib.rs`(1), `component.rs`(1), `ports.rs`(1), `keyed_list.rs`(1), `runtime_handle.rs`(1), `runtime.rs`(1), `bridge.rs`(1), `web_bridge.rs`(1), `desktop.rs`(1) · **미분류**: `harness.rs`(1) | 4 |
| 9 | `ui-macros` (`crates/ui-macros`) | **L3** | **15** | `lib.rs`(1), `struct_analyze.rs`(1), `expr_parse.rs`(1), `css_scope.rs`(1), `htmlx_parse*`(4), `codegen*`(7) | 0 |
| 10 | `krui-renderer` (`crates/renderer`) | **L3** | **79** | `lib.rs`(1), `adaptive.rs`(1), `hybrid.rs`(1), `damage_expand.rs`(1), `radii.rs`(1), `gpu_context*`(3), `presenter*`(3), `dual_atlas*`(2), `blur_pass*`(2), `image_cache*`(2), `canvas_cache.rs`(1), `gradient_lut_cache.rs`(1), `lean_instance.rs`(1), `sdf_instance*`(2), `sdf_instance_aux.rs`(1), `tessellate*`(3), `tessellate_aa*`(2), `tessellate_batch*`(2), `tessellate_batch_aa.rs`(1), `tessellate_batch_markers.rs`(1), `tessellate_canvas_grad.rs`(1), `tessellate_primitives.rs`(1), `tiny_skia_backend*`(23), `wgpu_backend*`(3), `wgpu_pipeline*`(2), `wgpu_compositor*`(3), `wgpu_compositor_emit*`(2), `wgpu_compositor_exec*`(3), `wgpu_compositor_media*`(3), `wgpu_compositor_wave4*`(2), `wgpu_blur_exec.rs`(1), `wgpu_damage.rs`(1), `wgpu_damage_exec.rs`(1), `wgpu_scroll_shift.rs`(1) | 11 |
| 11 | `krui-web` (`crates/web-dom`) | **L3** | **32** | `lib.rs`(1), `backend.rs`(1), `tree*`(2), `retained_ops.rs`(1), `slots.rs`(1), `ua_css.rs`(1), `events.rs`(1), `control_flow.rs`(1), `for_reconcile.rs`(1), `bindings*`(4), `bindings_paint_layout.rs`(1), `canvas_raf.rs`(1), `svg_attr_policy.rs`(1), `browser_backend*`(2), `browser_canvas2d*`(3), `browser_canvas2d_batch.rs`(1), `browser_events*`(3), `browser_gestures.rs`(1), `browser_svg.rs`(1), `browser_svg_fetch.rs`(1), `mock_backend*`(2), `mock_dispatch.rs`(1) | 2 |
| 12 | `krui-core` (`crates/core`) | **L2** | **146** | `lib.rs`(1), `app_widget.rs`(1), `scene*`(2), `scene_snapshot.rs`(1), `view_tree.rs`(1), `view_tree/facade.rs`(1), `view_tree/dom*`(23), `view_tree/style_bridge*`(28), `view_tree/ime*`(12), `view_tree/input*`(21), `view_tree/controls*`(16), `view_tree/paint_scene*`(39) | 11 |
| 13 | `krui-css-engine` (`crates/css-engine`) | **L2** | **96** | `lib.rs`(1), `atoms.rs`(1), `css_split.rs`(1), `css_scope*`(2), `layer_prelude.rs`(1), `calc_expr*`(3), `color_parse*`(2), `custom_props*`(4), `media_query*`(3), `rule_index*`(2), `selector_parse*`(5), `selector_match*`(4), `sheet_parse*`(6), `cascade*`(14), `computed_style.rs`(1), `prop_layout*`(4), `prop_paint*`(12), `prop_text.rs`(1), `dom*`(4), `engine*`(6), `restyle*`(11), `layout_to_taffy.rs`(1), `taffy_host*`(4), `taffy_adapter*`(3) | 13 |
| 14 | `krui-layout` (`crates/layout`) | **L2** | **5** | `lib.rs`(1), `host.rs`(1), `tree.rs`(1), `measure.rs`(1), `quarantine.rs`(1) | 1 |
| 15 | `krui-text` (`crates/text`) | **L2** | **33** | `lib.rs`(1), `engine_ops.rs`(1), `editor.rs`(1), `fallback.rs`(1), `grapheme_nav.rs`(1), `ime_geometry.rs`(1), `line_layout.rs`(1), `lru.rs`(1), `rich_paragraph.rs`(1), `text_wrap_ellipsis.rs`(1), `font_var_raster.rs`(1), `windows_font_loader.rs`(1), `linux_font_loader.rs`(1), `arithmetic_wrap*`(3), `cache*`(2), `font_metrics*`(2), `font_presets*`(2), `font_stacks*`(5), `rasterize*`(4), `shaping_cache*`(2) | 5 |
| 16 | `krui-a11y` (`crates/a11y`) | **L2** | **1** | `lib.rs`(1) | 0 |
| 17 | `krui-charts` (`crates/charts`) | **L2** | **58** | `lib.rs`(1), `ids.rs`(1), `data*`(3), `scale.rs`(1), `viewport.rs`(1), `pane*`(2), `scratch.rs`(1), `style.rs`(1), `theme.rs`(1), `tooltip.rs`(1), `color_pack*`(2), `indicators.rs`(1), `decimate*`(2), `controller.rs`(1), `controller_ops*`(2), `hit_test*`(2), `pivot_model.rs`(1), `pivot_engine*`(2), `pivot_controller.rs`(1), `market_pivot.rs`(1), `render_axes*`(2), `render_bars_candles*`(2), `render_cartesian*`(2), `render_heatmap.rs`(1), `render_minimap.rs`(1), `render_non_cartesian.rs`(1), `render_overlay.rs`(1), `chart3d_model*`(3), `chart3d_controller.rs`(1), `chart3d_interaction.rs`(1), `mesh3d*`(2), `mesh3d_primitives.rs`(1), `shading3d.rs`(1), `shader3d_wgsl.rs`(1), `raster3d*`(2), `raster3d_tri.rs`(1), `render_3d*`(2), `render_3d_chrome.rs`(1), `render_3d_pick*`(2), `render_3d_scene*`(2) | 8 |
| 18 | `krui-style` (`crates/style`) | **L1** | **49** | `lib.rs`(1), `compiled_style.rs`(1), `layout_rect.rs`(1), `box_edges.rs`(1), `origin_axis.rs`(1), `affine*`(2), `fast_path_transform.rs`(1), `standalone_transform.rs`(1), `transform3d*`(4), `homography3d.rs`(1), `box_layout*`(3), `grid.rs`(1), `calc_len.rs`(1), `html_tag.rs`(1), `profile.rs`(1), `font.rs`(1), `font_face.rs`(1), `typography*`(2), `rich_span.rs`(1), `color.rs`(1), `cursor.rs`(1), `paint_style*`(2), `gradient_radial.rs`(1), `gradient_stops.rs`(1), `box_shadow.rs`(1), `shadow_stack.rs`(1), `clip_path.rs`(1), `filter.rs`(1), `class_patch*`(2), `animation_spec.rs`(1), `keyframes.rs`(1), `easing*`(2), `transition*`(3), `transition_layout.rs`(1), `transition_lerp*`(3) | 3 |
| 19 | `krui-signals` (`crates/signals`) | **L1** | **30** | `lib.rs`(1), `arena.rs`(1), `runtime*`(8), `read_signal.rs`(1), `derived.rs`(1), `signal_methods.rs`(1), `signal_ops.rs`(1), `update_guard.rs`(1), `callback.rs`(1), `context.rs`(1), `waker.rs`(1), `frame_clock.rs`(1), `spring.rs`(1), `resource.rs`(1), `async_backbone.rs`(1), `async_local.rs`(1), `async_query.rs`(1), `async_command*`(2), `async_watch.rs`(1), `async_subscription.rs`(1), `tokio_bridge*`(2) | 7 |
| 20 | `krui-ui-types` (`crates/ui-types`) | **L1** | **32** | `lib.rs`(1), `asset_loader.rs`(1), `binding_field.rs`(1), `canvas_2d*`(8), `control_flow.rs`(1), `directive.rs`(1), `events*`(3), `fast_path_anim.rs`(1), `for_key.rs`(1), `for_reconcile*`(2), `gestures*`(2), `hangul_automaton.rs`(1), `media*`(2), `svg_codec.rs`(1), `svg_primitives.rs`(1), `svg_runtime_parse.rs`(1), `svg_runtime_path.rs`(1), `svg_runtime_xml.rs`(1), `template_scalar*`(2) | 2 |
| 21 | `krui-integration-tests` (`crates/integration-tests`) | **미분류 (검증)** | **1** | `lib.rs`(1) | 20 *(테스트 17 + 컴파일가드 픽스처 3; 기타 `benches/` 3 포함 총 90)* |
| **합계** | **21개 크레이트 전수** | **L4(65)+L3(140)+L2(339)+L1(111)+미분류(3)** | **658** | **`658 == 655 + 3` 전수 검증 완료** | **90** *(총 `.rs` 748)* |

---

### 7.3 정적 분석 한계 구간 (매크로 전개 · 조건부 컴파일 · 동적 디스패치)

순수 소스 텍스트/정적 import 스캔만으로는 런타임 결합이나 생성 코드를 완전히 추적할 수 없는 지점은 아래 4개 범주이며, 리팩터링(`T-01`~`T-10`) 검증 시 반드시 명시된 보조 검증 명령을 병행해야 한다.

1. **절차적 매크로(`#[derive(Widget)]` / `#[derive(View)]`) 컴파일 타임 코드 생성 (`10`개 파일 관련, 쇼케이스 실제 컴포넌트 `4`개):**
   - 위치: `apps/showcase/src/ui/pages/{main_page.rs, stress_panel.rs}`, `apps/showcase/src/ui/controls/{item_chip.rs, stress_metric_card.rs}` 및 코드 생성기 `crates/ui-macros/src/{lib.rs, codegen*}`.
   - 한계: 형제 `.htmlx`/`.css` 파일을 컴파일 타임에 파싱해 `const _: () = { impl ::ui::__private::ComponentInstance<...> for ... };` 블록과 `include_bytes!` 의존성을 합성하므로 일반 `use` 그래프에는 `ui::__private::*` 및 자식 컴포넌트 호출 경로가 드러나지 않는다.
   - 보조 검증: `cargo test -p krui-integration-tests --test htmlx_compile_fail_guards --test htmlx_showcase_e2e`.
2. **`#[cfg(...)]` / `#[cfg_attr(...)]` 타깃·피처 조건부 컴파일 (`199`개 파일, 총 `620`개 어트리뷰트 지점):**
   - 주요 축: `target_arch = "wasm32"` (`krui-web`의 `browser_*` 12개 모듈 및 `apps/showcase/src/bin/krui-showcase-wasm/main.rs`는 호스트 데스크톱 `cargo check` 시 비활성), `feature = "gpu"` (`krui-renderer` 내 31개 `wgpu`/`lyon` 모듈), `feature = "desktop"` / `feature = "web-dom"` (`ui` 및 루트 `krui` 내 타입 별칭 `ViewTree`/`NodeId`가 피처 조합에 따라 `krui_core` 또는 `krui_web`으로 스위칭됨), OS별 분기(`windows`/`linux`/`macos`/`android`).
   - 보조 검증: 기본 데스크톱 체크 외 `cargo check -p ui --no-default-features --features web-dom`, `cargo check -p krui-renderer --no-default-features`, `cargo check -p krui-web --target wasm32-unknown-unknown`(타깃 설치 시) 교차 실행 필수.
3. **`dyn Trait` 동적 디스패치 및 타입 소거 콜백 (`96`개 프로덕션 파일):**
   - 주요 지점: `ui`의 `Use<dyn Svc>` 서비스 DI 및 `JobApplyFn` (`Box<dyn FnOnce(&mut dyn Any) + Send>`), `&mut dyn RetainedTreeBridge`, `Arc<dyn AsyncWakeBridge>`, `krui-ui-types`의 `Arc<dyn AssetLoader>`, `krui-web`의 `Box<dyn DomBackend>`, `krui-signals` 아레나의 타입 소거 구독자/이펙트 슬롯.
   - 한계: 호출자와 구체 구현체 간 결합이 런타임 DI 조립부(`ShowcaseApp::new()`, `EngineSession`, `WebDomTree::new()`)에서 결정된다.
4. **선언적 매크로(`macro_rules!`) 및 바이너리 에셋 임베딩 (`2`개 + `6`개 파일):**
   - `macro_rules!`: `crates/ui-types/src/for_key.rs` (프리미티브 키 프로브 일괄 생성), `crates/ui/src/component.rs` (`IntoHtmlAttr` 스칼라 구현 일괄 생성).
   - `include_bytes!` / `include_str!`: `crates/renderer/src/{blur_pass.rs, gpu_context.rs, wgpu_pipeline.rs}` (`.wgsl` 셰이더 3종), `crates/css-engine/src/engine.rs` & `crates/web-dom/src/ua_css.rs` (UA 기본 스타일시트), `crates/ui-macros/src/codegen.rs` (`.htmlx`/`.css` 변경 추적용 리터럴 생성).
