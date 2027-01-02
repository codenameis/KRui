use ui::{Emit, Prop, Widget};

#[derive(Widget)]
#[ui(before_reconcile = "sync_icon")]
pub struct UiButton {
    #[ui(default = "primary")]
    variant: Prop<&'static str>,
    label: Prop<&'static str>,
    icon: Prop<&'static str>,
    disabled: Prop<bool>,
    icon_src: String,
    has_icon_svg: bool,
    press: Emit<()>,
}

impl UiButton {
    fn sync_icon(&mut self) {
        if let Some(src) = crate::icons::resolve_icon_src(*self.icon) {
            self.icon_src = src;
            self.has_icon_svg = true;
        } else {
            self.icon_src.clear();
            self.has_icon_svg = false;
        }
    }

    fn on_click(&mut self) {
        if !*self.disabled {
            self.press.emit(());
        }
    }
}
