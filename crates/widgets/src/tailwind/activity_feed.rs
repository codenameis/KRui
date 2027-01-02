use ui::{Prop, Widget};

#[derive(Widget)]
pub struct TwActivityFeed {
    latest_event: Prop<String>,
}
