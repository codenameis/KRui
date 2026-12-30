use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct ParityListRow {
    id: Prop<u64>,
    label: Prop<String>,
    remove: Emit<u64>,
    blurred: Emit<u64>,
}

impl ParityListRow {
    fn on_delete(&mut self) {
        self.remove.emit(*self.id);
    }

    fn on_row_blur(&mut self) {
        self.blurred.emit(*self.id);
    }
}
