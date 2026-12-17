//! Inspector data models (`BoxModelGeometry`, `ComputedStyleSummary`, `SelectedNodeDetail`).

use krui_compiler::SourceSpan;
use krui_core::InspectedNodeInfo;
use serde::{Deserialize, Serialize};

/// Taffy-resolved box-model edge geometry (`(x, y, width, height)`) for a selected node.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoxModelGeometry {
    /// Innermost content area rectangle inside padding and border.
    pub content_rect: (f32, f32, f32, f32),
    /// Padding box rectangle inside border edges.
    pub padding_rect: (f32, f32, f32, f32),
    /// Outer border box rectangle (`world_rect`).
    pub border_rect: (f32, f32, f32, f32),
    /// Expanded outer margin box rectangle.
    pub margin_rect: (f32, f32, f32, f32),
    /// Resolved padding edges `(top, right, bottom, left)`.
    pub padding: (f32, f32, f32, f32),
    /// Resolved border edges `(top, right, bottom, left)`.
    pub border: (f32, f32, f32, f32),
    /// Authored margin edges `(top, right, bottom, left)`.
    pub margin: (f32, f32, f32, f32),
}

impl BoxModelGeometry {
    /// Computes exact [`BoxModelGeometry`] rings from an inspected node snapshot.
    #[must_use]
    pub fn from_inspected(info: &InspectedNodeInfo) -> Self {
        let r = info.world_rect;
        let border_rect = (r.x, r.y, r.width.max(0.0), r.height.max(0.0));
        let padding_rect = inset_tuple_rect(border_rect, info.border);
        let content_rect = inset_tuple_rect(padding_rect, info.padding);
        let margin_rect = outset_tuple_rect(border_rect, info.margin);
        Self {
            content_rect,
            padding_rect,
            border_rect,
            margin_rect,
            padding: info.padding,
            border: info.border,
            margin: info.margin,
        }
    }
}

/// Compact computed style summary attached to the selected inspector detail payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedStyleSummary {
    /// CSS `display` mode keyword.
    pub display: String,
    /// CSS `flex-direction` keyword.
    pub flex_direction: String,
    /// Resolved opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Resolved solid background RGBA channels.
    pub background_rgba: [u8; 4],
    /// Resolved text RGBA channels.
    pub text_rgba: [u8; 4],
    /// Resolved font size in logical pixels.
    pub font_size: f32,
}

impl ComputedStyleSummary {
    /// Builds a [`ComputedStyleSummary`] from `InspectedNodeInfo`.
    #[must_use]
    pub fn from_inspected(info: &InspectedNodeInfo) -> Self {
        Self {
            display: info.display.clone(),
            flex_direction: info.flex_direction.clone(),
            opacity: info.opacity,
            background_rgba: info.background_color,
            text_rgba: info.text_color,
            font_size: info.font_size,
        }
    }
}

/// Full inspector payload for the currently picked or selected element node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectedNodeDetail {
    /// Structural path key.
    pub path_key: String,
    /// HTML tag name.
    pub tag: String,
    /// Optional HTML `id`.
    pub element_id: Option<String>,
    /// Applied CSS class names.
    pub classes: Vec<String>,
    /// 1-based `.krui` source line.
    pub source_line: u32,
    /// 1-based `.krui` source column.
    pub source_column: u32,
    /// 1-based closing line covering `</tag>` or `/>` (`0` if unknown).
    pub end_line: u32,
    /// 1-based exclusive closing UTF-16 column after `>` (`0` if unknown).
    pub end_column: u32,
    /// Normalized originating `.krui` file path, when known.
    pub source_file: Option<String>,
    /// Caller `.krui` tag span when expanded from a `<Component />` invocation.
    pub call_site: Option<SourceSpan>,
    /// Enclosing `<component name="...">` scope, if any.
    pub component_scope: Option<String>,
    /// Reactive `{...}` binding paths referenced on this element.
    pub binding_paths: Vec<String>,
    /// Computed Taffy box-model rectangles and edge thicknesses.
    pub box_model: BoxModelGeometry,
    /// Computed display, typography, and paint colors.
    pub computed_style: ComputedStyleSummary,
}

fn inset_tuple_rect(r: (f32, f32, f32, f32), e: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (top, right, bottom, left) = e;
    (
        r.0 + left.max(0.0),
        r.1 + top.max(0.0),
        (r.2 - left.max(0.0) - right.max(0.0)).max(0.0),
        (r.3 - top.max(0.0) - bottom.max(0.0)).max(0.0),
    )
}

fn outset_tuple_rect(r: (f32, f32, f32, f32), e: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (top, right, bottom, left) = e;
    (
        r.0 - left.max(0.0),
        r.1 - top.max(0.0),
        (r.2 + left.max(0.0) + right.max(0.0)).max(0.0),
        (r.3 + top.max(0.0) + bottom.max(0.0)).max(0.0),
    )
}
