use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiItemList {
    variant: Prop<&'static str>,
    selected: Prop<u8>,
    select: Emit<u8>,
}

impl UiItemList {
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
