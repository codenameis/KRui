use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiProgressBar {
    kind: Prop<&'static str>,
    indeterminate: Prop<bool>,
    pct_css: Prop<String>,
    deg_css: Prop<String>,
    label: Prop<String>,
}
