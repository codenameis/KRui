//! Cursor shapes, view fragments, semantic role flags, and text-selectability helpers for DOM nodes.

use super::ElementNode;
use crate::view_tree::{NodeId, ViewTree};
use krui_a11y::SemanticRole;
use krui_style::UserSelect;

/// OS mouse cursor shape hint based on CSS `cursor` and hovered widget semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HoveredCursorKind {
    #[default]
    Default,
    None,
    Pointer,
    Text,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    NotAllowed,
    Wait,
    Progress,
    ZoomIn,
    ZoomOut,
    Help,
    Copy,
    Alias,
    Cell,
    AllScroll,
}

impl HoveredCursorKind {
    /// Maps an explicit CSS `CursorStyle` (`!= Auto`) to [`HoveredCursorKind`].
    #[must_use]
    pub const fn from_css_cursor(cursor: krui_style::CursorStyle) -> Option<Self> {
        use krui_style::CursorStyle as C;
        Some(match cursor {
            C::Auto => return None,
            C::Default => Self::Default,
            C::None => Self::None,
            C::Pointer => Self::Pointer,
            C::Text => Self::Text,
            C::Crosshair => Self::Crosshair,
            C::Move => Self::Move,
            C::Grab => Self::Grab,
            C::Grabbing => Self::Grabbing,
            C::EwResize => Self::EwResize,
            C::NsResize => Self::NsResize,
            C::NeswResize => Self::NeswResize,
            C::NwseResize => Self::NwseResize,
            C::ColResize => Self::ColResize,
            C::RowResize => Self::RowResize,
            C::NotAllowed => Self::NotAllowed,
            C::Wait => Self::Wait,
            C::Progress => Self::Progress,
            C::ZoomIn => Self::ZoomIn,
            C::ZoomOut => Self::ZoomOut,
            C::Help => Self::Help,
            C::Copy => Self::Copy,
            C::Alias => Self::Alias,
            C::Cell => Self::Cell,
            C::AllScroll => Self::AllScroll,
        })
    }

    /// Converts this resolved cursor shape back into a CSS [`krui_style::CursorStyle`].
    #[must_use]
    pub const fn into_cursor_style(self) -> krui_style::CursorStyle {
        use krui_style::CursorStyle as C;
        match self {
            Self::Default => C::Default,
            Self::None => C::None,
            Self::Pointer => C::Pointer,
            Self::Text => C::Text,
            Self::Crosshair => C::Crosshair,
            Self::Move => C::Move,
            Self::Grab => C::Grab,
            Self::Grabbing => C::Grabbing,
            Self::EwResize => C::EwResize,
            Self::NsResize => C::NsResize,
            Self::NeswResize => C::NeswResize,
            Self::NwseResize => C::NwseResize,
            Self::ColResize => C::ColResize,
            Self::RowResize => C::RowResize,
            Self::NotAllowed => C::NotAllowed,
            Self::Wait => C::Wait,
            Self::Progress => C::Progress,
            Self::ZoomIn => C::ZoomIn,
            Self::ZoomOut => C::ZoomOut,
            Self::Help => C::Help,
            Self::Copy => C::Copy,
            Self::Alias => C::Alias,
            Self::Cell => C::Cell,
            Self::AllScroll => C::AllScroll,
        }
    }
}

