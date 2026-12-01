# KRui Charts 사용 매뉴얼

`krui-charts`(`krui::charts`)는 2D 금융/분석 차트, BI 피벗 엔진, 3D GPU 차트를 제공하는 순수 Rust(`#![forbid(unsafe_code)]`) 차트 패키지입니다. 모든 차트는 **Data 레이어 · Overlay 레이어 · DOM Chrome(요약 바/범례/플로팅 툴팁)** 3계층 구조로 동작하며 데스크탑(`wgpu`/`TinySkia`)과 웹(`krui-web` Canvas2D/WebGPU)에서 동일한 컨트롤러 API를 사용합니다.

---

## 목차

1. [차트 종류 한눈에 보기](#1-차트-종류-한눈에-보기)
2. [공통 설정: 마크업 연결 · 다중 축 · 가이드라인 · 테마 · 줌/미니맵](#2-공통-설정-마크업-연결--다중-축--가이드라인--테마--줌미니맵)
3. [2D 데카르트 차트별 사용법](#3-2d-데카르트-차트별-사용법)
   - [3.1 Line Chart (라인 차트)](#31-line-chart-라인-차트)
   - [3.2 Area Chart (영역 차트)](#32-area-chart-영역-차트)
   - [3.3 Bar Chart (세로·가로·그룹·누적·거래량 막대)](#33-bar-chart-세로가로그룹누적거래량-막대)
   - [3.4 Candlestick / OHLCV & 보조지표·피벗](#34-candlestick--ohlcv--보조지표피벗)
   - [3.5 Band Chart (범위 밴드 / 볼린저 밴드)](#35-band-chart-범위-밴드--볼린저-밴드)
   - [3.6 Scatter Chart (산점도)](#36-scatter-chart-산점도)
   - [3.7 Heatmap Chart (2D 히트맵)](#37-heatmap-chart-2d-히트맵)
4. [2D 비데카르트 차트별 사용법](#4-2d-비데카르트-차트별-사용법)
   - [4.1 Pie & Donut Chart (원형 / 도넛 차트)](#41-pie--donut-chart-원형--도넛-차트)
   - [4.2 Radar / Spider Chart (레이더 차트)](#42-radar--spider-chart-레이더-차트)
5. [BI 피벗 차트 (`PivotChartController`)](#5-bi-피벗-차트-pivotchartcontroller)
6. [3D GPU 차트 (`Chart3dController`)](#6-3d-gpu-차트-chart3dcontroller)
   - [6.1 3D Surface (연속 곡면)](#61-3d-surface-연속-곡면)
   - [6.2 3D Bars (3D 행렬 막대)](#62-3d-bars-3d-행렬-막대)
   - [6.3 3D Scatter (3D 산점도)](#63-3d-scatter-3d-산점도)
7. [실시간 데이터 갱신 및 바인딩 가이드](#7-실시간-데이터-갱신-및-바인딩-가이드)

---

## 1. 차트 종류 한눈에 보기

| 분류 | 차트 유형 | 데이터 (`SeriesData` / 전용 타입) | 스타일 / 뷰 설정 | 컨트롤러 |
|---|---|---|---|---|
| 2D 데카르트 | Line | `SeriesData::Xy(XyColumns)` | `SeriesStyle::Line(LineStyle)` | `ChartController` |
| 2D 데카르트 | Area | `SeriesData::Xy(XyColumns)` | `SeriesStyle::Area(AreaStyle)` | `ChartController` |
| 2D 데카르트 | Bar (Single/Grouped/Stacked/100%/Volume) | `SeriesData::Xy` 또는 `Ohlc` | `SeriesStyle::Bar(BarStyle)` | `ChartController` |
| 2D 데카르트 | Candlestick (Solid/Hollow/HeikinAshi) | `SeriesData::Ohlc(OhlcColumns)` | `SeriesStyle::Candle(CandleStyleConfig)` | `ChartController` |
| 2D 데카르트 | Band (Envelope / Bollinger) | `SeriesData::Band(BandColumns)` | `SeriesStyle::Band(BandStyle)` | `ChartController` |
| 2D 데카르트 | Scatter | `SeriesData::Xy(XyColumns)` | `SeriesStyle::Scatter(ScatterStyle)` | `ChartController` |
| 2D 데카르트 | Heatmap | `SeriesData::Heatmap(HeatmapGrid)` | `SeriesStyle::Heatmap(HeatmapStyle)` | `ChartController` |
| 2D 비데카르트 | Pie / Donut | `SeriesData::Pie(Vec<PieSlice>)` | `SeriesStyle::Pie(PieStyle)` | `ChartController` |
| 2D 비데카르트 | Radar / Spider | `SeriesData::Radar(RadarData)` | `SeriesStyle::Radar(RadarStyle)` | `ChartController` |
| BI 피벗 | Grouped/Stacked/100%/Line/Area/Heatmap/Pie | `PivotTable` | `PivotSpec` + `PivotChartView` | `PivotChartController` |
| 3D GPU | 3D Surface | `Chart3dDataset::Surface(Surface3dData)` | `Chart3dKind::Surface` in `Chart3dSpec` | `Chart3dController` |
| 3D GPU | 3D Bars | `Chart3dDataset::Bar3d(Bar3dData)` | `Chart3dKind::Bar3d` in `Chart3dSpec` | `Chart3dController` |
| 3D GPU | 3D Scatter | `Chart3dDataset::Scatter3d(Scatter3dData)` | `Chart3dKind::Scatter3d` in `Chart3dSpec` | `Chart3dController` |

---

## 2. 공통 설정: 마크업 연결 · 다중 축 · 가이드라인 · 테마 · 줌/미니맵

### 2.1 `.krui` 템플릿에 2D 차트 마운트하기

`crates/ui/components/charts.krui`가 `<ChartCard>`와 `.krui-chart-*` 스타일 클래스를 제공합니다. 앱 뷰에서는 `ChartController` 필드를 아래처럼 두 겹의 `<canvas>`와 툴팁 DOM에 바인딩합니다.

```html
<ChartCard title="Metric Overview" subtitle="2D Canvas">
    <!-- 상단 요약 바 -->
    <div class="krui-chart-docked">
        <span>{ctrl.docked_summary}</span>
        <span>{ctrl.viewport_status}</span>
    </div>

    <!-- 클릭 토글 가능한 범례 알약 -->
    <div class="krui-chart-legend">
        <for each="{item in ctrl.legend_items}" key="{item.id}">
            <button
                class="krui-chart-legend-pill krui-chart-legend-pill-{item.visible}"
                onclick="{vm.toggle_series(item.id)}"
            >
                <div class="krui-chart-swatch" style="background-color: {item.color_css};"></div>
                <span>{item.name}</span>
            </button>
        </for>
    </div>

    <!-- 3계층 차트 무대 (400px: .krui-chart-stage / 300px: .krui-chart-stage-compact) -->
    <div class="krui-chart-stage">
        <canvas class="krui-chart-layer-data" draw="{ctrl.data_draw}" />
        <canvas
            class="krui-chart-layer-overlay"
            draw="{ctrl.overlay_draw}"
            onpointerdown="{ctrl.on_pointer_down}"
            onpointermove="{ctrl.on_pointer_move}"
            onpointerup="{ctrl.on_pointer_up}"
            onwheel="{ctrl.on_wheel}"
        />
        <div
            class="krui-chart-tooltip"
            style="transform: translateX({ctrl.tooltip_x}px) translateY({ctrl.tooltip_y}px); opacity: {ctrl.tooltip_opacity};"
        >
            <span class="krui-chart-tooltip-title">{ctrl.tooltip_title}</span>
            <for each="{row in ctrl.tooltip_items}" key="{row.id}">
                <div class="krui-chart-tooltip-row">
                    <span class="krui-chart-tooltip-name">{row.label}</span>
                    <span class="krui-chart-tooltip-val">{row.value}</span>
                </div>
            </for>
        </div>
    </div>
</ChartCard>
```

> Pie / Donut / Radar 차트처럼 줌을 쓰지 않는 차트는 `<canvas class="krui-chart-layer-overlay">`에서 `onwheel`을 생략해 페이지 스크롤이 자연스럽게 통과하도록 둡니다.

### 2.2 다중 페인 · 이중 Y축 · 고정 Min/Max (`YAxisSpec`)

`ChartSpec::panes`에 여러 `ChartPaneSpec`을 쌓아 X축 줌·팬·크로스헤어를 공유할 수 있습니다. 각 페인은 `y_axes`로 좌/우 축(`AxisSide::Left`, `AxisSide::Right`), 축 스케일(`ScaleKind`), 세로 서브밴드 비율(`height_ratio`), 고정 범위(`fixed_domain`)를 가집니다.

```rust
use krui::charts::*;

let pane_price = ChartPaneSpec {
    id: PaneId::new(0),
    title: "Price & Volume".to_string(),
    weight: 0.72,
    y_axes: vec![
        // 상단 24%..100% 구간에 배치한 우측 가격축 (자동 범위)
        YAxisSpec {
            id: AxisId::new(0),
            side: AxisSide::Right,
            height_ratio: [0.24, 1.0],
            scale_kind: ScaleKind::Linear, // Linear | Log | Percent
            fixed_domain: None,
            title: "Price".to_string(),
            percent_anchor: 1.0,
        },
        // 하단 0%..22% 서브밴드에 배치한 좌측 거래량 축
        YAxisSpec {
            id: AxisId::new(1),
            side: AxisSide::Left,
            height_ratio: [0.0, 0.22],
            title: "Vol".to_string(),
            ..YAxisSpec::default()
        },
    ],
};

// RSI처럼 Min/Max가 고정된 보조 페인
let pane_rsi = ChartPaneSpec {
    id: PaneId::new(1),
    title: "RSI(14)".to_string(),
    weight: 0.28,
    y_axes: vec![YAxisSpec {
        id: AxisId::new(0),
        side: AxisSide::Right,
        fixed_domain: Some(Domain::normalized(0.0, 100.0)),
        ..YAxisSpec::default()
    }],
};
```

- `ScaleKind::Percent`를 쓸 때는 `percent_anchor`에 기준값(예: 첫 종가)을 넣습니다.
- `ChartSpec::orientation`을 `ChartOrientation::Horizontal`로 두면 도메인 축과 값 축이 X↔Y로 뒤집힙니다.

### 2.3 가이드라인 · 강조 구간 · 이벤트 핀

```rust
let ref_lines = vec![
    ReferenceLine {
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        value: 0.0,
        label: "Zero Threshold".to_string(),
        color: rgba(0xf5, 0x9e, 0x0b, 0xff),
        width: 1.4,
        dash: LineDash::Dashed,
    },
];

let ref_zones = vec![
    ReferenceZone {
        pane: PaneId::new(1),
        y_axis: AxisId::new(0),
        y_min: Some(70.0),
        y_max: Some(100.0), // None이면 페인 끝까지 확장
        fill: rgba(0xe1, 0x1d, 0x48, 0x22),
        label: "Overbought".to_string(),
    },
];

let events = vec![
    EventMarker {
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        x: 120.0,
        y: 74_500.0,
        label: "DIV".to_string(),
        shape: MarkerShape::TriangleDown,
        color: rgba(0xef, 0x44, 0x44, 0xff),
    },
];
```

이 세 벡터는 각각 `ChartSpec::reference_lines`, `ChartSpec::reference_zones`, `ChartSpec::event_markers`에 넣습니다.

### 2.4 테마 프리셋 및 금융 색상 관례

| 프리셋 (`ThemePresetKind`) | 생성 함수 | 설명 |
|---|---|---|
| `Light` | `ChartTheme::light()` | 밝은 기본 UI 테마 |
| `Dark` | `ChartTheme::dark()` | 중립 슬레이트 다크 테마 |
| `TradingDarkKr` | `ChartTheme::trading_dark_kr()` | 다크 트레이딩 테마 (양봉 빨강 / 음봉 파랑) |
| `TradingDarkUs` | `ChartTheme::trading_dark_us()` | 다크 트레이딩 테마 (양봉 초록 / 음봉 빨강) |
| `MinimalPrint` | `ChartTheme::minimal_print()` | 보고서/인쇄용 고대비 흰 배경 테마 |
| `HighContrast` | `ChartTheme::high_contrast()` | WCAG AAA 고대비 다크 테마 |

- 테마만 바꿀 때: `ctrl.apply_chart_theme_preset(ThemePresetKind::TradingDarkUs)` 또는 `ctrl.apply_chart_theme(theme.with_market_convention(MarketConvention::KrJp))`
- KRui 라이트/다크 전환 연동: `ctrl.sync_color_scheme(scheme)`

### 2.5 확대·가로 스크롤 · 개요 미니맵(`MinimapMode`)

`ChartSpec::minimap`으로 차트 하단 개요 미니맵 표시 정책을 선택합니다.

| `MinimapMode` | 동작 |
|---|---|
| `Hidden` (기본값) | 미니맵을 표시하지 않음 |
| `AutoWhenZoomed` | 100% 상태에서는 숨기고, X축을 확대하면 하단에 `44px` 높이(여백 `52px`) 미니맵을 자동 표시 |
| `Always` | 100% 상태를 포함해 항상 하단 미니맵 표시 |

런타임에 전환할 때는 `ctrl.set_minimap_mode(MinimapMode::AutoWhenZoomed)`를 호출합니다.

| 조작 | 2D 플롯 영역 위 | 하단 미니맵 위 |
|---|---|---|
| 세로 마우스 휠 | 커서 X 기준 확대/축소 | 현재 창을 좌/우로 스크롤 |
| `Shift` + 세로 휠 | 현재 확대 폭 비율로 좌/우 스크롤 | — |
| 가로 휠 / 트랙패드 `delta_x` | 좌/우 수평 팬 | 좌/우 수평 팬 |
| `Ctrl` + 세로 휠 | (플롯 확대와 동일) | 미니맵 클릭 X 기준 확대/축소 |
| 마우스 왼쪽 드래그 | 차트 X 도메인 팬 | 창 본체 이동 또는 좌/우 핸들 폭 조절 |
| 미니맵 빈 영역 클릭 | — | 해당 위치로 창 중심 이동 후 드래그 |
| 더블 클릭 | 전체 보기(`100%`) 복원 | — |

---

## 3. 2D 데카르트 차트별 사용법

### 3.1 Line Chart (라인 차트)

- **데이터**: `SeriesData::Xy(XyColumns::new(xs, ys))` (`f64::NAN` 값은 결측 구간으로 자동 끊어짐)
- **스타일**: `SeriesStyle::Line(LineStyle)`
- **주요 옵션**:
  - `curve`: `CurveKind::Linear` | `StepAfter` | `MonotoneCubic` (오버슈트 없는 부드러운 단조 3차 보간)
  - `dash`: `LineDash::Solid` | `Dashed` | `Dotted` | `Custom([dash, gap])`
  - `color`: `StrokeColor::ThemePalette(idx)` | `Solid(color)` | `Threshold { baseline, above, below }` | `Gradient(grad)`
  - `marker`: `PointMarker` (`shape`, `radius`, `fill`, `stroke`, `stroke_width`, `visibility`)
  - `lttb_threshold`: 포인트 수가 임계값을 넘으면 LTTB 다운샘플링 적용 (기본 `4_000`, `0`이면 비활성화)

```rust
use krui::charts::*;

let mut ds = ChartDataset::new();
let xs: Vec<f64> = (0..48).map(|i| i as f64).collect();
let ys: Vec<f64> = xs.iter().map(|&x| (x * 0.25).sin() * 25.0).collect();
let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(xs, ys)));

let spec = ChartSpec {
    title: "Line AA + Threshold Split".to_string(),
    minimap: MinimapMode::AutoWhenZoomed,
    tooltip_mode: TooltipMode::Both,
    series: vec![SeriesSpec {
        id: s0,
        name: "Net Alpha".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 0,
        style: SeriesStyle::Line(LineStyle {
            color: StrokeColor::Threshold {
                baseline: 0.0,
                above: rgba(0x25, 0x63, 0xeb, 0xff),
                below: rgba(0xe1, 0x1d, 0x48, 0xff),
            },
            width: 2.4,
            dash: LineDash::Solid,
            curve: CurveKind::MonotoneCubic,
            marker: PointMarker {
                shape: MarkerShape::Diamond,
                radius: 4.5,
                visibility: MarkerVisibility::Auto { min_gap_px: 20.0 },
                ..PointMarker::default()
            },
            ..LineStyle::default()
        }),
    }],
    ..ChartSpec::default()
};

let ctrl = ChartController::new(spec, ds, ChartTheme::light());
```

### 3.2 Area Chart (영역 차트)

- **데이터**: `SeriesData::Xy(XyColumns)`
- **스타일**: `SeriesStyle::Area(AreaStyle)`
- **주요 옵션**:
  - `baseline`: 채움이 내려가는 기준 Y값 (기본 `0.0`, 음수 영역까지 채우려면 `-40.0` 등 지정)
  - `fill_alpha`: 상단 곡선 기준 채움 불투명도 (`0.0..=1.0`, `baseline` 방향으로 투명해지는 수직 그라데이션)
  - `curve`, `dash`, `stroke_width`, `marker`: 상단 외곽선 스타일 (`LineStyle`과 동일)

```rust
let area_style = SeriesStyle::Area(AreaStyle {
    color: StrokeColor::ThemePalette(4),
    stroke_width: 2.0,
    dash: LineDash::Solid,
    curve: CurveKind::MonotoneCubic,
    baseline: 0.0,
    fill_alpha: 0.28,
    marker: PointMarker {
        shape: MarkerShape::Circle,
        radius: 3.5,
        visibility: MarkerVisibility::HoverOnly,
        ..PointMarker::default()
    },
});
```

### 3.3 Bar Chart (세로·가로·그룹·누적·거래량 막대)

- **데이터**:
  - 일반 막대: `SeriesData::Xy(XyColumns::new((0..n).map(|i| i as f64).collect(), values))` + `ChartSpec::x_categories`
  - 캔들 거래량 막대: 캔들과 같은 `SeriesData::Ohlc`의 `SeriesId`를 연결 (`volume_linked_ohlc: Some(id_ohlc)`)
- **스타일**: `SeriesStyle::Bar(BarStyle)`
- **주요 옵션**:
  - `mode`: `BarMode::Single` | `Grouped` (나란히) | `Stacked` (누적) | `Stacked100Pct` (0~100% 비중 누적)
  - `stack_group`: 서로 독립된 누적 그룹을 나눌 때 다른 `u8` 값 지정
  - `width_ratio`: 슬롯 대비 막대 너비 비율 (`0.1..=0.95`, 기본 `0.72`)
  - 가로 막대 차트: `ChartSpec::orientation = ChartOrientation::Horizontal`

```rust
use krui::charts::*;

let categories = vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()];
let xs = vec![0.0, 1.0, 2.0, 3.0];

let mut ds = ChartDataset::new();
let s_a = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), vec![120.0, 150.0, 170.0, 190.0])));
let s_b = ds.push_series(SeriesData::Xy(XyColumns::new(xs, vec![90.0, 110.0, 130.0, 145.0])));

let spec = ChartSpec {
    title: "Quarterly Grouped Revenue".to_string(),
    x_categories: categories,
    orientation: ChartOrientation::Vertical, // Horizontal로 바꾸면 가로 막대
    series: vec![
        SeriesSpec {
            id: s_a,
            name: "Cloud".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Bar(BarStyle {
                color: StrokeColor::ThemePalette(0),
                mode: BarMode::Grouped, // Stacked / Stacked100Pct 선택 가능
                width_ratio: 0.72,
                ..BarStyle::default()
            }),
        },
        SeriesSpec {
            id: s_b,
            name: "Enterprise".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 1,
            style: SeriesStyle::Bar(BarStyle {
                color: StrokeColor::ThemePalette(1),
                mode: BarMode::Grouped,
                width_ratio: 0.72,
                ..BarStyle::default()
            }),
        },
    ],
    ..ChartSpec::default()
};
```

### 3.4 Candlestick / OHLCV & 보조지표·피벗

- **데이터**: `SeriesData::Ohlc(OhlcColumns::new(time, open, high, low, close, volume))`
- **스타일**: `SeriesStyle::Candle(CandleStyleConfig::standard(CandleKind::...))`
  - `CandleKind::Solid`: 기본 채움 캔들
  - `CandleKind::Hollow`: 상승봉 속 빈 캔들
  - `CandleKind::HeikinAshi`: 평균봉 변환(렌더링 시 스크래치에서 자동 계산)
- **거래량 연동**: 같은 `id_ohlc`를 두 번째 `SeriesSpec`에 연결하고 `BarStyle { volume_linked_ohlc: Some(id_ohlc), .. }` + `AxisId::new(1)`(`height_ratio: [0.0, 0.22]`)로 하단 서브밴드에 표시합니다. 양봉/음봉 색상은 `MarketConvention`을 자동으로 따릅니다.

```rust
use krui::charts::*;

let ohlc = OhlcColumns::new(time, open, high, low, close.clone(), volume);
let bb = bollinger_bands(&ohlc.close, 20, 2.0);
let sma20 = sma(&ohlc.close, 20);
let rsi14 = rsi(&ohlc.close, 14);

// 직전 봉 기반 지지/저항 피벗 라인 생성
let last = ohlc.len() - 1;
let pivots = compute_market_pivots(
    ohlc.high[last],
    ohlc.low[last],
    ohlc.close[last],
    ohlc.open[last],
    MarketPivotMethod::Classic, // Classic | Fibonacci | Camarilla | Woodie
);
let theme = ChartTheme::trading_dark_kr();
let ref_lines = market_pivots_to_references(pivots, PaneId::new(0), AxisId::new(0), &theme);

// 프랙탈 스윙 고점/저점 마커 검출
let swings = detect_swing_pivots(&ohlc, 5, 5);
let events = swing_pivots_to_events(&swings, PaneId::new(0), AxisId::new(0), &theme);
```

- **추가 내장 지표 함수**: `ema(values, period)`, `macd(values, fast, slow, signal_period)` -> `MacdOutput { macd, signal, histogram }`, `normalize_anchor_return(values, anchor_idx)`.

### 3.5 Band Chart (범위 밴드 / 볼린저 밴드)

- **데이터**: `SeriesData::Band(BandColumns::new(x, upper, lower))`
- **스타일**: `SeriesStyle::Band(BandStyle { fill, stroke, stroke_width })`
- 볼린저 밴드(`bb.upper`, `bb.lower`), 예측 신뢰 구간, 허용 오차 상하한 밴드를 반투명 면과 선택적 경계선으로 그립니다.

```rust
let bb_id = ds.push_series(SeriesData::Band(BandColumns::new(
    ohlc.time.clone(),
    bb.upper,
    bb.lower,
)));
let bb_spec = SeriesSpec {
    id: bb_id,
    name: "BB(20, 2.0)".to_string(),
    pane: PaneId::new(0),
    y_axis: AxisId::new(0),
    visibility: VisibilityMode::Visible,
    palette_index: 4,
    style: SeriesStyle::Band(BandStyle {
        fill: rgba(0x63, 0x66, 0xf1, 0x22),
        stroke: Some(rgba(0x81, 0x8c, 0xf8, 0x90)),
        stroke_width: 1.0,
    }),
};
```

### 3.6 Scatter Chart (산점도)

- **데이터**: `SeriesData::Xy(XyColumns::new(xs, ys))`
- **스타일**: `SeriesStyle::Scatter(ScatterStyle { marker, color })`
- **팁**: 선 연결 없이 X/Y 이산 점군을 그립니다. 점 간 거리에 따른 개별 픽킹이 필요하면 `ChartSpec::tooltip_trigger = TooltipTrigger::NearestPoint`를 사용하세요.
- `MarkerShape`: `Circle`, `Square`, `Diamond`, `TriangleUp`, `TriangleDown`, `Cross`, `Plus`, `Ring` (`None`이면 표시 안 함).
- `MarkerFill`: `Solid(Color)`, `InheritSeries`, `Hollow`.

```rust
let s_scatter = ds.push_series(SeriesData::Xy(XyColumns::new(xs, ys)));
let scatter_spec = SeriesSpec {
    id: s_scatter,
    name: "Latency Clusters".to_string(),
    pane: PaneId::new(0),
    y_axis: AxisId::new(0),
    visibility: VisibilityMode::Visible,
    palette_index: 0,
    style: SeriesStyle::Scatter(ScatterStyle {
        color: rgba(0x06, 0xb6, 0xd4, 0xff),
        marker: PointMarker {
            shape: MarkerShape::Circle,
            radius: 4.5,
            fill: MarkerFill::InheritSeries,
            stroke: Some(rgba(0xff, 0xff, 0xff, 0xd0)),
            stroke_width: 1.2,
            visibility: MarkerVisibility::Always,
        },
    }),
};
```

### 3.7 Heatmap Chart (2D 히트맵)

- **데이터**: `SeriesData::Heatmap(HeatmapGrid)`
  - `rows`, `cols`: 행/열 개수
  - `values`: 행 우선 평탄화 배열(`row * cols + col` 길이 = `rows * cols`)
  - `x_labels`, `y_labels`: 열/행 라벨 (축 라벨 표시를 위해 `ChartSpec::x_categories`와 `ChartSpec::y_categories`에도 함께 채우면 축 눈금과 툴팁에 그대로 표시됩니다.)
- **스타일**: `SeriesStyle::Heatmap(HeatmapStyle { low_color, mid_color, high_color, show_values })`
- **팁**: `TooltipTrigger::Item`을 쓰면 셀 중심이 아니라 호버한 셀 자체의 값이 정확히 픽킹됩니다. `ChartOrientation::Horizontal`로 X↔Y 전치도 가능합니다.

```rust
let mut ds = ChartDataset::new();
let x_labels = vec!["Mon".into(), "Tue".into(), "Wed".into()];
let y_labels = vec!["09:00".into(), "14:00".into()];
let h_id = ds.push_series(SeriesData::Heatmap(HeatmapGrid {
    x_labels: x_labels.clone(),
    y_labels: y_labels.clone(),
    values: vec![12.0, 48.0, 91.0, 35.0, 74.0, 18.0],
    rows: 2,
    cols: 3,
    revision: 1,
}));

let spec = ChartSpec {
    title: "Traffic Intensity".to_string(),
    x_categories: x_labels,
    y_categories: y_labels,
    tooltip_trigger: TooltipTrigger::Item,
    series: vec![SeriesSpec {
        id: h_id,
        name: "Load".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 0,
        style: SeriesStyle::Heatmap(HeatmapStyle {
            low_color: rgba(0x1e, 0x29, 0x3b, 0xff),
            mid_color: rgba(0x0e, 0xa5, 0xe9, 0xff),
            high_color: rgba(0xf4, 0x3f, 0x5e, 0xff),
            show_values: VisibilityMode::Visible,
        }),
    }],
    ..ChartSpec::default()
};
```

---

## 4. 2D 비데카르트 차트별 사용법

### 4.1 Pie & Donut Chart (원형 / 도넛 차트)

- **데이터**: `SeriesData::Pie(Vec<PieSlice>)` (`PieSlice { label, value, color: Option<Color> }`)
- **스타일**: `SeriesStyle::Pie(PieStyle)`
  - `inner_radius_ratio`: `0.0`이면 꽉 찬 **Pie**, `0.56` 등 양수면 중앙이 뚫린 **Donut** (최대 `0.85`로 클램프)
  - `pad_px`: 조각 사이 간격(px)
  - `show_center_total`: 도넛 중앙 홀에 합계 표시 여부 (`Visible` / `Hidden`)
  - `color: None`인 조각은 `ChartTheme::palette`를 순환 적용합니다.

```rust
let mut ds = ChartDataset::new();
let id = ds.push_series(SeriesData::Pie(vec![
    PieSlice { label: "Equities".into(), value: 42.0, color: None },
    PieSlice { label: "Bonds".into(), value: 28.0, color: None },
    PieSlice { label: "Cash".into(), value: 30.0, color: None },
]));
let spec = ChartSpec {
    title: "Portfolio Allocation".to_string(),
    series: vec![SeriesSpec {
        id,
        name: "Portfolio".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 0,
        style: SeriesStyle::Pie(PieStyle {
            inner_radius_ratio: 0.56, // 0.0 => Pie
            pad_px: 1.5,
            show_center_total: VisibilityMode::Visible,
            ..PieStyle::default()
        }),
    }],
    ..ChartSpec::default()
};
```

### 4.2 Radar / Spider Chart (레이더 차트)

- **데이터**: `SeriesData::Radar(RadarData { axes, values, max_value })`
- **스타일**: `SeriesStyle::Radar(RadarStyle { color, width, fill_alpha, marker })`
- **팁**: 하나의 `ChartSpec::series` 안에 여러 `SeriesData::Radar` 시리즈를 넣으면 동일한 `axes` 다각형 위에 겹쳐 그려지며, 각 꼭짓점을 호버할 때 실제 데이터 값이 표시됩니다. `max_value`를 `None`으로 두면 표시 중인 모든 레이더 시리즈의 최대값으로 자동 정규화합니다.

```rust
let axes: Vec<String> = ["Speed", "Memory", "Stability", "UX", "FPS"]
    .into_iter()
    .map(String::from)
    .collect();
let r0 = ds.push_series(SeriesData::Radar(RadarData {
    axes: axes.clone(),
    values: vec![95.0, 88.0, 92.0, 90.0, 98.0],
    max_value: Some(100.0),
}));
let r1 = ds.push_series(SeriesData::Radar(RadarData {
    axes,
    values: vec![72.0, 80.0, 75.0, 78.0, 70.0],
    max_value: Some(100.0),
}));

let spec = ChartSpec {
    title: "Benchmark Radar".to_string(),
    series: vec![
        SeriesSpec {
            id: r0,
            name: "KRui Engine".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Radar(RadarStyle {
                color: StrokeColor::ThemePalette(0),
                width: 2.2,
                fill_alpha: 0.25,
                marker: PointMarker {
                    shape: MarkerShape::Circle,
                    radius: 4.0,
                    visibility: MarkerVisibility::Always,
                    ..PointMarker::default()
                },
            }),
        },
        SeriesSpec {
            id: r1,
            name: "Baseline".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 1,
            style: SeriesStyle::Radar(RadarStyle {
                color: StrokeColor::ThemePalette(1),
                width: 1.8,
                fill_alpha: 0.16,
                marker: PointMarker {
                    shape: MarkerShape::Diamond,
                    radius: 3.5,
                    visibility: MarkerVisibility::Always,
                    ..PointMarker::default()
                },
            }),
        },
    ],
    ..ChartSpec::default()
};
```

---

## 5. BI 피벗 차트 (`PivotChartController`)

테이블형 원시 레코드(`PivotTable`)에서 행/열 그룹화, 집계, 정규화, 정렬, 드릴다운, 축 전치(Transpose), X↔Y 축 반전, 7종 차트 뷰 전환을 코드 몇 줄로 연결할 수 있습니다.

- **핵심 타입**: `PivotTable`, `PivotCell::{Text, Number}`, `PivotSpec`, `PivotChartController`
- **제공 기능**:
  - **집계 (`AggFn`)**: `Sum`, `Avg`, `Count`, `Min`, `Max`, `Median`
  - **정규화 (`NormalizeMode`)**: `None` (`Raw`), `PercentOfRow` (`% Row`), `PercentOfTotal` (`% Total`)
  - **정렬 (`SortOrder`)**: `None`, `LabelAsc`, `LabelDesc`, `ValueAsc`, `ValueDesc`
  - **차트 뷰 (`PivotChartView`)**: `GroupedBar`, `StackedBar`, `Stacked100Bar`, `Line`, `Area`, `Heatmap`, `Pie`
  - **탐색 조작**: `transpose()`, `drill_down()`, `roll_up()`, `toggle_axis_flip()`, `set_filters(...)`
- 내부적으로 `pivot.chart`가 일반 `ChartController`이므로 `.krui` 마크업은 2D 차트와 완전히 동일하게 `pivot.chart.data_draw` / `overlay_draw` 등을 그대로 바인딩하면 됩니다.

```rust
use krui::charts::*;

let mut table = PivotTable::new(&["Region", "Quarter", "Category", "Revenue"]);
table.push_row(vec![
    PivotCell::Text("APAC".into()),
    PivotCell::Text("Q1".into()),
    PivotCell::Text("Cloud".into()),
    PivotCell::Number(420.0),
]);
// ... 추가 행 삽입

let pivot_spec = PivotSpec {
    row_dims: vec!["Region".into(), "Quarter".into()],
    col_dim: Some("Category".into()),
    value_field: "Revenue".into(),
    agg: AggFn::Sum,
    sort: SortOrder::ValueDesc,
    normalize: NormalizeMode::None,
    view: PivotChartView::GroupedBar,
    ..PivotSpec::default()
};

let pivot = PivotChartController::new(table, pivot_spec, ChartTheme::light());

// 런타임 동적 전환
pivot.set_view(PivotChartView::Heatmap);
pivot.set_agg(AggFn::Avg);
pivot.drill_down();       // Region -> Region / Quarter 확장
pivot.transpose();        // Row <-> Col 교환
pivot.toggle_axis_flip(); // Vertical <-> Horizontal 전환
```

---

## 6. 3D GPU 차트 (`Chart3dController`)

3D 차트는 `Chart3dController`가 카메라 회전/줌, Z-버퍼 및 분석적 피킹(`Hit3d`), XYZ 3면 크로스헤어 투영(`overlay_draw`), 플로팅/도킹 툴팁을 담당하고, 실제 3D 메시·컬러맵·조명·등고선 렌더링은 하드웨어 **4× MSAA `wgpu`/WebGPU** 슬롯(데스크탑 `RawWgpuViewport` + `ExternalTextureId`, 웹 `<div id="charts-3d-gpu-slot">`) 또는 `data_draw` SW 경로가 처리합니다.

### 마크업 바인딩

```html
<ChartCard title="3D Analytics">
    <div class="krui-chart-docked">
        <span>{ctrl3d.docked_summary}</span>
        <span>{ctrl3d.camera_status}</span>
    </div>
    <div class="krui-chart-stage-3d">
        <!-- GPU 호스트가 렌더링 타깃을 바인딩하는 슬롯 -->
        <div id="my-3d-gpu-slot" class="krui-chart-layer-data"></div>
        <!-- 3면 XYZ 축, 바닥 그리드, 호버 헤일로, 드롭라인을 그리는 오버레이 캔버스 -->
        <canvas
            class="krui-chart-layer-overlay"
            draw="{ctrl3d.overlay_draw}"
            onpointerdown="{ctrl3d.on_pointer_down}"
            onpointermove="{ctrl3d.on_pointer_move}"
            onpointerup="{ctrl3d.on_pointer_up}"
            onwheel="{ctrl3d.on_wheel}"
        />
        <div
            class="krui-chart-tooltip krui-chart-tooltip-dark"
            style="transform: translateX({ctrl3d.tooltip_x}px) translateY({ctrl3d.tooltip_y}px); opacity: {ctrl3d.tooltip_opacity};"
        >
            <span class="krui-chart-tooltip-title">{ctrl3d.tooltip_title}</span>
            <for each="{row in ctrl3d.tooltip_items}" key="{row.id}">
                <div class="krui-chart-tooltip-row">
                    <span class="krui-chart-tooltip-name">{row.label}</span>
                    <span class="krui-chart-tooltip-val">{row.value}</span>
                </div>
            </for>
        </div>
    </div>
</ChartCard>
```

### 6.1 3D Surface (연속 곡면)

- **데이터**: `Chart3dDataset::Surface(Surface3dData { nx, nz, x_labels, z_labels, y_values })`
  - `nx >= 2`, `nz >= 2`
  - `y_values`는 행 우선 길이 `nx * nz` (`z * nx + x`)
- **전용 옵션**: `contours` (GPU 스크린 공간 등고선), `floor_projection` (XZ 바닥면 높이맵 + 등고선 투영), `wireframe` (격자선 오버레이)

```rust
use krui::charts::*;

let (nx, nz) = (48_usize, 48_usize);
let mut y_values = Vec::with_capacity(nx * nz);
for iz in 0..nz {
    for ix in 0..nx {
        let x = (ix as f64 / (nx - 1) as f64) * 2.0 - 1.0;
        let z = (iz as f64 / (nz - 1) as f64) * 2.0 - 1.0;
        let r = (x * x + z * z).sqrt();
        y_values.push((r * 6.0).cos() * (-r * 1.2).exp() * 30.0 + 40.0);
    }
}

let spec = Chart3dSpec {
    title: "Response Surface".to_string(),
    kind: Chart3dKind::Surface,
    color_map: ColorMap3d::SciChart, // SciChart | Plasma | Viridis | Ocean | Thermal
    contours: VisibilityMode::Visible,
    floor_projection: VisibilityMode::Visible,
    wireframe: VisibilityMode::Hidden,
    y_domain: Some((0.0, 80.0)), // 실시간 갱신 시 Y축 고정하려면 Some((min, max))
    x_title: "X".to_string(),
    y_title: "Z-Val".to_string(),
    z_title: "Depth".to_string(),
};
let ds = Chart3dDataset::Surface(Surface3dData {
    nx,
    nz,
    x_labels: (0..nx).map(|i| format!("X{i}")).collect(),
    z_labels: (0..nz).map(|i| format!("Z{i}")).collect(),
    y_values,
});
let ctrl3d = Chart3dController::new(spec, ds, ChartTheme::trading_dark_kr());
```

### 6.2 3D Bars (3D 행렬 막대)

- **데이터**: `Chart3dDataset::Bar3d(Bar3dData { rows, cols, row_labels, col_labels, values })` (`values` 길이 = `rows * cols`, `r * cols + c`)
- **특징**: 각 셀을 3D 직육면체로 돌출하며 PBR 음영과 선택적 `wireframe` 모서리 외곽선을 지원합니다.

```rust
let spec = Chart3dSpec {
    title: "Revenue 3D Matrix".to_string(),
    kind: Chart3dKind::Bar3d,
    color_map: ColorMap3d::Viridis,
    wireframe: VisibilityMode::Visible,
    ..Chart3dSpec::default()
};
let ds = Chart3dDataset::Bar3d(Bar3dData {
    rows: 2,
    cols: 3,
    row_labels: vec!["APAC".into(), "EMEA".into()],
    col_labels: vec!["Q1".into(), "Q2".into(), "Q3".into()],
    values: vec![18.0, 24.0, 31.0, 14.0, 19.0, 25.0],
});
```

### 6.3 3D Scatter (3D 산점도)

- **데이터**: `Chart3dDataset::Scatter3d(Scatter3dData { xs, ys, zs, labels })`
  - 네 벡터의 길이를 맞춥니다. `xs`, `zs`는 플롯 정규 좌표 범위(권장 `[-0.5, 0.5]`), `ys`는 실제 수치 스칼라(자동 또는 `y_domain` 기준 정규화)를 넣습니다.
- **특징**: 호버/피킹 시 3면 벽 투영선과 드롭라인이 함께 표시됩니다.

```rust
let spec = Chart3dSpec {
    title: "Telemetry 3D Cloud".to_string(),
    kind: Chart3dKind::Scatter3d,
    color_map: ColorMap3d::Plasma,
    ..Chart3dSpec::default()
};
let ds = Chart3dDataset::Scatter3d(Scatter3dData {
    xs: vec![-0.3, 0.0, 0.35],
    ys: vec![28.0, 76.0, 54.0],
    zs: vec![-0.25, 0.15, 0.30],
    labels: vec!["Node A".into(), "Node B".into(), "Node C".into()],
});
```

### 3D 공통 카메라 · 조작 · 커스터마이징

- **마우스 조작**:
  - 왼쪽 드래그: 궤도 회전 (`yaw_deg`, `pitch_deg`)
  - 휠 스크롤: 카메라 거리 확대/축소 (`distance` 범위 `1.55..=4.4`)
  - 더블 클릭: 기본 아이소메트릭 카메라로 초기화
- **컨트롤러 메서드**:
  - `set_camera_preset(CameraPreset3d::Isometric | TopDown | FrontSide)`
  - `set_color_map(ColorMap3d::SciChart | Plasma | Viridis | Ocean | Thermal)`
  - `set_y_domain(Some((min, max)))` / `set_y_domain(None)`
  - `toggle_wireframe()`, `toggle_contours()`, `toggle_floor_projection()`
  - `toggle_auto_orbit()`, `toggle_live_wave()` (애니메이션 프레임 진행은 `tick_orbit(dt_secs)` 또는 `tick_animation(dt_secs)` 호출)
- **GPU 파이프라인 연동**:
  - `pack_chart3d_uniforms`, `build_chart3d_gpu_mesh`, `rebuild_chart3d_data_into`, `rebuild_chart3d_walls_into`, `Chart3dMeshScratch`, `CHART_3D_WGSL`를 사용하면 카메라 회전 시에는 메시 재구축 없이 유니폼만 갱신하고, 동일 그리드(`nx`, `nz`)의 실시간 파형 스트리밍 시에는 `indices_dirty == false` 경로로 정점 버퍼만 덮어씁니다. (`apps/showcase/src/charts3d_wgpu.rs`, `apps/showcase/src/bin/wasm_showcase/web_charts3d*.rs` 참고)

---

## 7. 실시간 데이터 갱신 및 바인딩 가이드

| 용도 | 권장 API | 비고 |
|---|---|---|
| 2D 라인에 점 1개 추가 | `ctrl.update_dataset(\|ds\| ds.append_xy(id, x, y))` | `XyColumns::revision`만 증가, 전체 재할당 없음 |
| 2D 실시간 캔들 틱 갱신 | `ctrl.update_dataset(\|ds\| ds.update_last_ohlc(id, price, delta_vol))` | 마지막 봉의 `high`/`low`/`close`/`volume` 제자리 업데이트 |
| 2D 모델/차트 통째 교체 | `ctrl.set_model(next_spec, next_dataset, reset_zoom)` | `reset_zoom: false`면 현재 확대/팬 위치 유지 |
| 3D 데이터셋 1회/주기 교체 | `ctrl3d.set_dataset(next_ds)` 또는 `ctrl3d.update_dataset(...)` | 호버 중이면 `docked_summary`와 툴팁 수치도 자동 재계산 |
| 3D 외부 `Signal` 자동 구독 | `let _effect = ctrl3d.bind_dataset(external_signal);` | `Effect` 핸들이 살아 있는 동안 신호 변경 시 즉시 3D 차트 동기화 |
| 3D 스트리밍 시 축 점프 방지 | `Chart3dSpec::y_domain = Some((min, max))` 또는 `ctrl3d.set_y_domain(...)` | 프레임마다 Y축 눈금이 흔들리지 않게 고정 |
| 2D 스트리밍 시 축 점프 방지 | `YAxisSpec::fixed_domain = Some(Domain::normalized(min, max))` | 고정 상하한 및 가이드라인(`ReferenceLine`)과 병행 사용 |
