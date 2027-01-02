//! Component Workbench modes (`Fit`, `Matrix`, `Context`, `In Host`), auto-fit sizing,
//! caller discovery, and live single-brace usage snippet generation.

use crate::component_contract::{ComponentContract, PropValueKind, strip_literal_quotes};
use crate::eval_state::{PreviewStateStore, PreviewValue};
use crate::mounter::{
    MountOptions, MountedPreview, PendingBindMutation, PreviewNodeMeta, StandaloneMountArgs,
    compile_and_mount, load_root_inputs, mount_standalone_loaded,
};
use crate::panel_wire::PreviewDiagnostic;
use crate::workspace_index::{
    VirtualBufferMap, find_enclosing_crate_root, normalize_path_key, read_with_virtual,
};
use krui_core::ViewTree;
use krui_ui_types::NodeId;
use krui_widgets::themes::BuiltInTheme;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const OVERLAY_COMPONENTS: &[&str] = &[
    "ui-dialog-host",
    "ui-sheet-host",
    "m3-snackbar",
    "m3e-snackbar-host",
    "lg-popover",
    "tw-command-palette",
];
const MAX_MATRIX_CELLS: usize = 16;
const MAX_UNION_AXES: usize = 6;
const MAX_HOST_CALLERS: usize = 20;

/// Surrounding UI context wrapper used in [`WorkbenchMode::ContextShell`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextShellKind {
    Card,
    Form,
    Toolbar,
}

impl ContextShellKind {
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Form => "form",
            Self::Toolbar => "toolbar",
        }
    }
}

/// Active Live Preview Component Workbench display mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkbenchMode {
    #[default]
    FullPage,
    ComponentFit,
    VariantMatrix,
    ContextShell(ContextShellKind),
    HostPage,
}

impl WorkbenchMode {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full-page" | "full" => Some(Self::FullPage),
            "fit" | "component-fit" => Some(Self::ComponentFit),
            "matrix" | "variant-matrix" => Some(Self::VariantMatrix),
            "card" | "context-card" => Some(Self::ContextShell(ContextShellKind::Card)),
            "form" | "context-form" => Some(Self::ContextShell(ContextShellKind::Form)),
            "toolbar" | "context-toolbar" => Some(Self::ContextShell(ContextShellKind::Toolbar)),
            "host" | "in-host" => Some(Self::HostPage),
            _ => None,
        }
    }

    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::FullPage => "full-page",
            Self::ComponentFit => "fit",
            Self::VariantMatrix => "matrix",
            Self::ContextShell(ContextShellKind::Card) => "card",
            Self::ContextShell(ContextShellKind::Form) => "form",
            Self::ContextShell(ContextShellKind::Toolbar) => "toolbar",
            Self::HostPage => "host",
        }
    }
}

/// Whether `VariantMatrix` renders one active theme or side-by-side Light/Dark columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatrixThemeSplit {
    #[default]
    Single,
    LightDark,
}

/// Real caller page referencing the currently previewed component (`In Host` dropdown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostCallerInfo {
    pub file: String,
    pub label: String,
    pub tag: String,
}

/// Runtime workbench state kept inside `ViewportPrefs`.
#[derive(Clone, Debug, Default)]
pub struct WorkbenchState {
    pub mode: WorkbenchMode,
    pub container_width: Option<u32>,
    pub theme_split: MatrixThemeSplit,
    pub active_host: Option<String>,
    pub hosts: Vec<HostCallerInfo>,
    pub measured_size: (u32, u32),
    pub is_standalone: bool,
    pub component_tag: Option<String>,
    pub contract: Option<ComponentContract>,
}

/// JSON-serializable workbench snapshot emitted inside `studioSync.workbench`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkbenchSnapshot {
    pub mode: String,
    pub is_standalone: bool,
    pub component_tag: Option<String>,
    pub measured_width: u32,
    pub measured_height: u32,
    pub container_width: Option<u32>,
    pub theme_split: bool,
    pub hosts: Vec<HostCallerInfo>,
    pub active_host: Option<String>,
    pub usage_snippet: String,
}

