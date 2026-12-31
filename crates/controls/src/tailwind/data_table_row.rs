use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwDataTableRow {
    row_id: Prop<u64>,
    name: Prop<String>,
    role: Prop<String>,
    status: Prop<String>,
    latency: Prop<String>,
    inspect: Emit<u64>,
}

impl TwDataTableRow {
    fn on_inspect(&mut self) {
        self.inspect.emit(*self.row_id);
    }
}
