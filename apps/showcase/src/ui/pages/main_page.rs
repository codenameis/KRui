use crate::ui::pages::common_page::CommonPage;
use crate::ui::pages::liquid_glass_page::LiquidGlassPage;
use crate::ui::pages::material3_page::Material3Page;
use crate::ui::pages::tailwind_page::TailwindPage;
use ui::View;

#[derive(View)]
pub struct MainPage {
    active_page: u8,
    dark_mode: bool,
}

impl MainPage {
    fn go_common(&mut self) {
        self.active_page = 0;
    }

    fn go_material3(&mut self) {
        self.active_page = 1;
    }

    fn go_tailwind(&mut self) {
        self.active_page = 2;
    }

    fn go_liquid_glass(&mut self) {
        self.active_page = 3;
    }

    fn toggle_dark_mode(&mut self) {
        self.dark_mode = !self.dark_mode;
    }
}
