//! Platform-agnostic 2D vector drawing commands and `CanvasContext2D` recorded for
//! `<canvas>` elements, compiled `<svg>` icons, and vector form controls.

mod batch;
mod commands;
mod dash;
mod draw;
mod draw_batch;
mod paint;
mod primitives;

pub use self::batch::{
    BatchMarker, BatchRect, BatchSegment, CanvasMarkerShape, CanvasStrokePaint, apply_color_alpha,
};
pub use self::commands::CanvasCommand;
pub use self::paint::{CanvasGradient, CanvasGradientStop, CanvasTextAlign};
use self::paint::{CanvasState, rect_to_path_segments, scale_color_alpha};
pub use self::primitives::{
    CanvasFillRule, CanvasLineCap, CanvasLineJoin, CanvasRedrawMode, PathSegment, RedrawToken, Size,
};
use krui_style::{Affine2, Color};
use std::rc::Rc;

type CanvasDrawClosure = Rc<dyn Fn(&mut CanvasContext2D, Size)>;

/// Beginner-friendly `<canvas>` 2D drawing callback wrapper (`CanvasDraw::new(move |ctx, size| ...)`).
#[derive(Clone)]
pub struct CanvasDraw {
    cb: CanvasDrawClosure,
}

impl CanvasDraw {
    /// Wraps a `<canvas>` drawing closure `Fn(&mut CanvasContext2D, Size)` in a `Clone` handle.
    pub fn new(f: impl Fn(&mut CanvasContext2D, Size) + 'static) -> Self {
        Self { cb: Rc::new(f) }
    }

    /// Invokes the underlying drawing callback with `ctx` and its current layout `size`.
    pub fn draw(&self, ctx: &mut CanvasContext2D, size: Size) {
        (self.cb)(ctx, size);
    }
}

impl Default for CanvasDraw {
    fn default() -> Self {
        Self::new(|_, _| {})
    }
}

impl PartialEq for CanvasDraw {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.cb, &other.cb)
    }
}

impl Eq for CanvasDraw {}

impl std::fmt::Debug for CanvasDraw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CanvasDraw")
            .field(&Rc::as_ptr(&self.cb))
            .finish()
    }
}

impl<F> From<F> for CanvasDraw
where
    F: Fn(&mut CanvasContext2D, Size) + 'static,
{
    fn from(f: F) -> Self {
        Self::new(f)
    }
}

/// First-class 2D drawing context exposed to `<canvas>` elements, `<svg>` icons, and internal controls.
#[derive(Clone, Debug)]
pub struct CanvasContext2D {
    width: f32,
    height: f32,
    pub(crate) current_path: Vec<PathSegment>,
    pub(crate) commands: Vec<CanvasCommand>,
    pub(crate) state: CanvasState,
    state_stack: Vec<CanvasState>,
    emitted_transform: Affine2,
}

impl Default for CanvasContext2D {
    fn default() -> Self {
        Self {
            width: 428.0,
            height: 260.0,
            current_path: Vec::new(),
            commands: Vec::new(),
            state: CanvasState::default(),
            state_stack: Vec::new(),
            emitted_transform: Affine2::IDENTITY,
        }
    }
}

impl CanvasContext2D {
    /// Creates a `CanvasContext2D` with default canvas dimensions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a `CanvasContext2D` sized to the `<canvas>` node's layout bounds `(width, height)`.
    pub fn with_size(width: f32, height: f32) -> Self {
        Self {
            width: width.max(1.0),
            height: height.max(1.0),
            current_path: Vec::new(),
            commands: Vec::new(),
            state: CanvasState::default(),
            state_stack: Vec::new(),
            emitted_transform: Affine2::IDENTITY,
        }
    }

    pub(crate) fn sync_transform(&mut self) {
        if self.emitted_transform != self.state.transform {
            self.commands
                .push(CanvasCommand::SetTransform(self.state.transform));
            self.emitted_transform = self.state.transform;
        }
    }

    pub(crate) fn effective_color(&self, color: Color) -> Color {
        if (self.state.global_alpha - 1.0).abs() <= 1e-5 {
            color
        } else {
            scale_color_alpha(color, self.state.global_alpha)
        }
    }

    /// Pushes a snapshot of the current transform, clip stack depth, dash, stroke, and alpha state.
    pub fn save(&mut self) {
        self.state_stack.push(self.state.clone());
    }

