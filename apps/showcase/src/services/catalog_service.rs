//! Pure component catalog search & category routing service backing `AsyncQuery`.

use super::domain_enums::{ActiveOverlay, ComponentCategory};
use super::domain_rows::CatalogRow;
use super::shell_service::ShowcaseShellService;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

struct CatalogSeed {
    id: i32,
    name: &'static str,
    category: ComponentCategory,
    summary: &'static str,
}

const fn row(
    id: i32,
    name: &'static str,
    category: ComponentCategory,
    summary: &'static str,
) -> CatalogSeed {
    CatalogSeed {
        id,
        name,
        category,
        summary,
    }
}

const CATALOG_ENTRIES: &[CatalogSeed] = &[
    row(
        1,
        "Button (Common buttons)",
        ComponentCategory::Actions,
        "5가지 강조 계층 버튼(Elevated·Filled·Tonal·Outlined·Text)",
    ),
    row(
        2,
        "IconButton",
        ComponentCategory::Actions,
        "토글 가능한 4가지 변형 아이콘 버튼",
    ),
    row(
        3,
        "SegmentedButton",
        ComponentCategory::Actions,
        "단일/그룹 밀도 및 보기 전환 세그먼트 버튼",
    ),
    row(
        4,
        "SplitButton",
        ComponentCategory::Actions,
        "기본 동작 + 보조 메뉴 드롭다운 분할 버튼",
    ),
    row(
        5,
        "Fab",
        ComponentCategory::Actions,
        "Small·Medium·Large 크기별 플로팅 액션 버튼",
    ),
    row(
        6,
        "ExtendedFab",
        ComponentCategory::Actions,
        "아이콘과 레이블이 결합된 확장 플로팅 버튼",
    ),
    row(
        7,
        "FabMenu",
        ComponentCategory::Actions,
        "스피드 다이얼 형태로 펼쳐지는 FAB 메뉴",
    ),
    row(
        8,
        "Badge",
        ComponentCategory::Communication,
        "점(Dot)·숫자 카운트 알림 배지",
    ),
    row(
        9,
        "LinearProgress / CircularProgress",
        ComponentCategory::Communication,
        "선형 진행률 바와 120Hz 0-relayout 원형 스피너",
    ),
    row(
        10,
        "Snackbar",
        ComponentCategory::Communication,
        "하단 작업 알림 및 실행 취소 액션 스낵바",
    ),
    row(
        11,
        "Tooltip",
        ComponentCategory::Communication,
        "호버 일반 툴팁 및 액션 포함 리치 툴팁",
    ),
    row(
        12,
        "Card",
        ComponentCategory::Containment,
        "Elevated/Filled/Outlined 카드와 MICL selectable/details",
    ),
    row(
        13,
        "Carousel",
        ComponentCategory::Containment,
        "0-relayout translateX 수평 카드 캐러셀",
    ),
    row(
        14,
        "Dialog",
        ComponentCategory::Containment,
        "Top-Layer 스크림 모달 대화상자 및 MICL dialog",
    ),
    row(
        15,
        "Divider",
        ComponentCategory::Containment,
        "전체·인셋·수직 1dp 구분선",
    ),
    row(
        16,
        "List",
        ComponentCategory::Containment,
        "선행 아이콘·보조 텍스트·선택 상태 지원 목록",
    ),
    row(
        17,
        "BottomSheet",
        ComponentCategory::Containment,
        "뷰포트 하단 도킹 보조 시트",
    ),
    row(
        18,
        "SideSheet",
        ComponentCategory::Containment,
        "우측 가장자리 인스펙터 측면 시트",
    ),
    row(
        19,
        "TopAppBar / BottomAppBar / Toolbar",
        ComponentCategory::Navigation,
        "상·하단 앱 바 및 도킹/플로팅 툴바",
    ),
    row(
        20,
        "Menu",
        ComponentCategory::Navigation,
        "임시 표면 팝업 메뉴 및 단축키 힌트",
    ),
    row(
        21,
        "NavigationBar / Rail / Drawer",
        ComponentCategory::Navigation,
        "바·레일·드로어 다중 탐색 패턴",
    ),
    row(
        22,
        "Tabs",
        ComponentCategory::Navigation,
        "전환 가능한 Primary/Secondary 피어 탭",
    ),
    row(
        23,
        "CheckboxField",
        ComponentCategory::Selection,
        "양방향 bind_checked 다중 선택 체크박스",
    ),
    row(
        24,
        "Chip",
        ComponentCategory::Selection,
        "Assist·Filter·Input(제거 가능)·Suggestion 칩",
    ),
    row(
        25,
        "DatePicker",
        ComponentCategory::Selection,
        "윤년 6×7 달력 격자 및 ISO 날짜 선택기",
    ),
    row(
        26,
        "TimePicker",
        ComponentCategory::Selection,
        "12H/24H 전환 시·분 스테퍼 및 HH:MM 입력기",
    ),
    row(
        27,
        "RadioField / SelectField",
        ComponentCategory::Selection,
        "상호 배타 라디오 그룹 및 Top-Layer 드롭다운 선택",
    ),
    row(
        28,
        "SliderField",
        ComponentCategory::Selection,
        "단계별 드래그/키보드 조작 범위 슬라이더",
    ),
    row(
        29,
        "Switch",
        ComponentCategory::Selection,
        "스프링 썸 이동 0-relayout 토글 스위치",
    ),
    row(
        30,
        "SearchBar / SearchView",
        ComponentCategory::TextInputs,
        "실시간 M3 카탈로그 필터링 검색바·검색 뷰",
    ),
    row(
        31,
        "TextField",
        ComponentCategory::TextInputs,
        "Filled·Outlined 한국어 IME 지원 텍스트 입력 필드",
    ),
];

