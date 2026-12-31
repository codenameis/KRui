use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgOutlineTree {
    expanded: Prop<bool>,
    selected: Prop<u8>,
    toggle: Emit<()>,
    select: Emit<u8>,
}

impl LgOutlineTree {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
    }

    fn pick_0(&mut self) {
        self.select.emit(0);
    }

    fn pick_1(&mut self) {
        self.select.emit(1);
    }

    fn pick_2(&mut self) {
        self.select.emit(2);
    }
}