impl WorkbenchState {
    /// Produces the wire snapshot matching current live `PreviewStateStore` values.
    #[must_use]
    pub fn snapshot(&self, store: &PreviewStateStore) -> WorkbenchSnapshot {
        let tag = self.component_tag.as_deref().unwrap_or("component");
        WorkbenchSnapshot {
            mode: self.mode.slug().to_string(),
            is_standalone: self.is_standalone,
            component_tag: self.component_tag.clone(),
            measured_width: self.measured_size.0,
            measured_height: self.measured_size.1,
            container_width: self.container_width,
            theme_split: self.theme_split == MatrixThemeSplit::LightDark,
            hosts: self.hosts.clone(),
            active_host: self.active_host.clone(),
            usage_snippet: build_usage_snippet(self.contract.as_ref(), store, tag),
        }
    }
}

/// Measures a standalone widget's natural snug artboard size with generous margin.
#[must_use]
pub fn measure_component_fit(
    tree: &mut ViewTree,
    widget_root: Option<NodeId>,
    tag: &str,
    container_width: Option<u32>,
) -> (u32, u32) {
    let probe_w = container_width.unwrap_or(960).clamp(160, 1280);
    let _ = tree.drain_cold_idle();
    drop(tree.build_paint_scene(probe_w, 720));
    if OVERLAY_COMPONENTS.contains(&tag) {
        return (640, 440);
    }
    let Some(rect) = widget_root.and_then(|id| tree.node_layout(id)) else {
        return (640, 440);
    };
    if !rect.width.is_finite() || !rect.height.is_finite() || rect.width < 4.0 || rect.height < 4.0
    {
        return (640, 440);
    }
    let w = container_width
        .map_or(rect.width + 64.0, |cw| cw as f32 + 64.0)
        .round()
        .clamp(220.0, 1280.0) as u32;
    let h = (rect.height + 64.0).round().clamp(120.0, 720.0) as u32;
    (w, h)
}

/// Builds a copy-ready single-brace `.htmlx` usage snippet reflecting live state values.
#[must_use]
pub fn build_usage_snippet(
    contract: Option<&ComponentContract>,
    store: &PreviewStateStore,
    fallback_tag: &str,
) -> String {
    let Some(c) = contract else {
        return format!("<{fallback_tag} />");
    };
    let mut attrs = Vec::new();
    for p in &c.props {
        let Some(val) = store.value_at(&p.field_name) else {
            continue;
        };
        let disp = val.to_display_string();
        let def_stripped = p
            .default_literal
            .as_deref()
            .and_then(|d| strip_literal_quotes(d).or(Some(d)));
        if def_stripped == Some(disp.as_str()) && p.two_way_emit.is_none() {
            continue;
        }
        if matches!(p.value_kind, PropValueKind::Bool)
            && p.default_literal.is_none()
            && p.two_way_emit.is_none()
            && (disp.is_empty() || disp == "false")
        {
            continue;
        }
        if p.accepts_static_str && p.two_way_emit.is_none() {
            if !disp.is_empty() {
                let escaped = disp
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', " ")
                    .replace('\r', "");
                attrs.push(format!("{}=\"{escaped}\"", p.kebab_name));
            }
        } else if p.two_way_emit.is_some() || matches!(p.value_kind, PropValueKind::Other) {
            attrs.push(format!("{}={{{}}}", p.kebab_name, p.field_name));
        } else {
            attrs.push(format!("{}={{{disp}}}", p.kebab_name));
        }
    }
    if let Some(ev) = c.emits.first() {
        attrs.push(format!("@{}={{on_{}}}", ev.kebab_name, ev.field_name));
    }
    let tail = if attrs.is_empty() {
        String::new()
    } else {
        format!(" {}", attrs.join(" "))
    };
    if c.has_default_slot || !c.named_slots.is_empty() {
        format!("<{}{tail}></{}>", c.kebab_tag, c.kebab_tag)
    } else {
        format!("<{}{tail} />", c.kebab_tag)
    }
}

