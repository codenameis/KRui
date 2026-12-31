//! Platform-neutral keyboard actions, touch phases, affine touch calibration,
//! spatial focus navigation, and viewport safe-area insets.

use crate::NodeId;
use krui_style::LayoutRect;

/// Normalizes a DOM/platform `@keydown` key name to the W3C standard contract (`E1`).
///
/// Returns `None` for IME/dead/unidentified keys (`""`, `"Process"`, `"Dead"`, `"Unidentified"`)
/// that must not fire `@keydown` handlers.
#[must_use]
pub fn normalize_keydown_key(raw: &str) -> Option<String> {
    match raw {
        "" | "Process" | "Dead" | "Unidentified" => None,
        "Space" | "Spacebar" => Some(" ".to_owned()),
        "Super" | "OS" => Some("Meta".to_owned()),
        "Esc" => Some("Escape".to_owned()),
        other => Some(other.to_owned()),
    }
}

/// Keyboard event payload delivered to `@keydown` / `@keyup` `$event` handlers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: String,
    pub mods: crate::Mods,
    pub repeat: bool,
}

/// Logical key identity passed to key routers for pure, platform-agnostic key handling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyInfo {
    Escape,
    Tab,
    Backspace,
    Delete,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Space,
    Character {
        logical: String,
        text: Option<String>,
    },
    Other(String),
}

/// IME capability and composition state for [`FocusState`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImeFocusMode {
    #[default]
    Disabled,
    EnabledIdle,
    Composing,
}

impl ImeFocusMode {
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    #[must_use]
    pub const fn has_preedit(self) -> bool {
        matches!(self, Self::Composing)
    }
}

/// Focus and IME snapshot passed to key routers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusState {
    pub is_input_focused: bool,
    pub ime: ImeFocusMode,
}

/// Pure action decision returned by key routers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAction {
    None,
    ClearFocus,
    FocusTab { shift: bool },
    Backspace,
    Delete,
    DeleteWordBackward,
    DeleteWordForward,
    CursorLeft,
    CursorRight,
    CursorUp,
    CursorDown,
    CursorHome,
    CursorEnd,
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    SelectHome,
    SelectEnd,
    WordLeft,
    WordRight,
    SelectWordLeft,
    SelectWordRight,
    Enter,
    Space,
    InsertText(String),
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    PageUp,
    PageDown,
    ScrollUp,
    ScrollDown,
}

/// Platform-neutral touch contact lifecycle phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhaseKind {
    Started,
    Moved,
    Ended,
    Cancelled,
}

/// Pair of raw touch panel coordinates and expected logical screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalibrationPair {
    pub raw: (f32, f32),
    pub screen: (f32, f32),
}

/// 2x3 affine matrix mapping raw touch coordinates `(rx, ry)` to logical screen coordinates `(sx, sy)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchCalibrationMatrix {
    pub coeffs: [f32; 6],
}

impl Default for TouchCalibrationMatrix {
    fn default() -> Self {
        Self::identity()
    }
}

impl TouchCalibrationMatrix {
    /// Identity touch mapping (no rotation, scale, or offset).
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            coeffs: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        }
    }

    /// Computes a 3-point affine calibration matrix, returning `None` if the raw points are collinear.
    #[must_use]
    pub fn from_three_points(pairs: [CalibrationPair; 3]) -> Option<Self> {
        let [p0, p1, p2] = pairs;
        if [p0, p1, p2].iter().any(|p| {
            !p.raw.0.is_finite()
                || !p.raw.1.is_finite()
                || !p.screen.0.is_finite()
                || !p.screen.1.is_finite()
        }) {
            return None;
        }
        let det = determinant_3x3(
            [p0.raw.0, p0.raw.1, 1.0],
            [p1.raw.0, p1.raw.1, 1.0],
            [p2.raw.0, p2.raw.1, 1.0],
        );
        if !det.is_finite() || det.abs() <= 1e-4 {
            return None;
        }
        let inv_det = 1.0 / det;
        let [a, b, c] = solve_channel(
            [p0.raw, p1.raw, p2.raw],
            [p0.screen.0, p1.screen.0, p2.screen.0],
            inv_det,
        );
        let [d, e, f] = solve_channel(
            [p0.raw, p1.raw, p2.raw],
            [p0.screen.1, p1.screen.1, p2.screen.1],
            inv_det,
        );
        let coeffs = [a, b, c, d, e, f];
        coeffs
            .iter()
            .all(|v| v.is_finite())
            .then_some(Self { coeffs })
    }

    /// Transforms raw touch coordinates into logical screen coordinates.
    #[inline]
    #[must_use]
    pub fn map_point(&self, raw_x: f32, raw_y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.coeffs;
        (a * raw_x + b * raw_y + c, d * raw_x + e * raw_y + f)
    }
}

