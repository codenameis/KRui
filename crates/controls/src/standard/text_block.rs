use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiTextBlock {
    scale: Prop<&'static str>,
    tone: Prop<&'static str>,
    emphasized: Prop<bool>,
    text: Prop<&'static str>,
}
