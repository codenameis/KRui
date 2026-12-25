use ui::{Prop, Widget};

#[derive(Widget)]
pub struct StressMetricCard {
    label: Prop<String>,
    value: Prop<String>,
}
