//! Node record types stored inside [`super::MockDomBackend`].

use crate::backend::DomNodeId;
use krui_ui_types::{CanvasCommand, SvgVectorTemplate};
use std::collections::HashMap;

/// IME composition status tracked on [`MockDomNode`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MockImeState {
    #[default]
    Idle,
    Composing,
}

/// Logical node stored inside [`super::MockDomBackend`].
#[derive(Clone)]
pub struct MockDomNode {
    /// Assigned id.
    pub id: DomNodeId,
    /// Tag name (`"#text"`, `"#comment"`, `"div"`, `"input"`, `"svg"`, `"canvas"`, ...).
    pub tag: String,
    /// Parent node id, or `None` for root children.
    pub parent: Option<DomNodeId>,
    /// Ordered child node ids.
    pub children: Vec<DomNodeId>,
    /// Element text content or comment payload.
    pub text: String,
    /// HTML attributes.
    pub attrs: HashMap<String, String>,
    /// CSS classes.
    pub classes: Vec<String>,
    /// Inline style attribute text.
    pub inline_style: String,
    /// Discrete inline style property map (`transform`, `opacity`, `width`, ...).
    pub style_props: HashMap<String, String>,
    /// Live `<input>` / `<textarea>` / `<select>` `.value`.
    pub value: String,
    /// Live `.checked` flag.
    pub checked: bool,
    /// Live `.disabled` flag.
    pub disabled: bool,
    /// Active IME composition state for input simulation.
    pub ime_state: MockImeState,
    /// `<select>` option entries `(value, label, selected)`.
    pub select_options: Vec<(String, String, bool)>,
    /// Recorded SVG template, if mounted on this node.
    pub svg_template: Option<SvgVectorTemplate>,
    /// Recorded SVG `src` path/URL, if attached on this node.
    pub svg_src: Option<String>,
    /// Recorded 2D `<canvas>` commands from the most recent draw.
    pub canvas_commands: Vec<CanvasCommand>,
}