fn determinant_3x3(r0: [f32; 3], r1: [f32; 3], r2: [f32; 3]) -> f32 {
    r0[0] * (r1[1] * r2[2] - r1[2] * r2[1]) - r0[1] * (r1[0] * r2[2] - r1[2] * r2[0])
        + r0[2] * (r1[0] * r2[1] - r1[1] * r2[0])
}

fn solve_channel(raw: [(f32, f32); 3], target: [f32; 3], inv_det: f32) -> [f32; 3] {
    let col_x = [raw[0].0, raw[1].0, raw[2].0];
    let col_y = [raw[0].1, raw[1].1, raw[2].1];
    let ones = [1.0, 1.0, 1.0];
    let da = determinant_3x3_cols(target, col_y, ones) * inv_det;
    let db = determinant_3x3_cols(col_x, target, ones) * inv_det;
    let dc = determinant_3x3_cols(col_x, col_y, target) * inv_det;
    [da, db, dc]
}

fn determinant_3x3_cols(c0: [f32; 3], c1: [f32; 3], c2: [f32; 3]) -> f32 {
    determinant_3x3(
        [c0[0], c1[0], c2[0]],
        [c0[1], c1[1], c2[1]],
        [c0[2], c1[2], c2[2]],
    )
}

/// Directional or sequential focus navigation command for rotary bezels, D-pads, and encoder wheels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpatialNavDirection {
    Up,
    Down,
    Left,
    Right,
    Next,
    Prev,
}

/// Focusable widget candidate with its resolved bounding rect and optional tab-order hint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusableCandidate {
    pub node: NodeId,
    pub rect: LayoutRect,
    pub order_hint: usize,
}

/// Computes the next focused [`NodeId`] in `dir`, or returns `None` if no valid target exists.
#[must_use]
pub fn next_spatial_focus(
    candidates: &[FocusableCandidate],
    current: Option<NodeId>,
    dir: SpatialNavDirection,
) -> Option<NodeId> {
    if candidates.is_empty() {
        return None;
    }
    match dir {
        SpatialNavDirection::Next | SpatialNavDirection::Prev => {
            step_rotary_focus(candidates, current, dir == SpatialNavDirection::Next)
        }
        _ => step_directional_focus(candidates, current, dir),
    }
}

fn step_rotary_focus(
    candidates: &[FocusableCandidate],
    current: Option<NodeId>,
    forward: bool,
) -> Option<NodeId> {
    let mut order: Vec<(usize, usize)> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (c.order_hint, i))
        .collect();
    order.sort_unstable();
    let cur_pos = current.and_then(|id| {
        order
            .iter()
            .position(|&(_, idx)| candidates[idx].node == id)
    });
    let next_pos = match cur_pos {
        None => {
            if forward {
                0
            } else {
                order.len() - 1
            }
        }
        Some(pos) if forward => (pos + 1) % order.len(),
        Some(pos) => (pos + order.len() - 1) % order.len(),
    };
    Some(candidates[order[next_pos].1].node)
}

