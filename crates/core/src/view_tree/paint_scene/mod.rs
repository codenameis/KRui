//! `PaintScene` assembly, box/text/canvas emission, top-layer overlays, and W3C Stacking Context ordering.

pub(crate) mod damage_hash;
pub mod damage_tracker;
pub(crate) mod dirty_tracker;
pub(crate) mod incremental_state;
pub mod paint;
pub(crate) mod paint_3d;
pub(crate) mod paint_3d_hit;
pub(crate) mod paint_box_layers;
pub(crate) mod paint_canvas;
pub(crate) mod paint_canvas_rich;
pub(crate) mod paint_controls;
pub(crate) mod paint_text;
pub(crate) mod paint_text_decorations;
pub(crate) mod retained_cache;
pub(crate) mod scroll_shift_guard;
pub(crate) mod select_popup_paint;
pub(crate) mod slot_patch;
pub(crate) mod stacking;
pub(crate) mod sticky_pos;
pub(crate) mod tooltip_paint;
