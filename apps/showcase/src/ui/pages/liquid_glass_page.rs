use krui::controls::liquid_glass::{
    LgColorWell, LgDigitEntry, LgDisclosure, LgGauge, LgOutlineTree, LgPageControl, LgPopover,
    LgRating, LgSearchField, LgSlider, LgStepper,
};
use krui::controls::themes::LiquidGlassTheme;
use ui::{StylesheetSlot, View};

#[derive(Clone, Debug)]
struct LgDisclosureFlags {
    disclosure_open: bool,
    tree_expanded: bool,
}

impl Default for LgDisclosureFlags {
    fn default() -> Self {
        Self {
            disclosure_open: true,
            tree_expanded: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct LgOverlayFlags {
    popover_open: bool,
    tooltip_visible: bool,
}

#[derive(View)]
pub struct LiquidGlassPage {
    theme_sheet: StylesheetSlot<LiquidGlassTheme>,
    disclosure: LgDisclosureFlags,
    overlays: LgOverlayFlags,
    #[ui(default = 68)]
    slider_value: u32,
    search_query: String,
    #[ui(default = 6)]
    stepper_value: i32,
    #[ui(default = 4)]
    rating_score: u8,
    #[ui(default = 72)]
    gauge_value: u32,
    otp_d1: String,
    otp_d2: String,
    otp_d3: String,
    otp_d4: String,
    otp_d5: String,
    otp_d6: String,
    #[ui(default = "Ready")]
    otp_status: String,
    #[ui(default = "ocean")]
    selected_tint: &'static str,
    #[ui(default = 1)]
    tree_selected: u8,
    #[ui(default = 1)]
    dot_page: u8,
}

impl LiquidGlassPage {
    fn on_search_clear(&mut self) {
        self.search_query.clear();
    }

    fn on_stepper(&mut self, delta: i32) {
        self.stepper_value = (self.stepper_value + delta).clamp(0, 12);
    }

    fn on_toggle_disclosure(&mut self) {
        self.disclosure.disclosure_open = !self.disclosure.disclosure_open;
    }

    fn on_toggle_popover(&mut self) {
        self.overlays.popover_open = !self.overlays.popover_open;
    }

    fn on_toggle_tooltip(&mut self) {
        self.overlays.tooltip_visible = !self.overlays.tooltip_visible;
    }

    fn on_gauge_adjust(&mut self, delta: i32) {
        let next = (self.gauge_value as i32 + delta).clamp(0, 100) as u32;
        self.gauge_value = next;
    }

    fn on_otp_demo(&mut self) {
        self.otp_d1 = "4".into();
        self.otp_d2 = "8".into();
        self.otp_d3 = "1".into();
        self.otp_d4 = "5".into();
        self.otp_d5 = "1".into();
        self.otp_d6 = "6".into();
        self.otp_status = "Verified".into();
    }

    fn on_otp_clear(&mut self) {
        self.otp_d1.clear();
        self.otp_d2.clear();
        self.otp_d3.clear();
        self.otp_d4.clear();
        self.otp_d5.clear();
        self.otp_d6.clear();
        self.otp_status = "Empty".into();
    }

    fn on_pick_tint(&mut self, tint: &'static str) {
        self.selected_tint = tint;
    }

    fn on_tree_toggle(&mut self) {
        self.disclosure.tree_expanded = !self.disclosure.tree_expanded;
    }
}
