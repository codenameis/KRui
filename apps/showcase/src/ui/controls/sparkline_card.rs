use krui::{CanvasContext2D, CanvasDraw, CanvasRedrawMode, Color, RedrawToken, Size};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use ui::{Prop, Widget};

#[derive(Clone, Debug, PartialEq)]
struct SparklineState {
    token: RedrawToken,
    samples: Rc<RefCell<VecDeque<f32>>>,
    draw: CanvasDraw,
    redraw_mode: CanvasRedrawMode,
    sample_count: u64,
}

impl Default for SparklineState {
    fn default() -> Self {
        let token = RedrawToken::new();
        let samples = Rc::new(RefCell::new(VecDeque::from([
            0.2_f32, 0.55, 0.4, 0.78, 0.62,
        ])));
        let sample_count = samples.borrow().len() as u64;
        let draw_samples = Rc::clone(&samples);
        let draw = CanvasDraw::new(move |ctx: &mut CanvasContext2D, size: Size| {
            let values = draw_samples.borrow();
            if values.len() < 2 {
                return;
            }
            let max_idx = (values.len() - 1) as f32;
            ctx.begin_path();
            for (idx, &v) in values.iter().enumerate() {
                let x = 8.0 + ((idx as f32) / max_idx) * (size.width - 16.0).max(1.0);
                let y = size.height - 8.0 - v.clamp(0.0, 1.0) * (size.height - 16.0).max(1.0);
                if idx == 0 {
                    ctx.move_to(x, y);
                } else {
                    ctx.line_to(x, y);
                }
            }
            ctx.stroke_path(2.0, Color::WHITE);
        });
        let redraw_mode = CanvasRedrawMode::Token(token.clone());
        Self {
            token,
            samples,
            draw,
            redraw_mode,
            sample_count,
        }
    }
}

#[derive(Widget)]
pub struct SparklineCard {
    label: Prop<String>,
    state: SparklineState,
}

impl SparklineCard {
    fn on_push_sample(&mut self) {
        let next =
            ((self.state.sample_count.wrapping_mul(37).wrapping_add(13)) % 100) as f32 / 100.0;
        let mut values = self.state.samples.borrow_mut();
        if values.len() >= 32 {
            values.pop_front();
        }
        values.push_back(next);
        drop(values);
        self.state.sample_count += 1;
        let _ = self.state.token.bump();
    }
}
