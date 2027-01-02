use crate::standard::UiIcon;
use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct LgStepper {
    label: Prop<&'static str>,
    value: Prop<i32>,
    min_val: Prop<i32>,
    max_val: Prop<i32>,
    step: Emit<i32>,
}

impl LgStepper {
    fn on_dec(&mut self) {
        if *self.value > *self.min_val {
            self.step.emit(-1);
        }
    }

    fn on_inc(&mut self) {
        if *self.value < *self.max_val {
            self.step.emit(1);
        }
    }
}
