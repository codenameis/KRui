use ui::{Emit, Prop, Widget};

#[derive(Widget)]
#[ui(before_reconcile = "sync_visuals")]
pub struct LgGauge {
    label: Prop<&'static str>,
    #[ui(default = 72)]
    value: Prop<u32>,
    pct_css: String,
    deg_css: String,
    adjust: Emit<i32>,
}

impl LgGauge {
    fn sync_visuals(&mut self) {
        let clamped = (*self.value).min(100);
        self.pct_css = format!("{clamped}%");
        self.deg_css = format!("{}deg", (clamped.saturating_mul(360)) / 100);
    }

    fn step(&mut self, delta: i32) {
        self.adjust.emit(delta);
    }
}
