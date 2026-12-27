use ui::View;

#[derive(View)]
pub struct NestedIfFloat {
    outer: bool,
    inner: bool,
    ratio: f32,
}

impl NestedIfFloat {
    fn on_flip(&mut self) {
        self.outer = !self.outer;
    }

    fn on_inner(&mut self) {
        self.inner = !self.inner;
    }

    fn on_high(&mut self) {
        self.ratio = 0.75;
    }
}
