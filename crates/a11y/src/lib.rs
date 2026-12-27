//! # `krui-a11y`
//!
//! AccessKit semantic tree builder, keyboard focus navigator, and secret-field hygiene (Section 5 & Section 6).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

pub use accesskit;
use accesskit::{Action, Node, NodeId as AkNodeId, Rect, Role, Toggled, Tree, TreeUpdate};
use krui_layout::LayoutRect;

/// Semantic role for a KRui element in the accessibility tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticRole {
    Window,
    GenericContainer,
    Form,
    Heading,
    Label,
    Button,
    TextInput,
    PasswordInput,
    MultilineTextInput,
    Checkbox,
    RadioButton,
    Slider,
    ComboBox,
    List,
    ListItem,
    Canvas,
    Link,
}

impl SemanticRole {
    pub const fn to_accesskit_role(self) -> Role {
        match self {
            Self::Window => Role::Window,
            Self::GenericContainer => Role::GenericContainer,
            Self::Form => Role::Form,
            Self::Heading => Role::Heading,
            Self::Label => Role::Label,
            Self::Button => Role::Button,
            Self::TextInput => Role::TextInput,
            Self::PasswordInput => Role::PasswordInput,
            Self::MultilineTextInput => Role::MultilineTextInput,
            Self::Checkbox => Role::CheckBox,
            Self::RadioButton => Role::RadioButton,
            Self::Slider => Role::Slider,
            Self::ComboBox => Role::ComboBox,
            Self::List => Role::List,
            Self::ListItem => Role::ListItem,
            Self::Canvas => Role::Canvas,
            Self::Link => Role::Link,
        }
    }

    pub const fn is_focusable(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Link
                | Self::TextInput
                | Self::PasswordInput
                | Self::MultilineTextInput
                | Self::Checkbox
                | Self::RadioButton
                | Self::Slider
                | Self::ComboBox
        )
    }

    pub const fn is_text_editable(self) -> bool {
        matches!(
            self,
            Self::TextInput | Self::PasswordInput | Self::MultilineTextInput
        )
    }

    pub const fn is_single_line_input(self) -> bool {
        matches!(self, Self::TextInput | Self::PasswordInput)
    }
}

/// Origin of an [`A11yNodeDescriptor::label`] string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelOrigin {
    /// Derived from element text, value, or link URL.
    #[default]
    Fallback,
    /// Explicitly supplied via author `aria-label`.
    ExplicitAria,
}

/// Whether a node can receive keyboard focus in AccessKit traversal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focusability {
    #[default]
    NotFocusable,
    Focusable,
}

/// Input descriptor for building a single AccessKit node.
#[derive(Clone, Debug)]
pub struct A11yNodeDescriptor {
    pub id: u64,
    pub role: SemanticRole,
    pub label: Option<String>,
    pub value: Option<String>,
    /// Optional hyperlink URL exposed on `SemanticRole::Link` nodes.
    pub url: Option<String>,
    /// Whether `label` came from an explicit author `aria-label` rather than fallback text/value.
    pub label_origin: LabelOrigin,
    /// When `true` (or when `role == SemanticRole::PasswordInput`), the exported AccessKit
    /// node masks its value (`"••••••••"`) and never exposes raw secret text to external processes (Section 6).
    pub is_secret: bool,
    /// When `true`, the control is excluded from `Tab` / `Shift+Tab` traversal and marked disabled in AccessKit.
    pub is_disabled: bool,
    /// Whether the node can receive keyboard focus (role focusability or explicit focus listener).
    pub focusability: Focusability,
    /// Optional checked state for `Checkbox` / `RadioButton` controls.
    pub is_checked: Option<bool>,
    pub bounds: LayoutRect,
    pub children: Vec<u64>,
}

/// Manages keyboard focus navigation (`Tab` / `Shift+Tab`) and builds `accesskit::TreeUpdate` snapshots.
#[derive(Clone, Debug, Default)]
pub struct AccessibilityEngine {
    focusable_order: Vec<u64>,
    focusable_set: std::collections::HashSet<u64>,
    focused_id: Option<u64>,
}

impl AccessibilityEngine {
    pub const ROOT_A11Y_ID: u64 = 1;
    pub const MASKED_SECRET_PLACEHOLDER: &'static str = "••••••••";

    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a focusable node ID in the tab order at node creation time.
    pub fn register_focusable(&mut self, node_id: u64) {
        if self.focusable_set.insert(node_id) {
            self.focusable_order.push(node_id);
        }
    }

