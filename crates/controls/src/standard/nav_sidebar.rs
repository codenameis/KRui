use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiNavSidebar {
    expanded: Prop<bool>,
    #[ui(two_way = "select")]
    active: Prop<u8>,
    toggle: Emit<()>,
    select: Emit<u8>,
}

impl UiNavSidebar {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
    }

    fn nav_0(&mut self) {
        self.select.emit(0);
    }

    fn nav_1(&mut self) {
        self.select.emit(1);
    }

    fn nav_2(&mut self) {
        self.select.emit(2);
    }

    fn nav_3(&mut self) {
        self.select.emit(3);
    }
}