type OnceFragmentFn = Box<dyn FnOnce(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;
type RepeatableFragmentFn = std::rc::Rc<dyn Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;

enum FragmentMountInner {
    Once(OnceFragmentFn),
    Repeatable(RepeatableFragmentFn),
}

/// Composable view fragment returned by widget builders and `RouterOutlet`.
pub struct ViewFragment {
    mount_fn: FragmentMountInner,
}

impl ViewFragment {
    /// Creates a one-shot `ViewFragment` from an `FnOnce` mount closure.
    pub fn new(
        mount_fn: impl FnOnce(&mut ViewTree, Option<NodeId>) -> Vec<NodeId> + 'static,
    ) -> Self {
        Self {
            mount_fn: FragmentMountInner::Once(Box::new(mount_fn)),
        }
    }

    /// Creates a reusable Keep-Alive `ViewFragment` from an `Fn` mount closure (`RouterOutlet` remounts).
    pub fn repeatable(
        mount_fn: impl Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId> + 'static,
    ) -> Self {
        Self {
            mount_fn: FragmentMountInner::Repeatable(std::rc::Rc::new(mount_fn)),
        }
    }

    /// Returns `true` when this fragment can be remounted across Keep-Alive navigation without
    /// re-running setup code.
    #[must_use]
    pub fn is_repeatable(&self) -> bool {
        matches!(self.mount_fn, FragmentMountInner::Repeatable(_))
    }

    /// Mounts this fragment into `tree` under `parent`.
    pub fn mount(self, tree: &mut ViewTree, parent: Option<NodeId>) -> Vec<NodeId> {
        match self.mount_fn {
            FragmentMountInner::Once(f) => f(tree, parent),
            FragmentMountInner::Repeatable(f) => f(tree, parent),
        }
    }

    /// Remounts a `Repeatable` fragment without consuming `self`; returns `None` for one-shot fragments.
    pub fn mount_retained(
        &self,
        tree: &mut ViewTree,
        parent: Option<NodeId>,
    ) -> Option<Vec<NodeId>> {
        match &self.mount_fn {
            FragmentMountInner::Once(_) => None,
            FragmentMountInner::Repeatable(f) => Some(f(tree, parent)),
        }
    }
}

/// Optional DOM identity and accessibility label attributes for compiled node creation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementAttrs {
    pub id: Option<String>,
    pub aria_label: Option<String>,
}

/// Bitflags describing independent HTML semantic role overrides for retained element creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ElementRoleFlags(u8);

impl ElementRoleFlags {
    pub const NONE: Self = Self(0);
    pub const BUTTON: Self = Self(1 << 0);
    pub const INPUT: Self = Self(1 << 1);
    pub const CANVAS: Self = Self(1 << 2);
    pub const SECRET: Self = Self(1 << 3);

    /// Combines two role flag sets.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }

    #[must_use]
    pub const fn is_button(self) -> bool {
        self.0 & Self::BUTTON.0 != 0
    }

    #[must_use]
    pub const fn is_input(self) -> bool {
        self.0 & Self::INPUT.0 != 0
    }

    #[must_use]
    pub const fn is_canvas(self) -> bool {
        self.0 & Self::CANVAS.0 != 0
    }

    #[must_use]
    pub const fn is_secret(self) -> bool {
        self.0 & Self::SECRET.0 != 0
    }
}

impl std::ops::BitOr for ElementRoleFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for ElementRoleFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

pub(crate) fn resolve_tag_semantic_role(
    tag: &'static str,
    flags: ElementRoleFlags,
) -> SemanticRole {
    if flags.is_secret() {
        SemanticRole::PasswordInput
    } else if flags.is_input() {
        SemanticRole::TextInput
    } else if flags.is_button() {
        SemanticRole::Button
    } else if flags.is_canvas() {
        SemanticRole::Canvas
    } else {
        match tag {
            "textarea" => SemanticRole::MultilineTextInput,
            "form" => SemanticRole::Form,
            "select" => SemanticRole::ComboBox,
            "a" => SemanticRole::Link,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => SemanticRole::Heading,
            "span" | "p" | "label" | "b" | "strong" | "em" | "code" => SemanticRole::Label,
            "ul" => SemanticRole::List,
            "li" => SemanticRole::ListItem,
            _ => SemanticRole::GenericContainer,
        }
    }
}

/// Origin of the current focus assignment (`Keyboard` triggers `:focus-visible`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusOrigin {
    #[default]
    Programmatic,
    Pointer,
    Keyboard,
}

pub(crate) fn is_node_text_selectable(node: &ElementNode) -> bool {
    match node.style.paint.user_select {
        UserSelect::None => false,
        UserSelect::Text | UserSelect::All => true,
        UserSelect::Auto => node.role.is_text_editable(),
    }
}
