use ui::{Emit, Prop, Widget};

#[derive(Widget)]
#[ui(before_reconcile = "sync_visuals")]
pub struct LgSlider {
    label: Prop<&'static str>,
    #[ui(two_way = "change")]
    value: Prop<u32>,
    discrete: Prop<bool>,
    pct_css: String,
    value_str: String,
    change: Emit<u32>,
}

impl LgSlider {
    fn sync_visuals(&mut self) {
        let clamped = (*self.value).min(100);
        self.pct_css = format!("{clamped}%");
        self.value_str = clamped.to_string();
    }

    fn on_input(&mut self, next: String) {
        if let Ok(parsed) = next.trim().parse::<f32>()
            && parsed.is_finite()
        {
            self.change.emit(parsed.round().clamp(0.0, 100.0) as u32);
        }
    }

    fn snap(&mut self, next: u32) {
        self.change.emit(next.min(100));
    }
}
