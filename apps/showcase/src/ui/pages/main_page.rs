use crate::ui::controls::item_chip::ItemChip;
use crate::ui::controls::sparkline_card::SparklineCard;
use crate::ui::controls::ui_card::UiCard;
use ui::{Async, Job, Use, View};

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
    sparkline_title: String,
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
}
