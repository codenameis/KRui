use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwBreadcrumbs {
    active_depth: Prop<u8>,
    navigate: Emit<u8>,
}

impl TwBreadcrumbs {
    fn go_0(&mut self) {
        self.navigate.emit(0);
    }

    fn go_1(&mut self) {
        self.navigate.emit(1);
    }

    fn go_2(&mut self) {
        self.navigate.emit(2);
    }

    fn go_3(&mut self) {
        self.navigate.emit(3);
    }
}
