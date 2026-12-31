use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiTabBar {
    active: Prop<u8>,
    first: Prop<&'static str>,
    second: Prop<&'static str>,
    third: Prop<&'static str>,
    select: Emit<u8>,
}

impl UiTabBar {
    fn tab_0(&mut self) {
        self.select.emit(0);
    }

    fn tab_1(&mut self) {
        self.select.emit(1);
    }

    fn tab_2(&mut self) {
        self.select.emit(2);
    }
}
