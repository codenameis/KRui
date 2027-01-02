use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgPageControl {
    #[ui(two_way = "select")]
    current: Prop<u8>,
    select: Emit<u8>,
}

impl LgPageControl {
    fn prev(&mut self) {
        if *self.current > 0 {
            self.select.emit(*self.current - 1);
        }
    }

    fn next(&mut self) {
        if *self.current < 4 {
            self.select.emit(*self.current + 1);
        }
    }

    fn d0(&mut self) {
        self.select.emit(0);
    }

    fn d1(&mut self) {
        self.select.emit(1);
    }

    fn d2(&mut self) {
        self.select.emit(2);
    }

    fn d3(&mut self) {
        self.select.emit(3);
    }

    fn d4(&mut self) {
        self.select.emit(4);
    }
}
