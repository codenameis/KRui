use ui::{NodeRef, Prop, Widget};

#[derive(Widget)]
pub struct UiRichCallout {
    endpoint: Prop<&'static str>,
    token_sample: Prop<&'static str>,
    ellipsis_single: Prop<&'static str>,
    ellipsis_multi: Prop<&'static str>,
    callout_text: Prop<&'static str>,
    token_ref: NodeRef,
}

impl UiRichCallout {
    fn on_select_token(&mut self) {
        self.token_ref.focus();
        self.token_ref.select_all();
    }
}
