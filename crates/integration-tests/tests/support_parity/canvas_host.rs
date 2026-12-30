use krui_charts::ChartCanvasWidget;
use krui_ui_types::{CanvasDraw, CanvasRedrawMode};
use std::cell::RefCell;
use ui::View;

thread_local! {
    static NEXT_SPEC: RefCell<Option<(CanvasDraw, CanvasRedrawMode)>> = const { RefCell::new(None) };
}

pub fn set_next_canvas_spec(draw: CanvasDraw, mode: CanvasRedrawMode) {
    NEXT_SPEC.with(|slot| *slot.borrow_mut() = Some((draw, mode)));
}

#[derive(View)]
pub struct CanvasHost {
    pub draw: CanvasDraw,
    pub redraw_mode: CanvasRedrawMode,
    pub armed: bool,
}

impl CanvasHost {
    fn on_arm(&mut self) {
        if let Some((draw, mode)) = NEXT_SPEC.with(|slot| slot.borrow_mut().take()) {
            self.draw = draw;
            self.redraw_mode = mode;
            self.armed = true;
        }
    }
}
