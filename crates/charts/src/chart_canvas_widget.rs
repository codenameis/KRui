//! Reusable declarative `.htmlx` wrapper for a 2D `<canvas>` chart surface (`I5`).

use krui_ui_types::{CanvasDraw, CanvasRedrawMode};
use ui::{Prop, Widget};

/// Thin `.htmlx` widget binding a [`CanvasDraw`] closure and [`CanvasRedrawMode`] to `<canvas>`.
#[derive(Widget)]
pub struct ChartCanvasWidget {
    draw: Prop<CanvasDraw>,
    redraw_mode: Prop<CanvasRedrawMode>,
}
