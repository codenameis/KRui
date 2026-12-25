use crate::ui::controls::item_chip::ItemChip;
use crate::ui::pages::stress_panel::StressPanel;
use ui::{Async, Job, Use, View};

const STRESS_ID_OFFSET: u64 = 10_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlItem {
    pub id: u64,
    pub title: String,
    pub message: String,
}

pub trait ItemService: Send + Sync {
    fn fetch_next_item(&self) -> Async<Result<ControlItem, String>>;
}

#[derive(View)]
pub struct MainPage {
    items_service: Use<dyn ItemService>,
    fetching: Job<Self>,

    items: Vec<ControlItem>,
    output_message: String,
    next_stress_id: u64,
}

impl MainPage {
    fn on_request_click(&mut self) {
        self.output_message = "서비스에서 컨트롤 데이터를 가져오는 중...".into();
        self.fetching
            .run(self.items_service.fetch_next_item(), Self::on_item_received);
    }

    fn on_item_received(&mut self, result: Result<ControlItem, String>) {
        match result {
            Ok(item) => {
                self.output_message = format!("'{}' 생성 완료 — 컨트롤을 눌러보세요.", item.title);
                self.items.push(item);
            }
            Err(err) => {
                self.output_message = format!("통신 실패: {err}");
            }
        }
    }

    fn on_chip_select(&mut self, selected_id: u64) {
        if let Some(item) = self.items.iter().find(|it| it.id == selected_id) {
            self.output_message = format!("[컨트롤 #{}] {}", item.id, item.message);
        }
    }

    fn on_spawn_stress_batch(&mut self, count: u32) {
        self.items.reserve(count as usize);
        for _ in 0..count {
            self.next_stress_id = self.next_stress_id.saturating_add(1);
            let id = STRESS_ID_OFFSET.saturating_add(self.next_stress_id);
            self.items.push(ControlItem {
                id,
                title: format!("스트레스 컨트롤 #{id}"),
                message: format!("{id}번 스트레스 칩을 눌러 출력된 메시지입니다."),
            });
        }
        self.output_message = format!(
            "DOM 스트레스 칩 +{count}개 추가 완료 (총 {}개)",
            self.items.len()
        );
    }

    fn on_clear_chips(&mut self) {
        self.items.clear();
        self.output_message = "칩 목록을 초기화했습니다.".into();
    }
}
