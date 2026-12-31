use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3NavRail {
    active: Prop<u8>,
    select: Emit<u8>,
}

impl M3NavRail {
    fn nav_0(&mut self) {
        self.select.emit(0);
    }

    fn nav_1(&mut self) {
        self.select.emit(1);
    }

    fn nav_2(&mut self) {
        self.select.emit(2);
    }
}
