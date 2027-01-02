use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3Toolbar {
    #[ui(default = "floating")]
    mode: Prop<&'static str>,
    #[ui(two_way = "select")]
    active_tool: Prop<u8>,
    select: Emit<u8>,
}

impl M3Toolbar {
    fn pick_0(&mut self) {
        self.select.emit(0);
    }

    fn pick_1(&mut self) {
        self.select.emit(1);
    }

    fn pick_2(&mut self) {
        self.select.emit(2);
    }

    fn pick_3(&mut self) {
        self.select.emit(3);
    }
}