/// Scans the enclosing crate and `apps/showcase/src` for real `.htmlx` callers of `<kebab_tag`.
#[must_use]
pub fn find_component_callers(
    target_htmlx: &Path,
    kebab_tag: &str,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> Vec<HostCallerInfo> {
    let needle = format!("<{kebab_tag}");
    let target_key = normalize_path_key(target_htmlx);
    let mut seen_dirs = BTreeSet::new();
    let mut dirs = Vec::new();
    if let Some(parent) = target_htmlx.parent()
        && let Some(cr) = find_enclosing_crate_root(parent, workspace_root)
    {
        let src = cr.join("src");
        if seen_dirs.insert(normalize_path_key(&src)) {
            dirs.push(src);
        }
    }
    let showcase_src = workspace_root.join("apps/showcase/src");
    if showcase_src.is_dir() && seen_dirs.insert(normalize_path_key(&showcase_src)) {
        dirs.push(showcase_src);
    }
    let mut files = Vec::new();
    for dir in dirs {
        collect_htmlx(&dir, 0, &mut files);
    }
    let mut out = Vec::new();
    for path in files {
        if out.len() >= MAX_HOST_CALLERS {
            break;
        }
        let norm = normalize_path_key(&path);
        if norm == target_key {
            continue;
        }
        let Ok(src) = read_with_virtual(&path, vbufs) else {
            continue;
        };
        if contains_tag_usage(&src, &needle) {
            let label = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("host")
                .to_string();
            out.push(HostCallerInfo {
                file: path.to_string_lossy().to_string(),
                label,
                tag: kebab_tag.to_string(),
            });
        }
    }
    out
}

/// Plans `(label, prop_overrides)` cells for `VariantMatrix` mode (capped at 16 cells).
#[must_use]
pub fn plan_matrix_cells(
    contract: Option<&ComponentContract>,
) -> Vec<(String, BTreeMap<String, PreviewValue>)> {
    let Some(c) = contract else {
        return vec![("default".to_string(), BTreeMap::new())];
    };
    let union_prop = c.props.iter().find_map(|p| match &p.value_kind {
        PropValueKind::StringUnion { literals, .. } if !literals.is_empty() => Some((
            p.field_name.clone(),
            literals
                .iter()
                .take(MAX_UNION_AXES)
                .cloned()
                .collect::<Vec<_>>(),
        )),
        _ => None,
    });
    let bool_prop = c
        .props
        .iter()
        .find(|p| {
            matches!(p.value_kind, PropValueKind::Bool)
                && matches!(
                    p.field_name.as_str(),
                    "disabled" | "checked" | "open" | "active" | "indeterminate"
                )
        })
        .or_else(|| {
            c.props
                .iter()
                .find(|p| matches!(p.value_kind, PropValueKind::Bool))
        });

    let mut cells = Vec::new();
    match (union_prop, bool_prop) {
        (Some((u_name, lits)), Some(b_prop)) => {
            for lit in &lits {
                for state in [false, true] {
                    if cells.len() >= MAX_MATRIX_CELLS {
                        return cells;
                    }
                    let mut map = BTreeMap::new();
                    map.insert(u_name.clone(), PreviewValue::Str(lit.clone()));
                    if u_name == "variant" && lit == "icon" {
                        map.insert("label".to_string(), PreviewValue::Str(String::new()));
                        map.insert("icon".to_string(), PreviewValue::Str("star".to_string()));
                    }
                    map.insert(b_prop.field_name.clone(), PreviewValue::Bool(state));
                    let lbl = if state {
                        format!("{lit} · {}", b_prop.kebab_name)
                    } else {
                        lit.clone()
                    };
                    cells.push((lbl, map));
                }
            }
        }
        (Some((u_name, lits)), None) => {
            for lit in &lits {
                let mut map = BTreeMap::new();
                map.insert(u_name.clone(), PreviewValue::Str(lit.clone()));
                if u_name == "variant" && lit == "icon" {
                    map.insert("label".to_string(), PreviewValue::Str(String::new()));
                    map.insert("icon".to_string(), PreviewValue::Str("star".to_string()));
                }
                cells.push((lit.clone(), map));
            }
        }
        (None, Some(b_prop)) => {
            for state in [false, true] {
                let mut map = BTreeMap::new();
                map.insert(b_prop.field_name.clone(), PreviewValue::Bool(state));
                cells.push((format!("{}={state}", b_prop.kebab_name), map));
            }
        }
        (None, None) => cells.push(("default".to_string(), BTreeMap::new())),
    }
    cells
}

/// Result of rebuilding a `VariantMatrix` or `ContextShell` workbench tree.
pub(crate) struct WorkbenchMountOutput {
    pub(crate) tree: ViewTree,
    pub(crate) stage_root: NodeId,
    pub(crate) node_meta: HashMap<NodeId, PreviewNodeMeta>,
    pub(crate) size: (u32, u32),
}

/// Builds a `VariantMatrix` or `ContextShell` tree and attaches author + workbench stylesheets.
pub(crate) fn mount_styled_workbench_view(
    ctx: &WorkbenchBuildCtx<'_>,
    mode: WorkbenchMode,
    split: MatrixThemeSplit,
    scheme_pref: krui_style::ColorSchemePreference,
    style_ctx: &crate::mounter::StyleCollectCtx<'_>,
) -> Option<WorkbenchMountOutput> {
    let mut next = ViewTree::new();
    next.set_color_scheme_preference(scheme_pref);
    let mut node_meta = HashMap::new();
    let (stage_root, size) = match mode {
        WorkbenchMode::VariantMatrix => {
            build_variant_matrix_tree(&mut next, ctx, split, &mut node_meta).ok()?
        }
        WorkbenchMode::ContextShell(kind) => {
            build_context_shell_tree(&mut next, ctx, kind, &mut node_meta).ok()?
        }
        _ => return None,
    };
    if let Ok(patched) = crate::mounter::collect_stylesheets_only(style_ctx) {
        let refs: Vec<&str> = patched.sheets.iter().map(String::as_str).collect();
        next.replace_author_stylesheets(&refs);
    }
    Some(WorkbenchMountOutput {
        tree: next,
        stage_root,
        node_meta,
        size,
    })
}

/// Result of mounting a real host caller page in [`WorkbenchMode::HostPage`].
pub(crate) struct HostPageMountOutput {
    pub(crate) tree: ViewTree,
    pub(crate) mounted: MountedPreview,
    pub(crate) host_file: String,
}

/// Inputs for [`mount_host_page_view`].
pub(crate) struct HostPageMountArgs<'a> {
    pub(crate) host_file: String,
    pub(crate) vbufs: &'a VirtualBufferMap,
    pub(crate) theme_choice: crate::device_frame::PreviewThemeChoice,
    pub(crate) dark_mode: bool,
    pub(crate) scheme_pref: krui_style::ColorSchemePreference,
    pub(crate) extra_stylesheets: &'a [PathBuf],
    pub(crate) bind_queue: &'a Rc<RefCell<Vec<PendingBindMutation>>>,
}