    /// Restores the most recently saved drawing state and pops any clip regions pushed since `save()`.
    pub fn restore(&mut self) {
        if let Some(prev) = self.state_stack.pop() {
            while self.state.clip_depth > prev.clip_depth {
                self.commands.push(CanvasCommand::PopClip);
                self.state.clip_depth -= 1;
            }
            self.state = prev;
        }
    }

    /// Post-multiplies the current canvas transform by a translation `(dx, dy)`.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.state.transform = self.state.transform * Affine2::translation(dx, dy);
        }
    }

    /// Post-multiplies the current canvas transform by a scale `(sx, sy)`.
    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx.is_finite() && sy.is_finite() {
            self.state.transform = self.state.transform * Affine2::scale(sx, sy);
        }
    }

    /// Post-multiplies the current canvas transform by a rotation of `radians` clockwise.
    pub fn rotate(&mut self, radians: f32) {
        if radians.is_finite() {
            self.state.transform =
                self.state.transform * Affine2::rotation_deg(radians.to_degrees());
        }
    }

    /// Post-multiplies the current canvas transform by affine matrix `matrix`.
    pub fn transform(&mut self, matrix: Affine2) {
        if affine_is_finite(matrix) {
            self.state.transform = self.state.transform * matrix;
        }
    }

    /// Replaces the current canvas transform with `matrix`.
    pub fn set_transform(&mut self, matrix: Affine2) {
        if affine_is_finite(matrix) {
            self.state.transform = matrix;
        }
    }

    /// Resets the current canvas transform back to [`Affine2::IDENTITY`].
    pub fn reset_transform(&mut self) {
        self.state.transform = Affine2::IDENTITY;
    }

    /// Returns the currently active 2D canvas transform matrix.
    pub fn current_transform(&self) -> Affine2 {
        self.state.transform
    }

    /// Sets the global alpha multiplier (`0.0..=1.0`) applied to subsequent draws.
    pub fn set_global_alpha(&mut self, alpha: f32) {
        if alpha.is_finite() {
            self.state.global_alpha = alpha.clamp(0.0, 1.0);
        }
    }

    /// Returns the currently active global alpha multiplier (`0.0..=1.0`).
    pub fn global_alpha(&self) -> f32 {
        self.state.global_alpha
    }

    /// Sets the stroke dash pattern (empty slice resets to solid strokes; odd slices are duplicated per HTML5 Canvas).
    pub fn set_line_dash(&mut self, segments: &[f32]) {
        if segments.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return;
        }
        if segments.is_empty() || segments.iter().all(|&v| v <= 1e-5) {
            self.state.line_dash.clear();
            return;
        }
        let mut pattern = segments.to_vec();
        if pattern.len() % 2 == 1 {
            pattern.extend_from_within(..);
        }
        self.state.line_dash = pattern;
    }

    /// Returns the active stroke dash pattern slice.
    pub fn line_dash(&self) -> &[f32] {
        &self.state.line_dash
    }

    /// Sets the stroke dash pattern phase offset in logical pixels.
    pub fn set_line_dash_offset(&mut self, offset: f32) {
        if offset.is_finite() {
            self.state.line_dash_offset = offset;
        }
    }

    /// Returns the active stroke dash pattern phase offset.
    pub fn line_dash_offset(&self) -> f32 {
        self.state.line_dash_offset
    }

    /// Intersects the active clip region with `current_path` (popped automatically on matching `restore()`).
    pub fn clip_path(&mut self) {
        if !self.current_path.is_empty() {
            self.sync_transform();
            self.state.clip_depth += 1;
            self.commands.push(CanvasCommand::PushClip {
                segments: self.current_path.clone(),
                fill_rule: self.state.fill_rule,
            });
        }
    }

    /// Intersects the active clip region with the rectangle `(x, y, w, h)` (popped on matching `restore()`).
    pub fn clip_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) {
            return;
        }
        self.sync_transform();
        self.state.clip_depth += 1;
        self.commands.push(CanvasCommand::PushClip {
            segments: rect_to_path_segments(x, y, w, h, 0.0),
            fill_rule: CanvasFillRule::NonZero,
        });
    }

    /// Sets the stroke endpoint cap style for subsequent `stroke_path`/`stroke_line` calls.
    pub fn set_line_cap(&mut self, cap: CanvasLineCap) {
        self.state.line_cap = cap;
    }

    /// Sets the stroke corner join style for subsequent `stroke_path`/`stroke_circle` calls.
    pub fn set_line_join(&mut self, join: CanvasLineJoin) {
        self.state.line_join = join;
    }

    /// Sets the path fill rule for subsequent `fill_path` calls.
    pub fn set_fill_rule(&mut self, rule: CanvasFillRule) {
        self.state.fill_rule = rule;
    }

    /// Returns the logical width of the `<canvas>` node being drawn.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Returns the logical height of the `<canvas>` node being drawn.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Returns the `(width, height)` of the `<canvas>` node being drawn.
    pub fn viewport_size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// Clears recorded path state, transform/clip state stack, and drawing commands.
    pub fn clear(&mut self) {
        self.current_path.clear();
        self.commands.clear();
        self.state = CanvasState::default();
        self.state_stack.clear();
        self.emitted_transform = Affine2::IDENTITY;
    }

    /// Returns a slice of recorded drawing commands.
    pub fn commands(&self) -> &[CanvasCommand] {
        &self.commands
    }

    /// Consumes the drawing context and returns its recorded commands.
    pub fn into_commands(self) -> Vec<CanvasCommand> {
        self.commands
    }

    /// Begins a new vector subpath, discarding any uncommitted path segments.
    pub fn begin_path(&mut self) {
        self.current_path.clear();
    }

    /// Moves the current path cursor to `(x, y)`.
    pub fn move_to(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.current_path.push(PathSegment::MoveTo(x, y));
        }
    }

    /// Adds a straight line segment to `(x, y)`.
    pub fn line_to(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.current_path.push(PathSegment::LineTo(x, y));
        }
    }

    /// Adds a quadratic Bezier curve with control point `(cx, cy)` to `(x, y)`.
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        if cx.is_finite() && cy.is_finite() && x.is_finite() && y.is_finite() {
            self.current_path.push(PathSegment::QuadTo { cx, cy, x, y });
        }
    }

    /// Adds a cubic Bezier curve with control points `c1` and `c2` to `to`.
    pub fn bezier_curve_to(
        &mut self,
        [c1x, c1y]: [f32; 2],
        [c2x, c2y]: [f32; 2],
        [x, y]: [f32; 2],
    ) {
        if [c1x, c1y, c2x, c2y, x, y].iter().all(|v| v.is_finite()) {
            self.current_path.push(PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            });
        }
    }

    /// Adds an elliptical arc segment centered at `center` with `radii` and `(start_rad, sweep_rad)`.
    pub fn ellipse_arc(
        &mut self,
        [cx, cy]: [f32; 2],
        [rx, ry]: [f32; 2],
        (start_rad, sweep_rad): (f32, f32),
        x_rotation_rad: f32,
    ) {
        if [cx, cy, rx, ry, start_rad, sweep_rad, x_rotation_rad]
            .iter()
            .all(|v| v.is_finite())
        {
            self.current_path.push(PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            });
        }
    }

    /// Adds a circular arc centered at `(cx, cy)` with `radius` from `start_rad` to `end_rad`.
    pub fn arc(&mut self, cx: f32, cy: f32, radius: f32, start_rad: f32, end_rad: f32) {
        self.ellipse_arc(
            [cx, cy],
            [radius, radius],
            (start_rad, end_rad - start_rad),
            0.0,
        );
    }

    /// Closes the current subpath back to its initial point.
    pub fn close_path(&mut self) {
        self.current_path.push(PathSegment::Close);
    }
}

