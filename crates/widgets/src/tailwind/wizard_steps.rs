use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwWizardSteps {
    #[ui(two_way = "select_step")]
    step: Prop<u8>,
    select_step: Emit<u8>,
}

impl TwWizardSteps {
    fn s1(&mut self) {
        self.select_step.emit(0);
    }

    fn s2(&mut self) {
        self.select_step.emit(1);
    }

    fn s3(&mut self) {
        self.select_step.emit(2);
    }

    fn s4(&mut self) {
        self.select_step.emit(3);
    }
}
