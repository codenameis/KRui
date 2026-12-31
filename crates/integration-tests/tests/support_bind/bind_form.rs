use ui::View;

#[derive(View)]
pub struct BindForm {
    name: String,
    notes: String,
    accepted: bool,
}

impl BindForm {
    fn reset_all(&mut self) {
        self.name.clear();
        self.notes.clear();
        self.accepted = false;
    }
}
