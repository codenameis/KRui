//! Track 1 state holder for Tab 4 (`3D Surface · Bar · Scatter`) on the `Chart` page.

use super::charts_live_and_3d::build_3d_demo_model;
use super::enums::{
    Camera3dOptionRow, Chart3dCameraPreset, Chart3dColormapKind, Chart3dModeKind,
    Colormap3dOptionRow,
};
use krui::charts::*;
use krui::*;

fn build_colormap_options() -> Vec<Colormap3dOptionRow> {
    [
        ("SciChart", Chart3dColormapKind::SciChart),
        ("Plasma", Chart3dColormapKind::Plasma),
        ("Viridis", Chart3dColormapKind::Viridis),
        ("Ocean", Chart3dColormapKind::Ocean),
        ("Thermal", Chart3dColormapKind::Thermal),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| Colormap3dOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_camera_options() -> Vec<Camera3dOptionRow> {
    [
        ("Iso", Chart3dCameraPreset::Iso),
        ("Top", Chart3dCameraPreset::Top),
        ("Side", Chart3dCameraPreset::Side),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| Camera3dOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

/// 3D Surface, 3D Bars, and 3D Scatter chart studio tab state holder.
#[state_holder]
#[derive(Clone)]
pub struct Chart3dTabState {
    pub controller: Chart3dController,
    pub kind: Signal<Chart3dModeKind>,
    pub colormap: Signal<Chart3dColormapKind>,
    pub wireframe: Signal<bool>,
    pub contours: Signal<bool>,
    pub floor_map: Signal<bool>,
    pub auto_orbit: Signal<bool>,
    pub live_wave: Signal<bool>,
    pub colormap_options: Signal<Vec<Colormap3dOptionRow>>,
    pub camera_options: Signal<Vec<Camera3dOptionRow>>,
}

impl Chart3dTabState {
    /// Wraps an initialized [`Chart3dController`].
    #[must_use]
    pub fn from_controller(controller: Chart3dController) -> Self {
        Self {
            controller,
            kind: Signal::new(Chart3dModeKind::Surface),
            colormap: Signal::new(Chart3dColormapKind::SciChart),
            wireframe: Signal::new(false),
            contours: Signal::new(true),
            floor_map: Signal::new(true),
            auto_orbit: Signal::new(false),
            live_wave: Signal::new(false),
            colormap_options: Signal::new(build_colormap_options()),
            camera_options: Signal::new(build_camera_options()),
        }
    }

    /// Synchronizes active showcase color pack on the 3D chart theme.
    pub fn sync_color_pack(&self, pack: ChartColorPack) {
        let next = self.controller.theme.get_untracked().with_color_pack(pack);
        self.controller.apply_chart_theme(next);
    }

    fn rebuild_model(&self) {
        let kind = match self.kind.get_untracked() {
            Chart3dModeKind::Surface => Chart3dKind::Surface,
            Chart3dModeKind::Bars => Chart3dKind::Bar3d,
            Chart3dModeKind::Scatter => Chart3dKind::Scatter3d,
        };
        let cmap = ColorMap3d::from_code(self.colormap.get_untracked() as u8 as i32);
        let vis = |b: bool| {
            if b {
                VisibilityMode::Visible
            } else {
                VisibilityMode::Hidden
            }
        };
        let (sp, ds) = build_3d_demo_model(
            kind,
            cmap,
            vis(self.wireframe.get_untracked()),
            vis(self.contours.get_untracked()),
            vis(self.floor_map.get_untracked()),
        );
        self.controller.set_model(sp, ds);
    }
}

#[state_holder]
impl Chart3dTabState {
    /// Switches 3D chart kind (`Surface` | `Bars` | `Scatter`).
    pub fn set_kind(&self, kind: Chart3dModeKind) {
        self.kind.set(kind);
        self.rebuild_model();
    }

    /// Switches 3D scalar colormap palette.
    pub fn set_colormap(&self, cmap: Chart3dColormapKind) {
        self.colormap.set(cmap);
        self.controller
            .set_color_map(ColorMap3d::from_code(cmap as u8 as i32));
    }

    /// Snaps 3D camera to preset (`Iso` | `Top` | `Side`).
    pub fn set_camera(&self, preset: Chart3dCameraPreset) {
        let target = match preset {
            Chart3dCameraPreset::Iso => CameraPreset3d::Isometric,
            Chart3dCameraPreset::Top => CameraPreset3d::TopDown,
            Chart3dCameraPreset::Side => CameraPreset3d::FrontSide,
        };
        self.controller.set_camera_preset(target);
    }

    /// Toggles 3D wireframe mesh/edge overlay.
    pub fn toggle_wireframe(&self) {
        self.wireframe.update(|v| *v = !*v);
        self.controller.toggle_wireframe();
    }

    /// Toggles anti-aliased iso-contour lines on 3D surfaces.
    pub fn toggle_contours(&self) {
        self.contours.update(|v| *v = !*v);
        self.controller.toggle_contours();
    }

    /// Toggles floor heightmap and contour projection.
    pub fn toggle_floor_map(&self) {
        self.floor_map.update(|v| *v = !*v);
        self.controller.toggle_floor_projection();
    }

    /// Toggles continuous 3D turntable auto-orbit.
    pub fn toggle_orbit(&self) {
        self.controller.toggle_auto_orbit();
        self.auto_orbit
            .set(self.controller.auto_orbit.get_untracked());
    }

    /// Toggles real-time 3D wave streaming animation.
    pub fn toggle_live_wave(&self) {
        self.controller.toggle_live_wave();
        self.live_wave
            .set(self.controller.live_wave.get_untracked());
    }
}