    /// Replaces the current `Tab` / `Shift+Tab` focusable traversal order with `order`.
    pub fn sync_focusable_order(&mut self, order: Vec<u64>) {
        self.focusable_set.clear();
        self.focusable_order = order
            .into_iter()
            .filter(|&id| self.focusable_set.insert(id))
            .collect();
    }

    /// Unregisters a focusable node ID when it is unmounted from the view tree.
    pub fn unregister_focusable(&mut self, node_id: u64) {
        if self.focusable_set.remove(&node_id) {
            self.focusable_order.retain(|&id| id != node_id);
        }
        if self.focused_id == Some(node_id) {
            self.focused_id = None;
        }
    }

    /// Returns the currently focused node ID, if any.
    pub fn focused_id(&self) -> Option<u64> {
        self.focused_id
    }

    /// Explicitly sets keyboard focus to `node_id`.
    pub fn set_focus(&mut self, node_id: Option<u64>) {
        self.focused_id = node_id;
    }

    /// Advances keyboard focus to the next focusable widget (`Tab`).
    pub fn focus_next(&mut self) -> Option<u64> {
        if self.focusable_order.is_empty() {
            self.focused_id = None;
            return None;
        }
        let next_idx = match self
            .focused_id
            .and_then(|id| self.focusable_order.iter().position(|&x| x == id))
        {
            Some(idx) => (idx + 1) % self.focusable_order.len(),
            None => 0,
        };
        let next_id = self.focusable_order[next_idx];
        self.focused_id = Some(next_id);
        Some(next_id)
    }

    /// Moves keyboard focus to the previous focusable widget (`Shift+Tab`).
    pub fn focus_previous(&mut self) -> Option<u64> {
        if self.focusable_order.is_empty() {
            self.focused_id = None;
            return None;
        }
        let prev_idx = match self
            .focused_id
            .and_then(|id| self.focusable_order.iter().position(|&x| x == id))
        {
            Some(0) | None => self.focusable_order.len() - 1,
            Some(idx) => idx - 1,
        };
        let prev_id = self.focusable_order[prev_idx];
        self.focused_id = Some(prev_id);
        Some(prev_id)
    }

    /// Builds an `accesskit::TreeUpdate` from the current view descriptors while enforcing
    /// Section 6 secret/password masking.
    pub fn build_tree_update(
        &mut self,
        descriptors: &[A11yNodeDescriptor],
        root_id: u64,
    ) -> TreeUpdate {
        self.focusable_order.clear();
        self.focusable_set.clear();
        let mut nodes = Vec::with_capacity(descriptors.len());

        let live_ids: std::collections::HashSet<u64> = descriptors.iter().map(|d| d.id).collect();
        for desc in descriptors {
            if desc.focusability == Focusability::Focusable
                && !desc.is_disabled
                && self.focusable_set.insert(desc.id)
            {
                self.focusable_order.push(desc.id);
            }
            nodes.push((AkNodeId(desc.id), Self::build_single_node(desc, &live_ids)));
        }

        let focus_ak_id = self
            .focused_id
            .filter(|id| self.focusable_set.contains(id))
            .unwrap_or(root_id);
        self.focused_id = self.focused_id.filter(|id| self.focusable_set.contains(id));

        TreeUpdate {
            nodes,
            tree: Some(Tree::new(AkNodeId(root_id))),
            focus: AkNodeId(focus_ak_id),
        }
    }

