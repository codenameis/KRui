#[path = "hot_patch_slice/state.rs"]
mod state;

use krui::{component, include_krui, krui, Callback, Element};
pub(super) use state::{DummyOrderService, OrderRow, OrderStatus, SliceState};

#[component]
#[derive(Clone)]
pub struct HotPatchToggle {
    #[prop(default = String::new())]
    pub class: String,
    #[prop]
    pub on_user_toggle: Callback<bool>,
}

impl HotPatchToggle {
    fn render(&self) -> Element {
        let class_name = self.class.clone();
        let on_toggle = self.on_user_toggle;
        krui! {
            <button class="toggle-btn {class_name}" onclick={move || on_toggle.emit(true)}>Toggle</button>
        }
    }
}

pub(super) fn mount_slice_with_state(state: SliceState) -> Element {
    include_krui!("tests/fixtures/hot_patch_slice/view.krui")
}
