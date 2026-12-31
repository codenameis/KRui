use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiStatusBadge {
    kind: Prop<&'static str>,
    tone: Prop<&'static str>,
    text: Prop<&'static str>,
}
