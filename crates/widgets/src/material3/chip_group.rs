use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct M3ChipGroup {
    filter_mask: Prop<u8>,
    has_input_chip: Prop<bool>,
    trigger_assist: Emit<&'static str>,
    toggle_filter: Emit<u8>,
    toggle_input_chip: Emit<()>,
}

impl M3ChipGroup {
    fn on_assist(&mut self) {
        self.trigger_assist.emit("Add to calendar");
    }

    fn on_suggest(&mut self) {
        self.trigger_assist.emit("Expressive preset");
    }

    fn on_filter_0(&mut self) {
        self.toggle_filter.emit(1);
    }

    fn on_filter_1(&mut self) {
        self.toggle_filter.emit(2);
    }

    fn on_input_chip(&mut self) {
        self.toggle_input_chip.emit(());
    }
}
