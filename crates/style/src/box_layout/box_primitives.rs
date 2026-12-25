//! Primitive CSS layout unit, edge, corner-radius, inset, and scrollbar-width types.

/// CSS length or sizing unit (`auto`, logical pixels, or container percentage).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Dimension {
    /// Intrinsic / content-sized dimension (`auto`).
    #[default]
    Auto,
    /// Explicit logical pixel length.
    Px(f32),
    /// Percentage (`0.0..=100.0`) of parent dimension.
    Percent(f32),
}

/// Box edges (`top`, `right`, `bottom`, `left`) in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edges {
    /// Top edge in logical pixels.
    pub top: f32,
    /// Right edge in logical pixels.
    pub right: f32,
    /// Bottom edge in logical pixels.
    pub bottom: f32,
    /// Left edge in logical pixels.
    pub left: f32,
}

impl Edges {
    /// Zero-width edges on all four sides.
    pub const ZERO: Self = Self::all(0.0);

    /// Uniform edge thickness `v` on all four sides.
    pub const fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    /// Symmetric vertical (`top`/`bottom`) and horizontal (`left`/`right`) edges.
    pub const fn symmetric(vertical: f32, horizontal: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }
}

/// Four individual corner radii `[top_left, top_right, bottom_right, bottom_left]` in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct CornerRadii {
    /// Top-left corner radius in logical pixels.
    pub top_left: f32,
    /// Top-right corner radius in logical pixels.
    pub top_right: f32,
    /// Bottom-right corner radius in logical pixels.
    pub bottom_right: f32,
    /// Bottom-left corner radius in logical pixels.
    pub bottom_left: f32,
}

impl CornerRadii {
    /// All four corners set to zero radius.
    pub const ZERO: Self = Self {
        top_left: 0.0,
        top_right: 0.0,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };

    /// Creates uniform corner radii across all four corners.
    #[inline]
    pub const fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    /// Returns the largest corner radius among all four corners.
    #[inline]
    pub fn max_radius(self) -> f32 {
        self.top_left
            .max(self.top_right)
            .max(self.bottom_right)
            .max(self.bottom_left)
    }

    /// Returns corners packed as `[top_left, top_right, bottom_right, bottom_left]`.
    #[inline]
    pub const fn to_array(self) -> [f32; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }
}

/// Box inset edges (`top`, `right`, `bottom`, `left`) defaulting to `Dimension::Auto`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct InsetEdges {
    /// Top inset offset.
    pub top: Dimension,
    /// Right inset offset.
    pub right: Dimension,
    /// Bottom inset offset.
    pub bottom: Dimension,
    /// Left inset offset.
    pub left: Dimension,
}

impl InsetEdges {
    /// All four inset edges set to `Dimension::Auto`.
    pub const AUTO: Self = Self {
        top: Dimension::Auto,
        right: Dimension::Auto,
        bottom: Dimension::Auto,
        left: Dimension::Auto,
    };
}

/// CSS Scrollbars Styling Module Level 1 `scrollbar-width` (`auto | thin | none`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ScrollbarWidth {
    /// Default UA scrollbar thickness (`auto`).
    #[default]
    Auto,
    /// Narrower scrollbar variant (`thin`).
    Thin,
    /// Hides the visual scrollbar while preserving wheel/keyboard scrolling (`none`).
    None,
}

impl ScrollbarWidth {
    /// Parses a CSS `scrollbar-width` keyword (`auto | thin | none`).
    #[inline]
    pub fn parse_css(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "thin" => Some(Self::Thin),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    /// Returns `(thumb_width_px, thumb_radius_px, right_inset_px)`, or `None` when `ScrollbarWidth::None`.
    #[inline]
    pub const fn metrics(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Auto => Some((6.0, 3.0, 9.0)),
            Self::Thin => Some((3.0, 1.5, 6.0)),
            Self::None => None,
        }
    }
}
