use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3Carousel {
    active: Prop<u8>,
    prev: Emit<()>,
    next: Emit<()>,
}

impl M3Carousel {
    fn on_prev(&mut self) {
        self.prev.emit(());
    }

    fn on_next(&mut self) {
        self.next.emit(());
    }
}