/// Filters catalog entries matching `query` across name, category, and summary.
#[must_use]
pub fn filter_catalog_rows(query: &str) -> Vec<CatalogRow> {
    let q = query.trim().to_ascii_lowercase();
    CATALOG_ENTRIES
        .iter()
        .filter(|entry| {
            q.is_empty()
                || entry.name.to_ascii_lowercase().contains(&q)
                || entry.category.title().to_ascii_lowercase().contains(&q)
                || entry.summary.to_ascii_lowercase().contains(&q)
        })
        .map(|entry| CatalogRow {
            id: entry.id,
            name: entry.name.to_string(),
            category: entry.category.title().to_string(),
            category_kind: entry.category,
            summary: entry.summary.to_string(),
        })
        .collect()
}

/// Async query future type returned by [`ShowcaseCatalogService::search_async`].
pub type CatalogQueryFuture = Pin<Box<dyn Future<Output = Result<Vec<CatalogRow>, String>> + Send>>;

/// Pure catalog search & navigation domain service contract.
pub trait ShowcaseCatalogService: Send + Sync + 'static {
    fn search_sync(&self, query: &str) -> Vec<CatalogRow>;
    fn search_async(&self, query: String) -> CatalogQueryFuture;
    fn pick_category(&self, category: ComponentCategory);
    fn dismiss_search_overlay(&self);
}

/// In-memory catalog service delegating category selection to [`ShowcaseShellService`].
pub struct InMemoryCatalogService {
    shell: Arc<dyn ShowcaseShellService>,
}

impl InMemoryCatalogService {
    /// Creates an [`InMemoryCatalogService`] wired to `shell`.
    #[must_use]
    pub fn new(shell: Arc<dyn ShowcaseShellService>) -> Self {
        Self { shell }
    }
}

impl ShowcaseCatalogService for InMemoryCatalogService {
    fn search_sync(&self, query: &str) -> Vec<CatalogRow> {
        filter_catalog_rows(query)
    }

    fn search_async(&self, query: String) -> CatalogQueryFuture {
        let rows = filter_catalog_rows(&query);
        Box::pin(std::future::ready(Ok(rows)))
    }

    fn pick_category(&self, category: ComponentCategory) {
        if self.shell.active_overlay() == ActiveOverlay::SearchOverlay {
            self.shell.close_overlay();
        }
        self.shell.select_category(category);
    }

    fn dismiss_search_overlay(&self) {
        self.shell.close_overlay();
    }
}
