use ui::{Prop, Widget};

#[derive(Widget)]
pub struct TwAvatarStack {
    overflow_label: Prop<&'static str>,
}
