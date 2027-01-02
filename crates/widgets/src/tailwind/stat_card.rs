use ui::{Prop, Widget};

#[derive(Widget)]
pub struct TwStatCard {
    label: Prop<&'static str>,
    value: Prop<&'static str>,
    delta: Prop<&'static str>,
    tone: Prop<&'static str>,
    status: Prop<&'static str>,
}
