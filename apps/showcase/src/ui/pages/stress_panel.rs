use crate::stress_bench::{
    format_report_metrics, CssEngineBenchReport, StressBenchService, StressMetricRow, StressTheme,
};
use crate::ui::controls::stress_metric_card::StressMetricCard;
use ui::{Emit, Job, Use, View};

const TIER_COMPACT_CARDS: usize = 400;
const TIER_DEFAULT_CARDS: usize = 1_200;
const TIER_HEAVY_CARDS: usize = 2_400;
const DOM_BATCH_SMALL: u32 = 100;
const DOM_BATCH_LARGE: u32 = 400;

#[derive(View)]
pub struct StressPanel {
    stress_service: Use<dyn StressBenchService>,
    benching: Job<Self>,
    spawn_batch: Emit<u32>,
    clear_chips: Emit<()>,

    density_tier: u8,
    theme_idx: u8,
    has_metrics: bool,
    status_line: String,
    metrics: Vec<StressMetricRow>,
}

impl StressPanel {
    fn selected_card_count(&self) -> usize {
        match self.density_tier {
            0 => TIER_COMPACT_CARDS,
            1 => TIER_DEFAULT_CARDS,
            _ => TIER_HEAVY_CARDS,
        }
    }

    fn on_select_400(&mut self) {
        self.density_tier = 0;
        self.status_line = format!("CSS 스트레스 밀도: {TIER_COMPACT_CARDS} Cards 선택");
    }

    fn on_select_1200(&mut self) {
        self.density_tier = 1;
        self.status_line = format!("CSS 스트레스 밀도: {TIER_DEFAULT_CARDS} Cards 선택");
    }

    fn on_select_2400(&mut self) {
        self.density_tier = 2;
        self.status_line = format!("CSS 스트레스 밀도: {TIER_HEAVY_CARDS} Cards 선택");
    }

    fn on_cycle_theme(&mut self) {
        self.theme_idx = (self.theme_idx + 1) % 3;
        let theme = StressTheme::from_index(self.theme_idx);
        self.status_line = format!("테마 전환: {}", theme.label());
    }

    fn on_run_bench(&mut self) {
        let card_count = self.selected_card_count();
        let theme = StressTheme::from_index(self.theme_idx);
        self.status_line = format!(
            "UI 스트레스 측정 중... ({card_count} Cards · {})",
            theme.label()
        );
        self.benching.run(
            self.stress_service.run_css_bench(card_count, theme),
            Self::on_bench_done,
        );
    }

    fn on_bench_done(&mut self, result: Result<CssEngineBenchReport, String>) {
        match result {
            Ok(report) => {
                self.metrics = format_report_metrics(&report);
                self.has_metrics = true;
                self.status_line = format!(
                    "측정 완료 ({}): {} virtual nodes / {} KB / diag {}",
                    report.theme.label(),
                    report.dom_nodes,
                    report.stylesheet_bytes / 1024,
                    report.diagnostics_count
                );
            }
            Err(err) => {
                self.status_line = format!("벤치마크 실패: {err}");
            }
        }
    }

    fn on_spawn_100(&mut self) {
        self.spawn_batch.emit(DOM_BATCH_SMALL);
        self.status_line = format!("DOM 스트레스 칩 +{DOM_BATCH_SMALL}개 추가 요청");
    }

    fn on_spawn_400(&mut self) {
        self.spawn_batch.emit(DOM_BATCH_LARGE);
        self.status_line = format!("DOM 스트레스 칩 +{DOM_BATCH_LARGE}개 추가 요청");
    }

    fn on_clear_chips(&mut self) {
        self.clear_chips.emit(());
        self.status_line = "DOM 칩 목록 초기화 요청".to_string();
    }
}
