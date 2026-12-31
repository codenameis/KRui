use crate::ShowcaseRuntimeFlags;
#[cfg(feature = "charts")]
use crate::chart_bridge;
use crate::ui::pages::charts_page::ChartsPage;
use crate::ui::pages::common_page::CommonPage;
use crate::ui::pages::liquid_glass_page::LiquidGlassPage;
use crate::ui::pages::material3_page::Material3Page;
use crate::ui::pages::tailwind_page::TailwindPage;
use crate::ui::pages::viewer3d_page::Viewer3dPage;
use ui::{Use, View};

#[derive(Clone, Copy, Debug)]
struct HasChartsFlag {
    enabled: bool,
}

impl Default for HasChartsFlag {
    fn default() -> Self {
        Self {
            enabled: cfg!(feature = "charts"),
        }
    }
}

#[derive(View)]
pub struct MainPage {
    runtime: Use<ShowcaseRuntimeFlags>,
    has_charts: HasChartsFlag,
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

    fn go_charts(&mut self) {
        self.active_page = 4;
    }

    fn go_viewer3d(&mut self) {
        self.active_page = 5;
    }

    fn toggle_dark_mode(&mut self) {
        self.dark_mode = !self.dark_mode;
        self.runtime.set_dark_mode(self.dark_mode);
        #[cfg(feature = "charts")]
        {
            let scheme = if self.dark_mode {
                krui::ColorScheme::Dark
            } else {
                krui::ColorScheme::Light
            };
            chart_bridge::sync_showcase_theme(self.runtime.active_theme(), scheme);
        }
    }
}
