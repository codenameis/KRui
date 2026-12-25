use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct ItemChip {
    id: Prop<u64>,
    title: Prop<String>,
    select: Emit<u64>,

    click_count: u32,
}

impl ItemChip {
    fn on_click(&mut self) {
        self.click_count += 1;
        self.select.emit(*self.id);
    }
}
