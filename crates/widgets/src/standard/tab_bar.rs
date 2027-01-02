use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiTabBar {
    #[ui(two_way = "select")]
    active: Prop<u8>,
    first: Prop<&'static str>,
    second: Prop<&'static str>,
    third: Prop<&'static str>,
    select: Emit<u8>,
}

impl UiTabBar {
    fn select_tab(&mut self, idx: u8) {
        self.select.emit(idx);
    }
}
