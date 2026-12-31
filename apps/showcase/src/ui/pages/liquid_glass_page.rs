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

#[derive(Clone, Debug)]
struct LiquidGlassState {
    slider_value: u32,
    slider_str: String,
    slider_pct_css: String,
    search_query: String,
    stepper_value: i32,
    rating_score: u8,
    gauge_value: u32,
    gauge_pct_css: String,
    gauge_deg_css: String,
    otp_d1: String,
    otp_d2: String,
    otp_d3: String,
    otp_d4: String,
    otp_d5: String,
    otp_d6: String,
    otp_status: String,
    selected_tint: &'static str,
    tree_selected: u8,
    dot_page: u8,
}

impl Default for LiquidGlassState {
    fn default() -> Self {
        Self {
            slider_value: 68,
            slider_str: "68".to_string(),
            slider_pct_css: "68%".to_string(),
            search_query: String::new(),
            stepper_value: 6,
            rating_score: 4,
            gauge_value: 72,
            gauge_pct_css: "72%".to_string(),
            gauge_deg_css: "259deg".to_string(),
            otp_d1: String::new(),
            otp_d2: String::new(),
            otp_d3: String::new(),
            otp_d4: String::new(),
            otp_d5: String::new(),
            otp_d6: String::new(),
            otp_status: "Ready".to_string(),
            selected_tint: "ocean",
            tree_selected: 1,
            dot_page: 1,
        }
    }
}

#[derive(View)]
pub struct LiquidGlassPage {
    theme_sheet: StylesheetSlot<LiquidGlassTheme>,
    state: LiquidGlassState,
    disclosure: LgDisclosureFlags,
    overlays: LgOverlayFlags,
}

impl LiquidGlassPage {
    fn on_slider_change(&mut self, raw: String) {
        if let Ok(parsed) = raw.trim().parse::<f32>() {
            let clamped = parsed.round().clamp(0.0, 100.0) as u32;
            self.state.slider_value = clamped;
            self.state.slider_str = clamped.to_string();
            self.state.slider_pct_css = format!("{clamped}%");
        }
    }

    fn on_search_change(&mut self, next: String) {
        self.state.search_query = next;
    }

    fn on_search_clear(&mut self) {
        self.state.search_query.clear();
    }

    fn on_stepper(&mut self, delta: i32) {
        self.state.stepper_value = (self.state.stepper_value + delta).clamp(0, 12);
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

    fn on_rating(&mut self, score: u8) {
        self.state.rating_score = score;
    }

    fn on_gauge_adjust(&mut self, delta: i32) {
        let next = (self.state.gauge_value as i32 + delta).clamp(0, 100) as u32;
        self.state.gauge_value = next;
        self.state.gauge_pct_css = format!("{next}%");
        self.state.gauge_deg_css = format!("{}deg", (next * 360) / 100);
    }

    fn on_otp_demo(&mut self) {
        self.state.otp_d1 = "4".into();
        self.state.otp_d2 = "8".into();
        self.state.otp_d3 = "1".into();
        self.state.otp_d4 = "5".into();
        self.state.otp_d5 = "1".into();
        self.state.otp_d6 = "6".into();
        self.state.otp_status = "Verified".into();
    }

    fn on_otp_clear(&mut self) {
        self.state.otp_d1.clear();
        self.state.otp_d2.clear();
        self.state.otp_d3.clear();
        self.state.otp_d4.clear();
        self.state.otp_d5.clear();
        self.state.otp_d6.clear();
        self.state.otp_status = "Empty".into();
    }

    fn on_pick_tint(&mut self, tint: &'static str) {
        self.state.selected_tint = tint;
    }

    fn on_tree_toggle(&mut self) {
        self.disclosure.tree_expanded = !self.disclosure.tree_expanded;
    }

    fn on_tree_select(&mut self, idx: u8) {
        self.state.tree_selected = idx;
    }

    fn on_page_dot(&mut self, idx: u8) {
        self.state.dot_page = idx;
    }
}
