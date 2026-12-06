//! # `krui-ui`
//!
//! Official KRui UI kit: pure-Rust headless widget controllers, 47 M3/Tailwind starter `.krui`
//! components (`pkg://krui-ui/kit.krui`), and pure CSS themes (`pkg://krui-ui/themes/*.css`).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

#[doc(hidden)]
pub mod __krui_shim {
    pub use krui_signals::{Callback, Computed, Signal};
    pub use krui_ui_types::*;

    #[doc(hidden)]
    pub mod __private {
        pub use krui_ui_types as ui_types;
    }
}

pub mod editor;
pub mod widgets;

pub use krui_charts as charts;
pub use krui_charts::{ChartColorPack, ChartController, ChartTheme, PivotChartController};
pub use widgets::{
    days_in_month, is_leap_year, weekday_sun0, CalendarDayCell, CameraBasis3D, CarouselController,
    ColorPickerController, ContextMenuController, ContextMenuItem, DatePickerController,
    DockLayoutController, DockPane, DragFloatController, DropPlacement, GizmoAxis, GizmoController,
    GizmoMode, GizmoPalette, KeyboardLayer, SnackbarController, SplitAxis, SplitPaneController,
    TimePickerController, TreeNodeData, TreeViewController, UndoEntry, UndoHistory, Vec3Controller,
    VirtualKeyKind, VirtualKeyboardController, VisibleTreeRow,
};