/// Compiles and mounts the selected caller host page using live virtual buffers.
pub(crate) fn mount_host_page_view(args: &HostPageMountArgs<'_>) -> Option<HostPageMountOutput> {
    let mut next = ViewTree::new();
    next.set_color_scheme_preference(args.scheme_pref);
    let opts = MountOptions {
        theme_choice: args.theme_choice,
        dark_mode: args.dark_mode,
        extra_stylesheets: args.extra_stylesheets,
        state_override: None,
    };
    let (mounted, _) = compile_and_mount(
        &mut next,
        Path::new(&args.host_file),
        args.vbufs,
        &opts,
        args.bind_queue,
    )
    .ok()?;
    Some(HostPageMountOutput {
        tree: next,
        mounted,
        host_file: args.host_file.clone(),
    })
}

/// Re-measures standalone component natural size metadata after a CSS-only hot patch
/// without shrinking or resizing the outer artboard viewport.
pub(crate) fn remeasure_fit_if_needed(
    workbench: &mut WorkbenchState,
    tree: &mut ViewTree,
    widget_root: Option<NodeId>,
) {
    if workbench.is_standalone && workbench.mode == WorkbenchMode::ComponentFit {
        let tag = workbench.component_tag.as_deref().unwrap_or("");
        workbench.measured_size =
            measure_component_fit(tree, widget_root, tag, workbench.container_width);
    }
}

