//! Offscreen home-screen widget implementation ([`WidgetSnapshotApp`]) backed by `ViewTree`.

use crate::app_widget::collect_widget_hotspots;
use crate::core_app::ReactiveSessionGuard;
use crate::view_tree::{ElementRoleFlags, NodeId, ViewTree};
use krui_host_api::WidgetSnapshotApp;
use krui_scene::PaintScene;
use krui_signals::{poll_async_tasks, ReactiveSession, Signal};
use krui_style::Color;
use krui_ui_types::{WidgetActionBinding, WidgetHotspot, WidgetRenderConfig};

/// Default widget increment action ID emitted by [`CoreWidgetApp::new_default_counter`].
pub const WIDGET_ACTION_INCREMENT: u32 = 1;
/// Default widget reset action ID emitted by [`CoreWidgetApp::new_default_counter`].
pub const WIDGET_ACTION_RESET: u32 = 2;

const DEFAULT_COUNTER_WIDGET_CSS: &str = r#"
.widget-card {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 12px;
    row-gap: 8px;
    background-color: #f8fafc;
    border: 1px solid #cbd5e1;
    border-radius: 16px;
}
.widget-title {
    font-size: 13px;
    color: #475569;
}
.widget-count {
    font-size: 24px;
    color: #0f172a;
}
.widget-row {
    display: flex;
    flex-direction: row;
    column-gap: 8px;
}
.widget-btn {
    width: 96px;
    height: 36px;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 6px 12px;
    border-radius: 10px;
    font-size: 14px;
}
.widget-btn-primary {
    background-color: #0284c7;
    color: #ffffff;
}
.widget-btn-secondary {
    background-color: #e2e8f0;
    color: #0f172a;
}
@media (prefers-color-scheme: dark) {
    .widget-card {
        background-color: #111827;
        border-color: #334155;
    }
    .widget-title {
        color: #cbd5e1;
    }
    .widget-count {
        color: #f8fafc;
    }
    .widget-btn-primary {
        background-color: #38bdf8;
        color: #0f172a;
    }
    .widget-btn-secondary {
        background-color: #1e293b;
        color: #e2e8f0;
    }
}
"#;

/// Callback invoked when a widget action ID is triggered from the OS home-screen launcher.
pub type WidgetActionHandler = Box<dyn FnMut(u32) -> bool>;

/// Isolated `ViewTree`-backed widget implementation satisfying [`WidgetSnapshotApp`].
///
/// Field declaration order guarantees `tree` drops before `lifecycle` resets the isolated session.
pub struct CoreWidgetApp {
    tree: ViewTree,
    config: WidgetRenderConfig,
    bindings: Vec<WidgetActionBinding>,
    action_handler: Option<WidgetActionHandler>,
    scene: PaintScene,
    lifecycle: ReactiveSessionGuard,
}

impl CoreWidgetApp {
    /// Creates an empty isolated widget app sized to `config`.
    #[must_use]
    pub fn new(config: WidgetRenderConfig) -> Self {
        let session = ReactiveSession::new();
        let (lw, lh) = config.logical_size();
        let tree = session.enter(|| {
            let mut t = ViewTree::new();
            t.set_scale_factor(config.sanitized_scale());
            t.set_system_color_scheme(config.color_scheme);
            let _ = t.sync_viewport_and_media(lw as f32, lh as f32);
            t
        });
        Self {
            tree,
            config,
            bindings: Vec::new(),
            action_handler: None,
            scene: PaintScene::new(lw, lh, Color::TRANSPARENT),
            lifecycle: ReactiveSessionGuard::new(session, true),
        }
    }

    /// Creates the reference counter widget app previously embedded in `krui-android-ffi`.
    #[must_use]
    pub fn new_default_counter(config: WidgetRenderConfig) -> Self {
        let mut app = Self::new(config);
        let count_sig = app.lifecycle.session.enter(|| Signal::new(0_i32));
        let bindings = app.mount_widget(|tree| mount_default_counter_widget(tree, count_sig));
        app.bindings = bindings;
        app.action_handler = Some(Box::new(move |action_id| match action_id {
            WIDGET_ACTION_INCREMENT => {
                count_sig.update(|c| *c = c.saturating_add(1));
                true
            }
            WIDGET_ACTION_RESET => {
                count_sig.set(0);
                true
            }
            _ => false,
        }));
        app
    }

