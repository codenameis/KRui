use ui::Widget;

#[derive(Widget)]
pub struct StopBubble {
    outer_count: u32,
    inner_count: u32,
}

impl StopBubble {
    fn on_outer(&mut self) {
        self.outer_count += 1;
    }

    fn on_inner(&mut self) {
        self.inner_count += 1;
    }
}