fn step_directional_focus(
    candidates: &[FocusableCandidate],
    current: Option<NodeId>,
    dir: SpatialNavDirection,
) -> Option<NodeId> {
    let cur_idx = current.and_then(|id| candidates.iter().position(|c| c.node == id));
    let Some(cur_idx) = cur_idx else {
        return Some(candidates[0].node);
    };
    let (cx, cy) = rect_center(candidates[cur_idx].rect);
    if !cx.is_finite() || !cy.is_finite() {
        return None;
    }
    let mut best: Option<(f32, NodeId)> = None;
    for (idx, cand) in candidates.iter().enumerate() {
        if idx == cur_idx {
            continue;
        }
        let (tx, ty) = rect_center(cand.rect);
        if !tx.is_finite() || !ty.is_finite() {
            continue;
        }
        let (primary, perp) = match dir {
            SpatialNavDirection::Up => (cy - ty, (tx - cx).abs()),
            SpatialNavDirection::Down => (ty - cy, (tx - cx).abs()),
            SpatialNavDirection::Left => (cx - tx, (ty - cy).abs()),
            SpatialNavDirection::Right => (tx - cx, (ty - cy).abs()),
            SpatialNavDirection::Next | SpatialNavDirection::Prev => continue,
        };
        if primary <= 0.5 {
            continue;
        }
        let score = primary * primary + 6.25 * perp * perp;
        if score.is_finite() && best.is_none_or(|(best_score, _)| score < best_score) {
            best = Some((score, cand.node));
        }
    }
    best.map(|(_, node)| node)
}

#[inline]
fn rect_center(r: LayoutRect) -> (f32, f32) {
    (r.x + r.width * 0.5, r.y + r.height * 0.5)
}

/// Screen-edge safe-area and software keyboard obstruction insets in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    pub ime_bottom: f32,
}

#[inline]
fn sanitize_non_neg_finite(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

impl ViewportInsets {
    /// Returns the total bottom obstruction in logical pixels (`max(bottom, ime_bottom)`).
    #[must_use]
    pub fn bottom_obstruction(&self) -> f32 {
        sanitize_non_neg_finite(self.bottom).max(sanitize_non_neg_finite(self.ime_bottom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cand(raw: u32, x: f32, y: f32, order_hint: usize) -> FocusableCandidate {
        FocusableCandidate {
            node: NodeId::new(raw, 1),
            rect: LayoutRect {
                x,
                y,
                width: 80.0,
                height: 40.0,
            },
            order_hint,
        }
    }

    #[test]
    fn three_point_solver_handles_90deg_rotated_scaled_panel() {
        let pairs = [
            CalibrationPair {
                raw: (4000.0, 100.0),
                screen: (0.0, 0.0),
            },
            CalibrationPair {
                raw: (4000.0, 3900.0),
                screen: (480.0, 0.0),
            },
            CalibrationPair {
                raw: (200.0, 100.0),
                screen: (0.0, 320.0),
            },
        ];
        let mat = TouchCalibrationMatrix::from_three_points(pairs).expect("non-collinear");
        let (x, y) = mat.map_point(2100.0, 2000.0);
        assert!((x - 240.0).abs() < 1e-2, "x={x}");
        assert!((y - 160.0).abs() < 1e-2, "y={y}");
    }

    #[test]
    fn collinear_points_return_none() {
        let pairs = [
            CalibrationPair {
                raw: (0.0, 0.0),
                screen: (0.0, 0.0),
            },
            CalibrationPair {
                raw: (100.0, 100.0),
                screen: (50.0, 50.0),
            },
            CalibrationPair {
                raw: (200.0, 200.0),
                screen: (100.0, 100.0),
            },
        ];
        assert!(TouchCalibrationMatrix::from_three_points(pairs).is_none());
    }

    #[test]
    fn directional_and_rotary_focus_navigation() {
        let a = mk_cand(1, 0.0, 0.0, 0);
        let b = mk_cand(2, 100.0, 0.0, 1);
        let c = mk_cand(3, 0.0, 60.0, 2);
        let d = mk_cand(4, 100.0, 60.0, 3);
        let grid = [a, b, c, d];

        assert_eq!(
            next_spatial_focus(&grid, Some(a.node), SpatialNavDirection::Right),
            Some(b.node)
        );
        assert_eq!(
            next_spatial_focus(&grid, Some(a.node), SpatialNavDirection::Down),
            Some(c.node)
        );
        assert_eq!(
            next_spatial_focus(&grid, Some(d.node), SpatialNavDirection::Up),
            Some(b.node)
        );
        assert_eq!(
            next_spatial_focus(&grid, Some(d.node), SpatialNavDirection::Left),
            Some(c.node)
        );
        assert_eq!(
            next_spatial_focus(&grid, Some(d.node), SpatialNavDirection::Next),
            Some(a.node)
        );
        assert_eq!(
            next_spatial_focus(&grid, Some(a.node), SpatialNavDirection::Prev),
            Some(d.node)
        );
    }
}
