use super::confirm_dialog::ConfirmDialog;
use super::preview_view::PreviewView;
use super::ui_card::UiCard;
use ui::View;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlotItem {
    pub id: u64,
    pub label: String,
}

#[derive(View)]
pub struct SlotsPage {
    elevated: bool,
    card_title: String,
    dialog_open: bool,
    dialog_title: String,
    target_id: u64,
    refresh_count: u32,
    extra_count: u32,
    confirm_count: u32,
    cancel_count: u32,
    items: Vec<SlotItem>,
}

impl SlotsPage {
    fn on_seed(&mut self) {
        self.elevated = true;
        self.card_title = "Header From Parent".to_string();
        self.dialog_title = "Confirm Delete".to_string();
        self.target_id = 42;
        self.items = vec![
            SlotItem {
                id: 1,
                label: "Alpha".to_string(),
            },
            SlotItem {
                id: 2,
                label: "Beta".to_string(),
            },
        ];
    }

    fn on_refresh(&mut self) {
        self.refresh_count += 1;
    }

    fn on_toggle_dialog(&mut self) {
        self.dialog_open = !self.dialog_open;
    }

    fn on_extra_action(&mut self) {
        self.extra_count += 1;
    }

    fn on_confirm(&mut self) {
        self.confirm_count += 1;
        self.dialog_open = false;
    }

    fn on_cancel(&mut self) {
        self.cancel_count += 1;
        self.dialog_open = false;
    }
}