/// Shared inputs for `VariantMatrix` and `ContextShell` tree builders.
pub(crate) struct WorkbenchBuildCtx<'a> {
    pub(crate) target_htmlx: &'a Path,
    pub(crate) vbufs: &'a VirtualBufferMap,
    pub(crate) store: &'a PreviewStateStore,
    pub(crate) contract: Option<&'a ComponentContract>,
    pub(crate) resolved_theme: Option<BuiltInTheme>,
    pub(crate) dark_mode: bool,
    pub(crate) bind_queue: &'a Rc<RefCell<Vec<PendingBindMutation>>>,
}

/// Replaces `tree` contents with a `VariantMatrix` grid (optionally Light/Dark split).
pub(crate) fn build_variant_matrix_tree(
    tree: &mut ViewTree,
    ctx: &WorkbenchBuildCtx<'_>,
    split: MatrixThemeSplit,
    node_meta_out: &mut HashMap<NodeId, PreviewNodeMeta>,
) -> Result<(NodeId, (u32, u32)), PreviewDiagnostic> {
    let loaded = load_root_inputs(ctx.target_htmlx, ctx.vbufs, Some(ctx.store))?;
    let cells = plan_matrix_cells(ctx.contract);
    let root = tree.create_html_element(None, "div");
    let themes: &[bool] = match split {
        MatrixThemeSplit::Single => &[ctx.dark_mode],
        MatrixThemeSplit::LightDark => &[false, true],
    };
    if split == MatrixThemeSplit::LightDark {
        tree.set_element_classes(root, &["krui-wb-split"]);
    }
    let mut single_col = None;
    for (col_idx, &is_dark) in themes.iter().enumerate() {
        let col = tree.create_html_element(Some(root), "div");
        if split == MatrixThemeSplit::Single {
            single_col = Some(col);
        }
        let mut cls = crate::mounter::styles_classes_for_wb(ctx.resolved_theme, is_dark);
        cls.push("krui-wb-matrix");
        tree.set_element_classes(col, &cls);
        for (cell_idx, (lbl, ov)) in cells.iter().enumerate() {
            let cell = tree.create_html_element(Some(col), "div");
            tree.set_element_classes(cell, &["krui-wb-cell"]);
            let title = tree.create_html_element(Some(cell), "span");
            tree.set_element_classes(title, &["krui-wb-cell-label"]);
            tree.set_static_text(title, lbl);
            let prefix = format!("wb:{col_idx}:{cell_idx}");
            let _ = mount_standalone_loaded(
                tree,
                &StandaloneMountArgs {
                    parent: Some(cell),
                    input: &loaded,
                    vbufs: ctx.vbufs,
                    store: ctx.store,
                    prop_overrides: ov,
                    bind_queue: ctx.bind_queue,
                    path_prefix: &prefix,
                },
                node_meta_out,
            )?;
        }
    }
    let size = if split == MatrixThemeSplit::LightDark {
        (1080, 620)
    } else {
        (720, 480)
    };
    Ok((single_col.unwrap_or(root), size))
}

