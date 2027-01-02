use ui::{Prop, Widget};

#[derive(Widget)]
pub struct M3MorphLoader {
    paused: Prop<bool>,
    label: Prop<&'static str>,
}
