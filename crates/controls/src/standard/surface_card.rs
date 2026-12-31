use ui::{Prop, Widget};

#[derive(Widget)]
pub struct UiSurfaceCard {
    variant: Prop<&'static str>,
}