    fn build_single_node(
        desc: &A11yNodeDescriptor,
        live_ids: &std::collections::HashSet<u64>,
    ) -> Node {
        let mut node = Node::new(desc.role.to_accesskit_role());
        let finite_or_zero = |v: f32| if v.is_finite() { v } else { 0.0 };
        let bx = finite_or_zero(desc.bounds.x);
        let by = finite_or_zero(desc.bounds.y);
        let bw = finite_or_zero(desc.bounds.width).max(0.0);
        let bh = finite_or_zero(desc.bounds.height).max(0.0);
        node.set_bounds(Rect {
            x0: f64::from(bx),
            y0: f64::from(by),
            x1: f64::from(bx) + f64::from(bw),
            y1: f64::from(by) + f64::from(bh),
        });
        let mask = desc.is_secret || desc.role == SemanticRole::PasswordInput;
        if let Some(label) = &desc.label {
            let safe_label = if mask && desc.label_origin != LabelOrigin::ExplicitAria {
                "Password input"
            } else {
                label.as_str()
            };
            node.set_label(safe_label);
        }
        if let Some(val) = &desc.value {
            node.set_value(if mask {
                Self::MASKED_SECRET_PLACEHOLDER
            } else {
                val.as_str()
            });
        }
        if let Some(url) = &desc.url {
            if !mask && !url.is_empty() {
                node.set_url(url.as_str());
            }
        }
        if let Some(checked) = desc.is_checked {
            node.set_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            });
        }
        if desc.is_disabled {
            node.set_disabled();
        } else {
            Self::attach_node_actions(&mut node, desc);
        }
        node.set_children(
            desc.children
                .iter()
                .filter(|cid| live_ids.contains(cid))
                .map(|&cid| AkNodeId(cid))
                .collect::<Vec<_>>(),
        );
        node
    }

    fn attach_node_actions(node: &mut Node, desc: &A11yNodeDescriptor) {
        if desc.focusability == Focusability::Focusable {
            node.add_action(Action::Focus);
        }
        if matches!(
            desc.role,
            SemanticRole::Button
                | SemanticRole::Link
                | SemanticRole::Checkbox
                | SemanticRole::RadioButton
                | SemanticRole::ComboBox
        ) {
            node.add_action(Action::Click);
        }
        if desc.role.is_text_editable() || desc.role == SemanticRole::Slider {
            node.add_action(Action::SetValue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_descriptor(
        id: u64,
        role: SemanticRole,
        label: Option<&str>,
        value: Option<&str>,
        is_secret: bool,
        children: Vec<u64>,
    ) -> A11yNodeDescriptor {
        A11yNodeDescriptor {
            id,
            role,
            label: label.map(str::to_string),
            value: value.map(str::to_string),
            url: None,
            label_origin: LabelOrigin::Fallback,
            is_secret,
            is_disabled: false,
            focusability: if role.is_focusable() {
                Focusability::Focusable
            } else {
                Focusability::NotFocusable
            },
            is_checked: None,
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 36.0,
            },
            children,
        }
    }

    #[test]
    fn masks_secret_and_password_fields_in_accesskit_tree() {
        let mut engine = AccessibilityEngine::new();
        let descriptors = vec![
            test_descriptor(
                1,
                SemanticRole::Window,
                Some("Main Window"),
                None,
                false,
                vec![2, 3],
            ),
            A11yNodeDescriptor {
                label_origin: LabelOrigin::ExplicitAria,
                ..test_descriptor(
                    2,
                    SemanticRole::PasswordInput,
                    Some("현재 비밀번호"),
                    Some("super_secret_hunter2"),
                    true,
                    vec![],
                )
            },
            test_descriptor(3, SemanticRole::Button, Some("로그인"), None, false, vec![]),
            test_descriptor(
                4,
                SemanticRole::PasswordInput,
                Some("API Key: sk-live-999"),
                None,
                true,
                vec![],
            ),
            test_descriptor(
                5,
                SemanticRole::PasswordInput,
                Some("PIN: 1234"),
                Some("1234"),
                true,
                vec![],
            ),
        ];

        let update = engine.build_tree_update(&descriptors, 1);
        let (_, pwd_node) = &update.nodes[1];
        assert_eq!(
            pwd_node.value(),
            Some(AccessibilityEngine::MASKED_SECRET_PLACEHOLDER)
        );
        assert_eq!(pwd_node.label(), Some("현재 비밀번호"));
        assert_ne!(pwd_node.label(), Some("super_secret_hunter2"));

        let (_, leaked_no_val) = &update.nodes[3];
        assert_eq!(leaked_no_val.label(), Some("Password input"));
        let (_, leaked_embedded) = &update.nodes[4];
        assert_eq!(leaked_embedded.label(), Some("Password input"));
        assert_eq!(
            leaked_embedded.value(),
            Some(AccessibilityEngine::MASKED_SECRET_PLACEHOLDER)
        );

        assert_eq!(engine.focus_next(), Some(2));
        assert_eq!(engine.focus_next(), Some(3));
        assert_eq!(engine.focus_next(), Some(4));
        assert_eq!(engine.focus_next(), Some(5));
        assert_eq!(engine.focus_next(), Some(2));
        assert_eq!(engine.focus_previous(), Some(5));
    }

    #[test]
    fn masks_empty_value_secret_label_and_sanitizes_non_finite_bounds() {
        let mut engine = AccessibilityEngine::new();
        let extra_descs = vec![
            test_descriptor(1, SemanticRole::Window, Some("W"), None, false, vec![2, 3]),
            test_descriptor(
                2,
                SemanticRole::PasswordInput,
                Some("sk-live-999"),
                Some(""),
                true,
                vec![],
            ),
            A11yNodeDescriptor {
                id: 3,
                role: SemanticRole::PasswordInput,
                label: Some("현재 비밀번호".to_string()),
                value: None,
                url: None,
                label_origin: LabelOrigin::ExplicitAria,
                is_secret: true,
                is_disabled: false,
                focusability: Focusability::Focusable,
                is_checked: None,
                bounds: LayoutRect {
                    x: f32::NAN,
                    y: f32::INFINITY,
                    width: f32::NAN,
                    height: -5.0,
                },
                children: vec![],
            },
        ];
        let extra = engine.build_tree_update(&extra_descs, 1);
        assert_eq!(extra.nodes[1].1.label(), Some("Password input"));
        assert_eq!(extra.nodes[2].1.label(), Some("현재 비밀번호"));
        let sanitized = extra.nodes[2].1.bounds().expect("sanitized bounds");
        assert_eq!(
            (sanitized.x0, sanitized.y0, sanitized.x1, sanitized.y1),
            (0.0, 0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn build_tree_update_syncs_focusable_set_and_explicit_password_label_has_no_side_channel() {
        let mut engine = AccessibilityEngine::new();
        engine.register_focusable(99);
        let descs = vec![
            test_descriptor(1, SemanticRole::Window, Some("W"), None, false, vec![2]),
            A11yNodeDescriptor {
                id: 2,
                role: SemanticRole::PasswordInput,
                label: Some("Password".to_string()),
                value: Some("P".to_string()),
                url: None,
                label_origin: LabelOrigin::ExplicitAria,
                is_secret: true,
                is_disabled: false,
                focusability: Focusability::Focusable,
                is_checked: None,
                bounds: LayoutRect::default(),
                children: vec![],
            },
        ];
        let update = engine.build_tree_update(&descs, 1);
        assert_eq!(update.nodes[1].1.label(), Some("Password"));
        engine.register_focusable(99);
        assert_eq!(engine.focus_next(), Some(2));
        assert_eq!(engine.focus_next(), Some(99));
        engine.unregister_focusable(2);
        assert_eq!(engine.focus_next(), Some(99));
    }

    #[test]
    fn build_tree_update_preserves_focus_on_is_focusable_non_control_node() {
        let mut engine = AccessibilityEngine::new();
        let descs = vec![
            test_descriptor(1, SemanticRole::Window, Some("W"), None, false, vec![2]),
            A11yNodeDescriptor {
                focusability: Focusability::Focusable,
                ..test_descriptor(
                    2,
                    SemanticRole::GenericContainer,
                    Some("Card"),
                    None,
                    false,
                    vec![],
                )
            },
        ];
        engine.set_focus(Some(2));
        let update = engine.build_tree_update(&descs, 1);
        assert_eq!(update.focus.0, 2);
        assert_eq!(engine.focused_id(), Some(2));
        assert!(update.nodes[1].1.supports_action(Action::Focus));
    }

    #[test]
    fn bounds_widen_before_add_and_combobox_omits_set_value() {
        let mut engine = AccessibilityEngine::new();
        let descs = vec![
            test_descriptor(1, SemanticRole::Window, Some("W"), None, false, vec![2]),
            A11yNodeDescriptor {
                bounds: LayoutRect {
                    x: f32::MAX,
                    y: f32::MAX,
                    width: f32::MAX,
                    height: f32::MAX,
                },
                ..test_descriptor(2, SemanticRole::ComboBox, Some("Pick"), None, false, vec![])
            },
        ];
        let update = engine.build_tree_update(&descs, 1);
        let node = &update.nodes[1].1;
        let rect = node.bounds().expect("bounds");
        assert!(rect.x1.is_finite() && rect.y1.is_finite());
        assert!(!node.supports_action(Action::SetValue));
    }

    #[test]
    fn sync_focusable_order_deduplicates_without_tab_trap() {
        let mut engine = AccessibilityEngine::new();
        engine.sync_focusable_order(vec![10, 10, 20]);
        engine.set_focus(Some(10));
        assert_eq!(engine.focus_next(), Some(20));
        assert_eq!(engine.focus_next(), Some(10));
    }
}
