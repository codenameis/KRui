//! Primitive geometric value types and enums for 2D canvas drawing.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Logical 2D size (`width`, `height`) in logical pixels passed to `<canvas>` drawing callbacks.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Size {
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
}

impl Size {
    /// Creates a new `Size` from `width` and `height`.
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Atomic generation token waking canvas redraws without running UI turns or layout (`I5`).
#[derive(Clone, Debug)]
pub struct RedrawToken(Arc<AtomicU64>);

impl RedrawToken {
    /// Creates a new `RedrawToken` starting at generation `1`.
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(AtomicU64::new(1)))
    }

    /// Increments the token generation and returns the updated generation.
    pub fn bump(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    /// Returns the current token generation.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    /// Increments the token generation and wakes the host loop via `waker`.
    pub fn bump_and_wake(&self, waker: &dyn crate::UiWaker) -> u64 {
        let next = self.bump();
        waker.wake();
        next
    }
}

impl Default for RedrawToken {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for RedrawToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for RedrawToken {}

/// Redraw policy for a `<canvas>` element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CanvasRedrawMode {
    /// Re-runs the draw closure only when reactive `Signal`s read inside it change.
    #[default]
    Reactive,
    /// Re-runs the draw closure on every frame tick (for game loops and real-time visualization).
    PerFrame,
    /// Re-runs the draw closure only when the shared [`RedrawToken`] generation advances.
    Token(RedrawToken),
}

/// A single segment in a 2D vector path recorded on a [`super::CanvasContext2D`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSegment {
    /// Move the path cursor to `(x, y)` without drawing.
    MoveTo(f32, f32),
    /// Draw a straight line segment to `(x, y)`.
    LineTo(f32, f32),
    /// Draw a quadratic Bezier curve with control point `(cx, cy)` to `(x, y)`.
    QuadTo {
        /// Control point X.
        cx: f32,
        /// Control point Y.
        cy: f32,
        /// End point X.
        x: f32,
        /// End point Y.
        y: f32,
    },
    /// Draw a cubic Bezier curve with control points `(c1x, c1y)` and `(c2x, c2y)` to `(x, y)`.
    CubicTo {
        /// First control point X.
        c1x: f32,
        /// First control point Y.
        c1y: f32,
        /// Second control point X.
        c2x: f32,
        /// Second control point Y.
        c2y: f32,
        /// End point X.
        x: f32,
        /// End point Y.
        y: f32,
    },
    /// Draw an elliptical arc segment centered at `(cx, cy)` with radii `(rx, ry)`.
    Arc {
        /// Center X.
        cx: f32,
        /// Center Y.
        cy: f32,
        /// Horizontal radius.
        rx: f32,
        /// Vertical radius.
        ry: f32,
        /// Start angle in radians.
        start_rad: f32,
        /// Sweep angle in radians.
        sweep_rad: f32,
        /// X-axis rotation in radians.
        x_rotation_rad: f32,
    },
    /// Close the current subpath back to its starting point.
    Close,
}

/// Stroke endpoint cap style for 2D `<canvas>` and `<svg>` vector paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasLineCap {
    /// Flat cap ending squarely at the path endpoint (web standard default).
    #[default]
    Butt,
    /// Semicircular cap extending by half the line width beyond each endpoint.
    Round,
    /// Square cap extending by half the line width beyond each endpoint.
    Square,
}

/// Stroke corner join style for 2D `<canvas>` and `<svg>` vector paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasLineJoin {
    /// Sharp angled miter corner (web standard default).
    #[default]
    Miter,
    /// Circular rounded corner join.
    Round,
    /// Flat beveled corner join.
    Bevel,
}

/// Winding parity rule used when filling closed or self-intersecting vector paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasFillRule {
    /// Non-zero winding rule (HTML `<canvas>` and SVG default).
    #[default]
    NonZero,
    /// Even-odd alternating parity fill rule.
    EvenOdd,
}
