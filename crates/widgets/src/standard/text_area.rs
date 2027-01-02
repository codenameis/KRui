use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiTextArea {
    label: Prop<&'static str>,
    placeholder: Prop<&'static str>,
    #[ui(two_way = "change")]
    value: Prop<String>,
    count_text: Prop<String>,
    disabled: Prop<bool>,
    change: Emit<String>,
}

impl UiTextArea {
    fn on_input(&mut self, next: String) {
        self.change.emit(next);
    }
}
