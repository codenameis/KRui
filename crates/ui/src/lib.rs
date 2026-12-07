//! # `krui-ui`
//!
//! Official KRui UI kit: pure-Rust headless widget controllers, 47 M3/Tailwind starter `.krui`
//! components (`pkg://krui-ui/kit.krui`), and pure CSS themes (`pkg://krui-ui/themes/*.css`).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod editor;
pub mod widgets;

pub use krui_charts as charts;
pub use krui_charts::{
    Chart3dController, ChartColorPack, ChartController, ChartTheme, PivotChartController,
};
pub use widgets::{
    days_in_month, is_leap_year, weekday_sun0, CalendarDayCell, CameraBasis3D, CarouselControl,
    Chart2dControl, Chart3dControl, ChartLiveTickBatch, ColorPickerController,
    ContextMenuController, ContextMenuItem, DatePickerControl, DockLayoutController, DockPane,
    DragFloatController, DropPlacement, GizmoAxis, GizmoController, GizmoMode, GizmoPalette,
    KeyboardLayer, PivotChartControl, PivotSummarySnapshot, SnackbarControl, SplitAxis,
    SplitPaneController, TimePickerControl, TreeNodeData, TreeViewController, UndoEntry,
    UndoHistory, Vec3Controller, VirtualKeyKind, VirtualKeyboardControl, VisibleTreeRow,
};
