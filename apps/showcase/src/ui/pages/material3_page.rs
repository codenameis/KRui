use krui::controls::material3::{
    M3Carousel, M3ChipGroup, M3FabMenu, M3MorphLoader, M3NavRail, M3Snackbar, M3SplitButton,
    M3Toolbar,
};
use krui::controls::themes::Material3Theme;
use ui::{StylesheetSlot, View};

#[derive(Clone, Debug, Default)]
struct M3MenuFlags {
    split_open: bool,
    fab_open: bool,
}

#[derive(Clone, Debug)]
struct M3UiFlags {
    has_input_chip: bool,
    snackbar_open: bool,
}

impl Default for M3UiFlags {
    fn default() -> Self {
        Self {
            has_input_chip: true,
            snackbar_open: false,
        }
    }
}

#[derive(Clone, Debug)]
struct M3CopyState {
    status_message: String,
    snackbar_message: String,
    active_tool: u8,
    filter_mask: u8,
    rail_idx: u8,
    carousel_idx: u8,
}

impl Default for M3CopyState {
    fn default() -> Self {
        Self {
            status_message: "Material 3 Expressive ready".to_string(),
            snackbar_message: String::new(),
            active_tool: 1,
            filter_mask: 1,
            rail_idx: 0,
            carousel_idx: 0,
        }
    }
}

#[derive(View)]
pub struct Material3Page {
    theme_sheet: StylesheetSlot<Material3Theme>,
    menus: M3MenuFlags,
    ui_flags: M3UiFlags,
    copy: M3CopyState,
    loader_paused: bool,
}

impl Material3Page {
    fn on_split_primary(&mut self) {
        self.copy.status_message = "Split Button primary action executed".to_string();
        self.menus.split_open = false;
    }

    fn on_split_toggle(&mut self) {
        self.menus.split_open = !self.menus.split_open;
    }

    fn on_split_option(&mut self, opt: &'static str) {
        self.copy.status_message = format!("Split Button menu: {opt}");
        self.menus.split_open = false;
    }

    fn on_fab_toggle(&mut self) {
        self.menus.fab_open = !self.menus.fab_open;
    }

    fn on_fab_trigger(&mut self, action: &'static str) {
        self.copy.status_message = format!("FAB action: {action}");
        self.menus.fab_open = false;
    }

    fn on_tool(&mut self, idx: u8) {
        self.copy.active_tool = idx;
        self.copy.status_message = format!("Toolbar active tool #{idx}");
    }

    fn on_chip_assist(&mut self, label: &'static str) {
        self.copy.status_message = format!("Chip action: {label}");
    }

    fn on_chip_filter(&mut self, bit: u8) {
        self.copy.filter_mask ^= bit;
        self.copy.status_message = format!("Filter chip mask: {}", self.copy.filter_mask);
    }

    fn on_chip_input_toggle(&mut self) {
        self.ui_flags.has_input_chip = !self.ui_flags.has_input_chip;
        self.copy.status_message = if self.ui_flags.has_input_chip {
            "Input chip restored".to_string()
        } else {
            "Input chip dismissed".to_string()
        };
    }

    fn show_snackbar(&mut self) {
        self.ui_flags.snackbar_open = true;
        self.copy.snackbar_message = "Expressive token preset saved".to_string();
    }

    fn on_snackbar_action(&mut self) {
        self.ui_flags.snackbar_open = false;
        self.copy.status_message = "Snackbar Undo triggered".to_string();
    }

    fn on_snackbar_dismiss(&mut self) {
        self.ui_flags.snackbar_open = false;
    }

    fn toggle_loader(&mut self) {
        self.loader_paused = !self.loader_paused;
    }

    fn on_rail(&mut self, idx: u8) {
        self.copy.rail_idx = idx;
        self.copy.status_message = format!("Navigation Rail item #{idx}");
    }

    fn carousel_prev(&mut self) {
        self.copy.carousel_idx = (self.copy.carousel_idx + 2) % 3;
    }

    fn carousel_next(&mut self) {
        self.copy.carousel_idx = (self.copy.carousel_idx + 1) % 3;
    }
}
