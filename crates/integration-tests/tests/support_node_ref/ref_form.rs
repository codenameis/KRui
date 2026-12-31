use ui::{NodeRef, View};

#[derive(View)]
pub struct RefForm {
    email_text: String,
    show_target: bool,
    panel_open: bool,
    panel_text: String,
    email: NodeRef,
    target: NodeRef,
    panel_input: NodeRef,
    fixed_box: krui::NodeRef,
}

impl RefForm {
    fn seed_email(&mut self) {
        self.email_text = "hello@krui.dev".to_string();
        self.panel_text = "ready-panel".to_string();
    }

    fn focus_and_select_email(&mut self) {
        self.email.focus();
        self.email.select_all();
    }

    fn select_email_only(&mut self) {
        self.email.select_all();
    }

    fn focus_hidden_target(&mut self) {
        self.target.focus();
    }

    fn reveal_only(&mut self) {
        self.show_target = true;
    }

    fn reveal_and_focus_target(&mut self) {
        self.show_target = true;
        self.target.focus();
        self.target.scroll_into_view();
    }

    fn open_and_focus_panel(&mut self) {
        self.panel_open = true;
        self.panel_input.focus();
        self.panel_input.select_all();
    }

    fn touch_hidden_panel(&mut self) {
        self.panel_input.focus();
        self.panel_input.select_all();
    }

    fn scroll_fixed_box(&mut self) {
        self.fixed_box.scroll_into_view();
    }
}
