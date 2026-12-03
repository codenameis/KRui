//! 3D 게임 엔진 · CAD 에디터용 순수 Rust 헤드리스 위젯 컨트롤러 팩.

pub mod color_picker;
pub mod context_menu;
pub mod drag_float;
pub mod gizmo;
pub mod history;
pub mod split_pane;
pub mod tree_view;
pub mod vec3;

pub use color_picker::ColorPickerController;
pub use context_menu::{ContextMenuController, ContextMenuItem};
pub use drag_float::DragFloatController;
pub use gizmo::{CameraBasis3D, GizmoAxis, GizmoController, GizmoMode, GizmoPalette};
pub use history::{UndoEntry, UndoHistory};
pub use split_pane::{DockLayoutController, DockPane, SplitAxis, SplitPaneController};
pub use tree_view::{DropPlacement, TreeNodeData, TreeViewController, VisibleTreeRow};
pub use vec3::Vec3Controller;

/// 구 `krui_ui::widgets::editor::inspector::*` 경로용 하위 호환 파사드.
#[deprecated(note = "use `krui_ui::editor::*` instead")]
pub mod inspector {
    pub use super::{
        ColorPickerController, ContextMenuController, ContextMenuItem, DragFloatController,
        Vec3Controller,
    };
}
