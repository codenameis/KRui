use ui::View;

#[derive(View)]
pub struct ControlsForm {
    pin: String,
    agreed: bool,
    level: String,
    focus_count: u32,
    blur_count: u32,
}

impl ControlsForm {
    fn on_focus(&mut self) {
        self.focus_count += 1;
    }

    fn on_blur(&mut self) {
        self.blur_count += 1;
    }
}
