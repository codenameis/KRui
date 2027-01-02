use ui::{Prop, Widget};

#[derive(Widget)]
#[ui(before_reconcile = "sync_src")]
pub struct UiIcon {
    name: Prop<&'static str>,
    size: Prop<&'static str>,
    svg_src: String,
}

impl UiIcon {
    fn sync_src(&mut self) {
        self.svg_src = crate::icons::resolve_icon_src(*self.name).unwrap_or_default();
    }
}
