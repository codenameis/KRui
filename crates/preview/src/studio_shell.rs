//! Serializable studio snapshot types, field parsing, and pure-KRui inspector shell registry.

use crate::inspector::{inspect_registry_actions, inspect_registry_fields, InspectorNodeMeta};
use crate::studio_artboard::{ArtboardPreset, ArtboardViewport, DiagnosticBannerState};
use crate::studio_inspector::{SelectedNodeDetail, StudioInspectorState, VisualTreeRow};
use krui_core::registry::{FieldRole, FieldValueKind};
use krui_core::{CallError, DynCommand, DynSignal, Registry, Value, ViewTree};
use krui_signals::Signal;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

/// Reload strategy selected by [`StudioSession::reload_source`](crate::studio_session::StudioSession::reload_source).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StudioReloadKind {
    /// Swapped Stylo author stylesheets in place without unmounting DOM nodes.
    CssFastPatch,
    /// Atomically re-mounted DOM hierarchy while preserving widget input/scroll state.
    FullRemount,
}

/// Serialized reactive field row sent from studio state panel to UI shells / VS Code webview.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioFieldSnapshot {
    /// Field path (e.g. `"count"`, `"vm.title"`).
    pub name: String,
    /// Binding role (`"signal"`, `"computed"`, `"prop"`, `"nested"`, `"callback"`, `"plain"`).
    pub role: String,
    /// Value category (`"bool"`, `"int"`, `"float"`, `"string"`, `"list"`, `"record"`, etc.).
    pub kind: String,
    /// Whether the field accepts live edits from the Studio panel.
    pub writable: bool,
    /// Current rendered string preview of the value.
    pub value_display: String,
    /// Element count when `kind == "list"`.
    pub list_len: Option<usize>,
}

/// Complete studio snapshot streamed to VS Code panel or bound into pure KRui studio shells.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioSnapshot {
    /// Current artboard preset, dimensions, zoom, pan, and isolated component name.
    pub artboard: ArtboardViewport,
    /// Top-level `<component name="...">` declarations available for isolation preview.
    pub available_components: Vec<String>,
    /// Active non-destructive error banner when last edit failed to compile/validate.
    pub diagnostic: Option<DiagnosticBannerState>,
    /// Whether canvas hover/click element pick mode is active.
    pub pick_mode: bool,
    /// Visual DOM/component tree synchronized with selection & hover.
    pub visual_tree: Vec<VisualTreeRow>,
    /// Selected node box-model, source span, component scope, binding paths, and computed styles.
    pub selected: Option<SelectedNodeDetail>,
    /// Inspectable state holder / synthetic registry fields.
    pub fields: Vec<StudioFieldSnapshot>,
    /// Callable zero-arg action/command names.
    pub actions: Vec<String>,
    /// Cumulative successful hot-reloads.
    pub reload_count: u64,
    /// Cumulative in-place CSS fast-patches.
    pub style_patch_count: u64,
    /// `true` when backed by auto-synthesized `SyntheticRegistry`; `false` for live Rust state holders.
    pub is_synthetic: bool,
}

/// Builds a serializable [`StudioSnapshot`] from arbitrary live `ViewTree` + `Registry` state.
#[expect(
    clippy::too_many_arguments,
    reason = "Stateless snapshot assembly shares studio components cleanly between StudioSession and EmbeddedPanelDriver"
)]
#[must_use]
pub fn build_studio_snapshot(
    tree: &ViewTree,
    registry: &dyn Registry,
    doc_meta: &[InspectorNodeMeta],
    inspector: &StudioInspectorState,
    artboard: &ArtboardViewport,
    diagnostic: Option<DiagnosticBannerState>,
    available_components: Vec<String>,
    counters: (u64, u64, bool),
) -> StudioSnapshot {
    let fields = collect_field_snapshots(registry);
    let actions = inspect_registry_actions(registry)
        .into_iter()
        .map(|a| a.name)
        .collect();
    let inspected_nodes = tree.inspect_nodes();
    StudioSnapshot {
        artboard: artboard.clone(),
        available_components,
        diagnostic,
        pick_mode: inspector.pick_mode,
        visual_tree: inspector.build_visual_tree_from_nodes(&inspected_nodes, doc_meta),
        selected: inspector.selected_detail_from_nodes(&inspected_nodes, doc_meta),
        fields,
        actions,
        reload_count: counters.0,
        style_patch_count: counters.1,
        is_synthetic: counters.2,
    }
}

/// Collects serializable field descriptors plus live formatted values from `registry`.
#[must_use]
pub fn collect_field_snapshots(registry: &dyn Registry) -> Vec<StudioFieldSnapshot> {
    inspect_registry_fields(registry)
        .into_iter()
        .map(|meta| {
            let current = registry.get(&meta.name);
            let list_len = match &current {
                Some(Value::List(items)) => Some(items.len()),
                _ => None,
            };
            StudioFieldSnapshot {
                name: meta.name,
                role: role_slug(meta.role).to_string(),
                kind: kind_slug(meta.value_kind).to_string(),
                writable: meta.writable,
                value_display: current.map_or_else(String::new, |v| v.to_string()),
                list_len,
            }
        })
        .collect()
}

/// Parses a studio field input `(kind, raw)` into a typed runtime [`Value`].
pub fn parse_studio_field_value(kind: &str, raw: &str) -> Result<Value, String> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "bool" => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "off" => Ok(Value::Bool(false)),
            _ => Err(format!("Invalid boolean `{raw}`")),
        },
        "int" => raw
            .trim()
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|_| format!("Invalid integer `{raw}`")),
        "float" => {
            let parsed = raw
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("Invalid float `{raw}`"))?;
            if !parsed.is_finite() {
                return Err("Non-finite float value rejected".to_string());
            }
            Ok(Value::Float(parsed))
        }
        "string" | "str" => Ok(Value::Str(raw.to_string())),
        other => Err(format!("Unsupported editable field kind `{other}`")),
    }
}

