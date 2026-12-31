use super::mid_view::MidView;
use ui::View;

#[derive(View)]
pub struct OuterView {
    prefix: String,
    result: String,
    count: u32,
}

impl OuterView {
    fn on_init(&mut self) {
        self.prefix = "nested:".to_string();
    }

    fn on_mid_forwarded(&mut self, value: String) {
        self.result = value;
        self.count += 1;
    }
}
