use ui::View;

#[derive(View)]
pub struct ParityEventsView {
    pub log_text: String,
    pub once_disabled: bool,
    pub text_val: String,
    pub reject_val: String,
    pub check_val: bool,
    pub range_val: String,
}

impl ParityEventsView {
    fn push(&mut self, entry: impl AsRef<str>) {
        if !self.log_text.is_empty() {
            self.log_text.push(',');
        }
        self.log_text.push_str(entry.as_ref());
    }

    fn on_root_key(&mut self, key: String) {
        self.push(format!("root-key:{key}"));
    }

    fn on_child_key(&mut self, key: String) {
        self.push(format!("child-key:{key}"));
    }

    fn on_div_focus(&mut self) {
        self.push("div-focus");
    }

    fn on_div_blur(&mut self) {
        self.push("div-blur");
    }

    fn on_neg_focus(&mut self) {
        self.push("neg-focus");
    }

    fn on_parent_click(&mut self) {
        self.push("parent-click");
    }

    fn on_child_click(&mut self) {
        self.push("child-click");
    }

    fn on_stop_parent_click(&mut self) {
        self.push("stop-parent-click");
    }

    fn on_stop_click(&mut self) {
        self.push("stop-click");
    }

    fn on_once_click(&mut self) {
        self.push("once-click");
        self.once_disabled = true;
    }

    fn on_form_submit(&mut self) {
        self.push("submit");
    }

    fn on_form_reset(&mut self) {
        self.push("reset");
    }

    fn on_text_input(&mut self, val: String) {
        self.push(format!("text-input:{val}"));
        self.text_val = val;
    }

    fn on_text_change(&mut self, val: String) {
        self.push(format!("text-change:{val}"));
    }

    fn on_reject_input(&mut self, val: String) {
        self.push(format!("reject-input:{val}"));
        self.reject_val = "FIXED".to_string();
    }

    fn on_check_input(&mut self, val: String) {
        self.push(format!("check-input:{val}"));
        self.check_val = val == "true";
    }

    fn on_check_change(&mut self, val: String) {
        self.push(format!("check-change:{val}"));
    }

    fn on_range_input(&mut self, val: String) {
        self.push(format!("range-input:{val}"));
        self.range_val = val;
    }

    fn on_range_change(&mut self, val: String) {
        self.push(format!("range-change:{val}"));
    }
}
