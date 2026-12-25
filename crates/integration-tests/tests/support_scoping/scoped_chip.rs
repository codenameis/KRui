use ui::{Prop, Widget};

#[derive(Widget)]
pub struct ScopedChip {
    id: Prop<u64>,
    label: Prop<String>,
}
