use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct UiRadioGroup {
    #[ui(two_way = "choose")]
    selected: Prop<u8>,
    first: Prop<&'static str>,
    second: Prop<&'static str>,
    third: Prop<&'static str>,
    choose: Emit<u8>,
}

impl UiRadioGroup {
    fn pick_0(&mut self) {
        self.choose.emit(0);
    }

    fn pick_1(&mut self) {
        self.choose.emit(1);
    }

    fn pick_2(&mut self) {
        self.choose.emit(2);
    }
}
