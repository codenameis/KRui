use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgColorWell {
    selected: Prop<&'static str>,
    pick: Emit<&'static str>,
}

impl LgColorWell {
    fn pick_ocean(&mut self) {
        self.pick.emit("ocean");
    }

    fn pick_violet(&mut self) {
        self.pick.emit("violet");
    }

    fn pick_mint(&mut self) {
        self.pick.emit("mint");
    }

    fn pick_coral(&mut self) {
        self.pick.emit("coral");
    }

    fn pick_amber(&mut self) {
        self.pick.emit("amber");
    }

    fn pick_frost(&mut self) {
        self.pick.emit("frost");
    }
}
