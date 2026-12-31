use super::leaf_view::LeafView;
use ui::{Emit, Prop, View};

#[derive(View)]
pub struct MidView {
    prefix: Prop<String>,
    forwarded: Emit<String>,
}

impl MidView {
    fn on_leaf_done(&mut self, value: String) {
        let joined = format!("{}{value}", *self.prefix);
        self.forwarded.emit(joined);
    }
}
