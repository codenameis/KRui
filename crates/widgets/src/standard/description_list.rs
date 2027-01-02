use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiDescriptionList {
    k1: Prop<&'static str>,
    v1: Prop<&'static str>,
    k2: Prop<&'static str>,
    v2: Prop<&'static str>,
    k3: Prop<&'static str>,
    v3: Prop<&'static str>,
    k4: Prop<&'static str>,
    v4: Prop<&'static str>,
}
