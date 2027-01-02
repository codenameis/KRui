use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgRating {
    #[ui(two_way = "change")]
    score: Prop<u8>,
    change: Emit<u8>,
}

impl LgRating {
    fn s1(&mut self) {
        self.change.emit(1);
    }

    fn s2(&mut self) {
        self.change.emit(2);
    }

    fn s3(&mut self) {
        self.change.emit(3);
    }

    fn s4(&mut self) {
        self.change.emit(4);
    }

    fn s5(&mut self) {
        self.change.emit(5);
    }
}