/// Pure-KRui `Registry` exposing studio inspector/artboard signals for native `.krui` studio UI shells.
#[derive(Clone)]
pub struct StudioInspectorShellRegistry {
    preset: Signal<String>,
    width: Signal<i32>,
    height: Signal<i32>,
    zoom: Signal<f32>,
    selected_tag: Signal<String>,
    selected_source: Signal<String>,
    has_error: Signal<bool>,
    error_text: Signal<String>,
    node_count: Signal<i32>,
    reload_count: Signal<i32>,
}

impl Default for StudioInspectorShellRegistry {
    fn default() -> Self {
        Self {
            preset: Signal::new(ArtboardPreset::default().slug()),
            width: Signal::new(1280),
            height: Signal::new(800),
            zoom: Signal::new(1.0),
            selected_tag: Signal::new("none".to_string()),
            selected_source: Signal::new("-".to_string()),
            has_error: Signal::new(false),
            error_text: Signal::new(String::new()),
            node_count: Signal::new(0),
            reload_count: Signal::new(0),
        }
    }
}

impl StudioInspectorShellRegistry {
    /// Pushes updated [`StudioSnapshot`] metrics into reactive signals for any pure `.krui` studio shell.
    pub fn sync_from_snapshot(&self, snap: &StudioSnapshot) {
        self.preset.set(snap.artboard.preset.slug());
        self.width.set(snap.artboard.width as i32);
        self.height.set(snap.artboard.height as i32);
        self.zoom.set(snap.artboard.zoom);
        if let Some(sel) = &snap.selected {
            self.selected_tag.set(sel.tag.clone());
            self.selected_source
                .set(format!("{}:{}", sel.source_line, sel.source_column));
        } else {
            self.selected_tag.set("none".to_string());
            self.selected_source.set("-".to_string());
        }
        if let Some(err) = &snap.diagnostic {
            self.has_error.set(true);
            self.error_text.set(err.summary_line());
        } else {
            self.has_error.set(false);
            self.error_text.set(String::new());
        }
        self.node_count.set(snap.visual_tree.len() as i32);
        self.reload_count.set(snap.reload_count as i32);
    }
}

impl Registry for StudioInspectorShellRegistry {
    fn get(&self, path: &str) -> Option<Value> {
        let leaf = path.trim().strip_prefix("studio.").unwrap_or(path.trim());
        match leaf {
            "preset" => Some(Value::Str(self.preset.get())),
            "width" => Some(Value::Int(i64::from(self.width.get()))),
            "height" => Some(Value::Int(i64::from(self.height.get()))),
            "zoom" => Some(Value::Float(f64::from(self.zoom.get()))),
            "selected_tag" => Some(Value::Str(self.selected_tag.get())),
            "selected_source" => Some(Value::Str(self.selected_source.get())),
            "has_error" => Some(Value::Bool(self.has_error.get())),
            "error_text" => Some(Value::Str(self.error_text.get())),
            "node_count" => Some(Value::Int(i64::from(self.node_count.get()))),
            "reload_count" => Some(Value::Int(i64::from(self.reload_count.get()))),
            "reset_view" => Some(Value::Command(DynCommand::new(Rc::new(|| {}), None))),
            _ => None,
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let leaf = path.trim().strip_prefix("studio.").unwrap_or(path.trim());
        match leaf {
            "preset" => Some(DynSignal::from_signal(self.preset)),
            "width" => Some(DynSignal::from_signal(self.width)),
            "height" => Some(DynSignal::from_signal(self.height)),
            "zoom" => Some(DynSignal::from_signal(self.zoom)),
            "selected_tag" => Some(DynSignal::from_signal(self.selected_tag)),
            "selected_source" => Some(DynSignal::from_signal(self.selected_source)),
            "has_error" => Some(DynSignal::from_signal(self.has_error)),
            "error_text" => Some(DynSignal::from_signal(self.error_text)),
            "node_count" => Some(DynSignal::from_signal(self.node_count)),
            "reload_count" => Some(DynSignal::from_signal(self.reload_count)),
            _ => None,
        }
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        let leaf = name.trim().strip_prefix("studio.").unwrap_or(name.trim());
        if leaf == "reset_view" {
            self.zoom.set(1.0);
            Ok(Value::Unit)
        } else {
            Err(CallError::UnknownMethod(name.to_string()))
        }
    }
}

const fn role_slug(role: FieldRole) -> &'static str {
    match role {
        FieldRole::Prop => "prop",
        FieldRole::Signal => "signal",
        FieldRole::ReadSignal => "read_signal",
        FieldRole::Computed => "computed",
        FieldRole::AsyncQuery => "async_query",
        FieldRole::AsyncCommand => "async_command",
        FieldRole::AsyncWatch => "async_watch",
        FieldRole::Nested => "nested",
        FieldRole::Callback => "callback",
        FieldRole::Plain => "plain",
    }
}

const fn kind_slug(kind: FieldValueKind) -> &'static str {
    match kind {
        FieldValueKind::Bool => "bool",
        FieldValueKind::Int => "int",
        FieldValueKind::Float => "float",
        FieldValueKind::String => "string",
        FieldValueKind::List => "list",
        FieldValueKind::Record => "record",
        FieldValueKind::Command => "command",
        FieldValueKind::Callback => "callback",
        FieldValueKind::Unknown => "unknown",
    }
}
