use crate::action_button::ActionButton;
use crate::text_box::TextBox;
use ui::View;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SubmittedEntry {
    id: u32,
    name: String,
    note: String,
}

#[derive(View)]
#[ui(on_init = "init")]
pub struct FormDemoPage {
    user_name: String,
    note: String,
    name_error: &'static str,
    status: String,
    entries: Vec<SubmittedEntry>,
    next_id: u32,
}

impl FormDemoPage {
    fn init(&mut self) {
        self.status = "이름과 메시지를 입력하고 등록을 눌러 주세요.".to_string();
        self.next_id = 1;
    }

    fn on_submit(&mut self) {
        let name = self.user_name.trim().to_string();
        if name.is_empty() {
            self.name_error = "이름은 필수 입력 항목입니다.";
            self.status = "입력 항목을 확인해 주세요.".to_string();
            return;
        }
        let note = self.note.trim().to_string();
        let entry_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.name_error = "";
        self.status = format!("{name}님의 항목 #{entry_id}을 등록했습니다.");
        self.entries.push(SubmittedEntry {
            id: entry_id,
            name,
            note,
        });
        self.user_name.clear();
        self.note.clear();
    }

    fn on_reset(&mut self) {
        self.user_name.clear();
        self.note.clear();
        self.name_error = "";
        self.status = "입력 양식을 초기화했습니다.".to_string();
    }
}