/// Replaces `tree` contents with a `ContextShell` wrapper hosting the standalone component.
pub(crate) fn build_context_shell_tree(
    tree: &mut ViewTree,
    ctx: &WorkbenchBuildCtx<'_>,
    kind: ContextShellKind,
    node_meta_out: &mut HashMap<NodeId, PreviewNodeMeta>,
) -> Result<(NodeId, (u32, u32)), PreviewDiagnostic> {
    let loaded = load_root_inputs(ctx.target_htmlx, ctx.vbufs, Some(ctx.store))?;
    let stage = tree.create_html_element(None, "div");
    let mut cls = crate::mounter::styles_classes_for_wb(ctx.resolved_theme, ctx.dark_mode);
    cls.push("krui-preview-stage-fit");
    tree.set_element_classes(stage, &cls);
    let shell = tree.create_html_element(Some(stage), "div");
    let (shell_cls, title_txt, desc_txt, size) = match kind {
        ContextShellKind::Card => (
            "krui-wb-context-card",
            "Component Card",
            "Preview inside a card container",
            (460, 280),
        ),
        ContextShellKind::Form => (
            "krui-wb-context-form",
            "Settings Form",
            "Label & alignment check",
            (520, 320),
        ),
        ContextShellKind::Toolbar => ("krui-wb-context-toolbar", "Toolbar", "Actions", (720, 180)),
    };
    tree.set_element_classes(shell, &[shell_cls]);
    let heading = tree.create_html_element(Some(shell), "span");
    tree.set_element_classes(heading, &["krui-wb-heading"]);
    tree.set_static_text(heading, title_txt);
    let caption = tree.create_html_element(Some(shell), "span");
    tree.set_element_classes(caption, &["krui-wb-caption"]);
    tree.set_static_text(caption, desc_txt);
    let empty_ov = BTreeMap::new();
    let _ = mount_standalone_loaded(
        tree,
        &StandaloneMountArgs {
            parent: Some(shell),
            input: &loaded,
            vbufs: ctx.vbufs,
            store: ctx.store,
            prop_overrides: &empty_ov,
            bind_queue: ctx.bind_queue,
            path_prefix: "wb:ctx",
        },
        node_meta_out,
    )?;
    Ok((stage, size))
}

/// Inputs for synchronizing [`WorkbenchState`] after mounting a target document.
pub(crate) struct MountSyncArgs<'a> {
    pub(crate) mounted: &'a crate::mounter::MountedPreview,
    pub(crate) target_htmlx: &'a Path,
    pub(crate) vbufs: &'a VirtualBufferMap,
    pub(crate) reset_target: bool,
}

/// Updates workbench metadata, caller list, and natural size measurement without shrinking the artboard.
pub(crate) fn sync_workbench_on_mount(
    workbench: &mut WorkbenchState,
    tree: &mut ViewTree,
    args: &MountSyncArgs<'_>,
) {
    let tag = args
        .mounted
        .mounted_components
        .first()
        .map(|(_, t)| t.clone())
        .unwrap_or_default();
    if args.reset_target {
        workbench.active_host = None;
        workbench.container_width = None;
        workbench.theme_split = MatrixThemeSplit::Single;
        if args.mounted.standalone_stage {
            let ws_root = crate::workspace_index::find_workspace_root(args.target_htmlx);
            workbench.hosts = find_component_callers(args.target_htmlx, &tag, &ws_root, args.vbufs);
            workbench.mode = WorkbenchMode::ComponentFit;
        } else {
            workbench.mode = WorkbenchMode::FullPage;
        }
    }
    workbench.is_standalone = args.mounted.standalone_stage;
    workbench.component_tag = (!tag.is_empty()).then_some(tag.clone());
    workbench.contract = args.mounted.root_contract.clone();
    if args.mounted.standalone_stage && workbench.mode == WorkbenchMode::ComponentFit {
        workbench.measured_size = measure_component_fit(
            tree,
            args.mounted.widget_root,
            &tag,
            workbench.container_width,
        );
    }
}

/// Applies a routed `KeyAction` inside `StudioSession` and returns whether it mutated the tree.
fn contains_tag_usage(src: &str, needle: &str) -> bool {
    let bytes = src.as_bytes();
    let mut from = 0_usize;
    while let Some(rel) = src.get(from..).and_then(|s| s.find(needle)) {
        let end = from + rel + needle.len();
        if bytes
            .get(end)
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/')
        {
            return true;
        }
        from = end;
    }
    false
}

fn collect_htmlx(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let ns = name.to_string_lossy();
        if path.is_dir() {
            if !matches!(ns.as_ref(), "target" | ".git" | "node_modules") {
                collect_htmlx(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("htmlx"))
        {
            out.push(path);
        }
    }
}
