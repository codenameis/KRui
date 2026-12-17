//! Slim `#[state_holder]` for Tab 4 (`3D Surface · Bar · Scatter`) model and camera options.

use crate::services::{
    Chart3dCameraPreset, Chart3dColormapKind, Chart3dModeKind, ShowcaseChartDataService,
};
use krui::charts::CameraPreset3d;
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct Charts3dState {
    pub kind: Signal<Chart3dModeKind>,
    pub colormap: Signal<Chart3dColormapKind>,
    pub wireframe: Signal<bool>,
    pub contours: Signal<bool>,
    pub floor_map: Signal<bool>,
    pub camera_snap: Signal<(u64, CameraPreset3d)>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl Charts3dState {
    /// Creates [`Charts3dState`] wired to [`ShowcaseChartDataService`].
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        Self {
            kind: Signal::new(Chart3dModeKind::Surface),
            colormap: Signal::new(Chart3dColormapKind::SciChart),
            wireframe: Signal::new(false),
            contours: Signal::new(true),
            floor_map: Signal::new(true),
            camera_snap: Signal::new((0, CameraPreset3d::Isometric)),
            service,
        }
    }

    /// Switches active 3D chart geometry kind (`Surface` | `Bars` | `Scatter`).
    pub fn set_kind(&self, kind: Chart3dModeKind) {
        self.kind.set(kind);
        let _ = &self.service;
    }

    /// Switches scalar height/intensity colormap palette.
    pub fn set_colormap(&self, cmap: Chart3dColormapKind) {
        self.colormap.set(cmap);
    }

    /// Toggles 3D wireframe overlay.
    pub fn toggle_wireframe(&self) {
        self.wireframe.update(|v| *v = !*v);
    }

    /// Toggles surface height contour isolines.
    pub fn toggle_contours(&self) {
        self.contours.update(|v| *v = !*v);
    }

    /// Toggles surface floor projection colormap slice.
    pub fn toggle_floor_map(&self) {
        self.floor_map.update(|v| *v = !*v);
    }

    /// Snaps the 3D chart orbit camera to [`Chart3dCameraPreset`].
    pub fn set_camera(&self, cam: Chart3dCameraPreset) {
        let preset = match cam {
            Chart3dCameraPreset::Iso => CameraPreset3d::Isometric,
            Chart3dCameraPreset::Top => CameraPreset3d::TopDown,
            Chart3dCameraPreset::Side => CameraPreset3d::FrontSide,
        };
        self.camera_snap.update(|(seq, p)| {
            *seq += 1;
            *p = preset;
        });
    }
}
