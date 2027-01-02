use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiAppBar {
    title: Prop<&'static str>,
    subtitle: Prop<&'static str>,
}