    /// Mounts widget DOM nodes inside this app's isolated [`ReactiveSession`].
    pub fn mount_widget(
        &mut self,
        mount: impl FnOnce(&mut ViewTree) -> Vec<WidgetActionBinding>,
    ) -> Vec<WidgetActionBinding> {
        let tree = &mut self.tree;
        let bindings = self.lifecycle.session.enter(|| mount(tree));
        self.bindings = bindings.clone();
        bindings
    }

    /// Installs a custom action callback overriding default hotspot-center click fallback.
    pub fn set_action_handler(&mut self, handler: WidgetActionHandler) {
        self.action_handler = Some(handler);
    }

    /// Returns a shared reference to the underlying [`ViewTree`].
    #[must_use]
    pub const fn tree(&self) -> &ViewTree {
        &self.tree
    }
}

impl WidgetSnapshotApp for CoreWidgetApp {
    fn resize(&mut self, config: WidgetRenderConfig) {
        self.config = config;
        let (lw, lh) = config.logical_size();
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| {
            tree.set_scale_factor(config.sanitized_scale());
            tree.set_system_color_scheme(config.color_scheme);
            let _ = tree.sync_viewport_and_media(lw as f32, lh as f32);
        });
    }

    fn render_scene(&mut self) -> (&PaintScene, Vec<WidgetHotspot>) {
        let (lw, lh) = self.config.logical_size();
        let tree = &mut self.tree;
        let bindings = &self.bindings;
        let scene = &mut self.scene;
        let hotspots = self.lifecycle.session.enter(|| {
            let _ = poll_async_tasks();
            let _ = tree.sync_viewport_and_media(lw as f32, lh as f32);
            drop(tree.build_paint_scene_with_damage_into(lw, lh, scene));
            collect_widget_hotspots(tree, bindings)
        });
        (&self.scene, hotspots)
    }

    fn dispatch_action(&mut self, action_id: u32) -> bool {
        if let Some(handler) = self.action_handler.as_mut() {
            return self.lifecycle.session.enter(|| handler(action_id));
        }
        let Some(binding) = self.bindings.iter().find(|b| b.action_id == action_id) else {
            return false;
        };
        let node_id = binding.node_id;
        let tree = &mut self.tree;
        self.lifecycle.session.enter(|| {
            let Some(rect) = tree.node_layout(node_id) else {
                return false;
            };
            tree.dispatch_click(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5)
        })
    }
}

fn mount_default_counter_widget(
    tree: &mut ViewTree,
    count_sig: Signal<i32>,
) -> Vec<WidgetActionBinding> {
    tree.set_unstyled(true);
    tree.set_document_stylesheets(&[DEFAULT_COUNTER_WIDGET_CSS]);

    let root = tree.create_element_node(
        None,
        "div",
        Some("widget-root".to_string()),
        None,
        ElementRoleFlags::NONE,
    );
    tree.set_element_classes(root, &["widget-card"]);

    let title = tree.create_element_node(Some(root), "p", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(title, &["widget-title"]);
    tree.set_static_text(title, "KRui Counter Widget");
    let readout = tree.create_element_node(
        Some(root),
        "h2",
        Some("widget-count".to_string()),
        None,
        ElementRoleFlags::NONE,
    );
    tree.set_element_classes(readout, &["widget-count"]);
    tree.bind_dynamic_text(readout, move || format!("Count: {}", count_sig.get()));

    let row = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(row, &["widget-row"]);

    let inc_btn = mount_widget_button(tree, row, &["widget-btn", "widget-btn-primary"], "+1 Count");
    let reset_btn =
        mount_widget_button(tree, row, &["widget-btn", "widget-btn-secondary"], "Reset");
    vec![
        WidgetActionBinding {
            node_id: inc_btn,
            action_id: WIDGET_ACTION_INCREMENT,
        },
        WidgetActionBinding {
            node_id: reset_btn,
            action_id: WIDGET_ACTION_RESET,
        },
    ]
}

fn mount_widget_button(
    tree: &mut ViewTree,
    parent: NodeId,
    classes: &[&str],
    label: &str,
) -> NodeId {
    let nid =
        tree.create_element_node(Some(parent), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_element_classes(nid, classes);
    tree.set_static_text(nid, label);
    nid
}
