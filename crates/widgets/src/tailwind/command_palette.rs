use crate::tailwind::command_item::TwCommandItem;
use krui_ui_types::KeyEvent;
use ui::{Emit, NodeRef, Prop, Widget};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandEntry {
    pub id: u64,
    pub label: String,
    pub shortcut: &'static str,
}

#[derive(Widget)]
pub struct TwCommandPalette {
    open: Prop<bool>,
    query: Prop<String>,
    commands: Prop<Vec<CommandEntry>>,
    last_command: Prop<String>,
    search_input: NodeRef,
    toggle: Emit<()>,
    query_change: Emit<String>,
    run_command: Emit<String>,
}

impl TwCommandPalette {
    fn on_toggle(&mut self) {
        self.toggle.emit(());
        if !*self.open {
            self.search_input.focus();
        }
    }

    fn on_close(&mut self) {
        if *self.open {
            self.toggle.emit(());
        }
    }

    fn on_noop(&mut self) {}

    fn on_query_input(&mut self, next: String) {
        self.query_change.emit(next);
    }

    fn on_keydown(&mut self, ev: KeyEvent) {
        if ev.key == "Escape" && *self.open {
            self.toggle.emit(());
        } else if ev.mods.is_shortcut_ctrl() && ev.key.eq_ignore_ascii_case("k") {
            self.toggle.emit(());
            self.search_input.focus();
        }
    }

    fn on_select_item(&mut self, label: String) {
        self.run_command.emit(label);
    }
}