#[inline]
fn affine_is_finite(m: Affine2) -> bool {
    [m.a, m.b, m.c, m.d, m.tx, m.ty]
        .iter()
        .all(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::Color;

    #[test]
    fn canvas_context_ignores_non_finite_geometry_and_transforms() {
        let mut ctx = CanvasContext2D::with_size(200.0, 200.0);
        ctx.translate(f32::INFINITY, 10.0);
        ctx.scale(f32::NAN, 2.0);
        ctx.rotate(f32::NEG_INFINITY);
        ctx.move_to(f32::NAN, 0.0);
        ctx.line_to(10.0, f32::INFINITY);
        ctx.fill_rect(f32::NAN, 0.0, 10.0, 10.0, Color::BLACK);
        ctx.stroke_rect(
            krui_style::LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            f32::INFINITY,
            Color::BLACK,
        );
        ctx.fill_circle(10.0, 10.0, f32::NAN, Color::BLACK);
        ctx.draw_text("hi", f32::INFINITY, 0.0, 12.0, Color::BLACK);
        assert_eq!(ctx.current_transform(), Affine2::IDENTITY);
        assert!(ctx.commands().is_empty());
        ctx.fill_rect(0.0, 0.0, 10.0, 10.0, Color::BLACK);
        assert_eq!(ctx.commands().len(), 1);
    }
}
