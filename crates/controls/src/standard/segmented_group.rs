use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiSegmentedGroup {
    #[ui(two_way = "choose")]
    selected: Prop<u8>,
    first: Prop<&'static str>,
    second: Prop<&'static str>,
    third: Prop<&'static str>,
    choose: Emit<u8>,
}

impl UiSegmentedGroup {
    fn pick_first(&mut self) {
        self.choose.emit(0);
    }

    fn pick_second(&mut self) {
        self.choose.emit(1);
    }

    fn pick_third(&mut self) {
        self.choose.emit(2);
    }
}
