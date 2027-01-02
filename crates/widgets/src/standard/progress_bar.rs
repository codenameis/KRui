use ui::{Prop, Widget};

#[derive(Widget)]
#[ui(before_reconcile = "sync_metrics")]
pub struct UiProgressBar {
    #[ui(default = "linear")]
    kind: Prop<&'static str>,
    indeterminate: Prop<bool>,
    #[ui(default = 64)]
    value: Prop<u32>,
    label: Prop<String>,
    pct_css: String,
    deg_css: String,
    display_label: String,
}

impl UiProgressBar {
    fn sync_metrics(&mut self) {
        let pct = (*self.value).min(100);
        let deg = (pct.saturating_mul(360)) / 100;
        self.pct_css = format!("{pct}%");
        self.deg_css = format!("{deg}deg");
        self.display_label = if self.label.is_empty() {
            format!("{pct}%")
        } else {
            (*self.label).clone()
        };
    }
}
