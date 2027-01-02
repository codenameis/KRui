//! Runtime `.htmlx` mounter onto `krui-core::ViewTree` with recursive component/slot expansion,
//! CSS scoping, exact `ui-macros` attribute parity, and `PreviewNodeMeta` source-span tracking.

mod loader;
mod styles;
use loader::{CachedTemplate, ComponentLoadCtx, load_cached_component, seed_missing_defaults};
pub(crate) use loader::{RootMountInputs, load_root_inputs, markup_is_unchanged};
pub(crate) use styles::{
    StyleCollectCtx, collect_stylesheets_only, discover_crate_styles,
    preview_stage_classes as styles_classes_for_wb,
};
use styles::{
    build_stage_wrapper, finalize_markup_hash, finalize_stage_root, finalize_stylesheets,
    needs_standalone_stage, preview_stage_classes_fit, record_markup_hash, resolve_auto_theme,
    static_html_tag,
};

use crate::component_contract::ComponentContract;
use crate::device_frame::PreviewThemeChoice;
use crate::eval_state::{
    PreviewStateStore, PreviewValue, derive_control_icon_props, parse_design_prop_value,
};
use crate::panel_wire::PreviewDiagnostic;
use crate::workspace_index::{SiblingRsMeta, VirtualBufferMap, normalize_path_key};
use krui_controls::themes::BuiltInTheme;
use krui_core::ViewTree;
use krui_htmlx_parser::{ComponentIr, ElementIr, Expr, SourceSpan, TemplateNode};
use krui_ui_types::NodeId;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_COMPONENT_DEPTH: usize = 16;
const MAX_EACH_RENDER_COUNT: usize = 64;

/// Mount configuration passed into [`compile_and_mount`].
pub struct MountOptions<'a> {
    pub theme_choice: PreviewThemeChoice,
    pub dark_mode: bool,
    pub extra_stylesheets: &'a [PathBuf],
    pub state_override: Option<&'a PreviewStateStore>,
}

/// Source-location metadata retained outside `ViewTree` for zero overhead in production builds.
#[derive(Clone, Debug)]
pub struct PreviewNodeMeta {
    pub path_key: String,
    pub source_file: PathBuf,
    pub span: SourceSpan,
    pub call_site_file: Option<PathBuf>,
    pub call_site_span: Option<SourceSpan>,
    pub component_tag: Option<String>,
    pub bindings: Vec<String>,
}

/// Result of mounting or compiling one standalone `.htmlx` document tree.
pub struct MountedPreview {
    pub markup_hash: u64,
    pub style_hash: u64,
    pub tracked_files: Vec<PathBuf>,
    pub mounted_components: Vec<(PathBuf, String)>,
    pub node_meta: HashMap<NodeId, PreviewNodeMeta>,
    pub resolved_theme: Option<BuiltInTheme>,
    pub stage_root: Option<NodeId>,
    pub widget_root: Option<NodeId>,
    pub standalone_stage: bool,
    pub user_css_paths: Vec<PathBuf>,
    pub root_contract: Option<ComponentContract>,
}

/// Pending two-way `bind:*` mutation raised by interactive Run-mode inputs.
#[derive(Clone, Debug)]
pub struct PendingBindMutation {
    pub path: String,
    pub kind: &'static str,
    pub value: String,
}

#[derive(Clone)]
struct ComponentFrame {
    file: PathBuf,
    scope_tag: String,
    host_scope_tag: Option<String>,
    call_site_file: Option<PathBuf>,
    call_site_span: Option<SourceSpan>,
    rs_meta: SiblingRsMeta,
    props: BTreeMap<String, PreviewValue>,
    external_classes: Vec<String>,
    slots: BTreeMap<Option<String>, SlotContent>,
}

#[derive(Clone)]
struct SlotContent {
    nodes: Vec<TemplateNode>,
    owner: Box<ComponentFrame>,
    loop_scope: BTreeMap<String, PreviewValue>,
}

#[derive(Clone, Copy)]
struct MountCursor<'a> {
    frame: &'a ComponentFrame,
    loop_scope: &'a BTreeMap<String, PreviewValue>,
    path: &'a str,
    depth: usize,
    is_root: bool,
}

struct MountEnv<'a> {
    workspace_root: &'a Path,
    vbufs: &'a VirtualBufferMap,
    store: &'a PreviewStateStore,
    bind_queue: &'a Rc<RefCell<Vec<PendingBindMutation>>>,
    mounted_components: Vec<(PathBuf, String)>,
    component_keys: HashSet<String>,
    tracked_files: BTreeSet<PathBuf>,
    node_meta: HashMap<NodeId, PreviewNodeMeta>,
    template_cache: HashMap<String, CachedTemplate>,
    markup_sources: BTreeMap<String, u64>,
    child_detected_theme: Option<BuiltInTheme>,
}

impl MountEnv<'_> {
    fn record_mounted_component(&mut self, htmlx_path: &Path, scope_tag: &str) {
        let key = format!("{}::{scope_tag}", normalize_path_key(htmlx_path));
        if self.component_keys.insert(key) {
            self.mounted_components
                .push((htmlx_path.to_path_buf(), scope_tag.to_string()));
        }
    }
}

/// Compiles `target_htmlx` (with unsaved buffers), evaluates state, and prepares/mounts `tree`.
pub fn compile_and_mount(
    tree: &mut ViewTree,
    target_htmlx: &Path,
    vbufs: &VirtualBufferMap,
    opts: &MountOptions<'_>,
    bind_queue: &Rc<RefCell<Vec<PendingBindMutation>>>,
) -> Result<(MountedPreview, PreviewStateStore), PreviewDiagnostic> {
    let input = load_root_inputs(target_htmlx, vbufs, opts.state_override)?;
    let store = input.store;
    let mut env = MountEnv {
        workspace_root: &input.workspace_root,
        vbufs,
        store: &store,
        bind_queue,
        mounted_components: Vec::new(),
        component_keys: HashSet::new(),
        tracked_files: BTreeSet::new(),
        node_meta: HashMap::new(),
        template_cache: HashMap::new(),
        markup_sources: BTreeMap::new(),
        child_detected_theme: None,
    };
    env.tracked_files.insert(input.htmlx_path.clone());
    record_markup_hash(&mut env.markup_sources, &input.htmlx_path, &input.htmlx_src);
    if let Some(rs_p) = &input.rs_path {
        env.tracked_files.insert(rs_p.clone());
    }
    for scanned_rs in &input.crate_disc.scanned_rs_paths {
        env.tracked_files.insert(scanned_rs.clone());
    }
    env.record_mounted_component(&input.htmlx_path, &input.scope_tag);

    let root_htmlx_path = input.htmlx_path.clone();
    let rs_detected = input.rs_meta.detected_theme;
    let crate_detected = input.crate_disc.detected_theme;
    let user_css_paths = input.crate_disc.user_css_paths;
    let root_contract = input.contract;
    let root_frame = ComponentFrame {
        file: input.htmlx_path,
        scope_tag: input.scope_tag,
        host_scope_tag: None,
        call_site_file: None,
        call_site_span: None,
        rs_meta: input.rs_meta,
        props: BTreeMap::new(),
        external_classes: Vec::new(),
        slots: BTreeMap::new(),
    };
    let parsed = input.parsed;

    let standalone_stage = needs_standalone_stage(&parsed.root);
    let prelim_detected = resolve_auto_theme(
        &root_htmlx_path,
        &parsed.root,
        rs_detected,
        crate_detected,
        None,
    );
    let prelim_resolved = opts.theme_choice.resolve_theme(prelim_detected);

    let mut stage_tree = ViewTree::new();
    let (stage_wrapper, mount_parent) =
        build_stage_wrapper(&mut stage_tree, standalone_stage, prelim_resolved);

    let empty_loop = BTreeMap::new();
    let cursor = MountCursor {
        frame: &root_frame,
        loop_scope: &empty_loop,
        path: "root",
        depth: 0,
        is_root: true,
    };
    let root_node_id = mount_element(
        &mut env,
        &mut stage_tree,
        &parsed.root,
        mount_parent,
        cursor,
    )?;

    let detected_theme = resolve_auto_theme(
        &root_htmlx_path,
        &parsed.root,
        rs_detected,
        crate_detected,
        env.child_detected_theme,
    );
    let resolved_theme = opts.theme_choice.resolve_theme(detected_theme);
    let stage_root = finalize_stage_root(
        &mut stage_tree,
        stage_wrapper,
        root_node_id,
        resolved_theme,
        opts.dark_mode,
    );
    if standalone_stage
        && let Some(sid) = mount_parent
        && resolved_theme != Some(BuiltInTheme::LiquidGlass)
    {
        let cls = preview_stage_classes_fit(resolved_theme, opts.dark_mode);
        stage_tree.set_element_classes(sid, &cls);
    }

    let style_ctx = StyleCollectCtx {
        target_htmlx: &root_htmlx_path,
        vbufs,
        resolved_theme,
        user_css_paths: &user_css_paths,
        extra_stylesheets: opts.extra_stylesheets,
        standalone_stage,
        mounted_components: &env.mounted_components,
        tracked_files: &[],
    };
    // [Domain Why]: Apply author stylesheets once after recursive mount completes so every
    // descendant component's scoped CSS and inherited theme hint take effect.
    let (style_hash, sheets) = finalize_stylesheets(&style_ctx, &mut env.tracked_files)?;
    let sheet_refs: Vec<&str> = sheets.iter().map(String::as_str).collect();
    stage_tree.replace_author_stylesheets(&sheet_refs);

    *tree = stage_tree;
    Ok((
        MountedPreview {
            markup_hash: finalize_markup_hash(&env.markup_sources),
            style_hash,
            tracked_files: env.tracked_files.into_iter().collect(),
            mounted_components: env.mounted_components,
            node_meta: env.node_meta,
            resolved_theme,
            stage_root,
            widget_root: standalone_stage.then_some(root_node_id),
            standalone_stage,
            user_css_paths,
            root_contract: Some(root_contract),
        },
        store,
    ))
}

/// Inputs for mounting one pre-loaded standalone component inside a Workbench wrapper node.
pub(crate) struct StandaloneMountArgs<'a> {
    pub(crate) parent: Option<NodeId>,
    pub(crate) input: &'a RootMountInputs,
    pub(crate) vbufs: &'a VirtualBufferMap,
    pub(crate) store: &'a PreviewStateStore,
    pub(crate) prop_overrides: &'a BTreeMap<String, PreviewValue>,
    pub(crate) bind_queue: &'a Rc<RefCell<Vec<PendingBindMutation>>>,
    pub(crate) path_prefix: &'a str,
}

/// Mounts a standalone component subtree using pre-loaded `RootMountInputs` and records `node_meta`.
pub(crate) fn mount_standalone_loaded(
    tree: &mut ViewTree,
    args: &StandaloneMountArgs<'_>,
    node_meta_out: &mut HashMap<NodeId, PreviewNodeMeta>,
) -> Result<NodeId, PreviewDiagnostic> {
    let input = args.input;
    let mut env = MountEnv {
        workspace_root: &input.workspace_root,
        vbufs: args.vbufs,
        store: args.store,
        bind_queue: args.bind_queue,
        mounted_components: Vec::new(),
        component_keys: HashSet::new(),
        tracked_files: BTreeSet::new(),
        node_meta: HashMap::new(),
        template_cache: HashMap::new(),
        markup_sources: BTreeMap::new(),
        child_detected_theme: None,
    };
    let mut props = args.prop_overrides.clone();
    derive_control_icon_props(&mut props);
    let root_frame = ComponentFrame {
        file: input.htmlx_path.clone(),
        scope_tag: input.scope_tag.clone(),
        host_scope_tag: None,
        call_site_file: None,
        call_site_span: None,
        rs_meta: input.rs_meta.clone(),
        props,
        external_classes: Vec::new(),
        slots: BTreeMap::new(),
    };
    let empty_loop = BTreeMap::new();
    let cursor = MountCursor {
        frame: &root_frame,
        loop_scope: &empty_loop,
        path: args.path_prefix,
        depth: 0,
        is_root: true,
    };
    let root_id = mount_element(&mut env, tree, &input.parsed.root, args.parent, cursor)?;
    node_meta_out.extend(env.node_meta);
    Ok(root_id)
}

fn button_has_intrinsic_content(frame: &ComponentFrame) -> bool {
    if !frame.scope_tag.ends_with("button") {
        return false;
    }
    let has_text = |key| {
        frame
            .props
            .get(key)
            .is_some_and(|v| !v.to_display_string().trim().is_empty())
    };
    has_text("label")
        || has_text("icon")
        || frame
            .props
            .get("variant")
            .is_some_and(|v| v.to_display_string() == "icon")
}

fn mount_element(
    env: &mut MountEnv<'_>,
    tree: &mut ViewTree,
    el: &ElementIr,
    parent: Option<NodeId>,
    cursor: MountCursor<'_>,
) -> Result<NodeId, PreviewDiagnostic> {
    let frame = cursor.frame;
    let node_id = tree.create_html_element(parent, static_html_tag(&el.tag));
    tree.set_node_attr(node_id, "data-c", &frame.scope_tag);
    if cursor.is_root {
        tree.set_node_attr(node_id, "data-c-root", &frame.scope_tag);
        if let Some(host_c) = &frame.host_scope_tag {
            tree.set_node_attr(node_id, "data-tag", &frame.scope_tag);
            tree.set_node_attr(node_id, "data-host-c", host_c);
        }
    }

    let bindings = apply_element_attrs_and_binds(env, tree, node_id, el, cursor);
    if let Some(d_text) = &el.attrs.design.text {
        tree.set_static_text(node_id, d_text);
    } else if let Some(parts) = &el.inline_text {
        let text = env
            .store
            .eval_text_parts(parts, &frame.props, cursor.loop_scope);
        tree.set_static_text(node_id, &text);
    }

    env.node_meta.insert(
        node_id,
        PreviewNodeMeta {
            path_key: cursor.path.to_string(),
            source_file: frame.file.clone(),
            span: el.span,
            call_site_file: frame.call_site_file.clone(),
            call_site_span: frame.call_site_span,
            component_tag: cursor.is_root.then(|| frame.scope_tag.clone()),
            bindings,
        },
    );

    if el.attrs.design.text.is_none() {
        let child_cursor = MountCursor {
            is_root: false,
            ..cursor
        };
        mount_children(env, tree, &el.children, Some(node_id), child_cursor)?;
    }
    Ok(node_id)
}

fn apply_element_attrs_and_binds(
    env: &MountEnv<'_>,
    tree: &mut ViewTree,
    node_id: NodeId,
    el: &ElementIr,
    cursor: MountCursor<'_>,
) -> Vec<String> {
    let frame = cursor.frame;
    let mut classes = el.attrs.static_classes.clone();
    if cursor.is_root {
        classes.extend(frame.external_classes.iter().cloned());
    }
    let mut bindings = Vec::new();
    for (cls, expr) in &el.attrs.class_toggles {
        bindings.push(format!("class.{cls}"));
        if env
            .store
            .eval_expr(expr, &frame.props, cursor.loop_scope)
            .as_bool()
        {
            classes.push(cls.clone());
        }
    }
    for (cls, on) in &el.attrs.design.class_toggles {
        classes.retain(|c| c != cls);
        if *on {
            classes.push(cls.clone());
        }
    }
    for (k, v) in &el.attrs.static_attrs {
        tree.set_node_attr(node_id, k, v);
    }
    for (k, expr) in &el.attrs.bound_attrs {
        bindings.push(k.clone());
        let val = env.store.eval_expr(expr, &frame.props, cursor.loop_scope);
        if k == "disabled" {
            tree.set_disabled(node_id, val.as_bool());
        } else if k == "class" {
            for extra in val.to_display_string().split_whitespace() {
                classes.push(extra.to_string());
            }
        } else {
            tree.set_node_attr(node_id, k, val.to_display_string());
        }
        attach_auto_two_way_if_match(env, tree, node_id, el, k, expr);
    }
    if !classes.is_empty() {
        let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
        tree.set_element_classes(node_id, &refs);
    }
    for (var_name, expr) in &el.attrs.css_vars {
        bindings.push(format!("style.{var_name}"));
        let val = env
            .store
            .eval_expr(expr, &frame.props, cursor.loop_scope)
            .to_display_string();
        tree.set_css_var(node_id, var_name, &val);
    }
    if let Some(d_src) = &el.attrs.design.src {
        tree.set_node_attr(node_id, "src", d_src);
    }
    if let Some(d_val) = &el.attrs.design.value {
        tree.set_node_attr(node_id, "value", d_val);
    }
    bindings
}

fn attach_auto_two_way_if_match(
    env: &MountEnv<'_>,
    tree: &mut ViewTree,
    node_id: NodeId,
    el: &ElementIr,
    attr: &str,
    expr: &Expr,
) {
    let Expr::Path(parts) = expr else { return };
    let (path, q) = (parts.join("."), Rc::clone(env.bind_queue));
    let is_cb = attr == "checked"
        && el.tag == "input"
        && el
            .attrs
            .static_attrs
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("type") && v.eq_ignore_ascii_case("checkbox"));
    if attr == "value" && matches!(el.tag.as_str(), "input" | "textarea" | "select") {
        tree.set_on_input(node_id, move |value| {
            q.borrow_mut().push(PendingBindMutation {
                path: path.clone(),
                kind: "string",
                value,
            });
        });
    } else if is_cb {
        tree.set_on_change(node_id, move |value| {
            q.borrow_mut().push(PendingBindMutation {
                path: path.clone(),
                kind: "bool",
                value,
            });
        });
    }
}

fn mount_children(
    env: &mut MountEnv<'_>,
    tree: &mut ViewTree,
    nodes: &[TemplateNode],
    parent: Option<NodeId>,
    cursor: MountCursor<'_>,
) -> Result<(), PreviewDiagnostic> {
    for (idx, node) in nodes.iter().enumerate() {
        let child_key = format!("{}/{idx}", cursor.path);
        match node {
            TemplateNode::Element(el) => {
                let path = format!("{child_key}:{}", el.tag);
                let next = MountCursor {
                    path: &path,
                    is_root: false,
                    ..cursor
                };
                let _ = mount_element(env, tree, el, parent, next)?;
            }
            TemplateNode::Component(comp) => {
                let next = MountCursor {
                    path: &child_key,
                    is_root: false,
                    ..cursor
                };
                mount_component(env, tree, comp, parent, next)?;
            }
            TemplateNode::Slot { name, .. } => {
                if let Some(slot_content) = cursor.frame.slots.get(name) {
                    let path = format!("{child_key}:slot");
                    let slot_cursor = MountCursor {
                        frame: &slot_content.owner,
                        loop_scope: &slot_content.loop_scope,
                        path: &path,
                        depth: cursor.depth,
                        is_root: false,
                    };
                    mount_children(env, tree, &slot_content.nodes, parent, slot_cursor)?;
                } else if cursor.depth == 0
                    && let Some(pid) = parent
                    && !button_has_intrinsic_content(cursor.frame)
                {
                    let ph = tree.create_html_element(Some(pid), "span");
                    tree.set_element_classes(ph, &["krui-preview-slot-placeholder"]);
                    tree.set_static_text(ph, name.as_deref().unwrap_or("Slot content"));
                }
            }
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                design_if,
                ..
            } => {
                let take_then = design_if.unwrap_or_else(|| {
                    env.store
                        .eval_expr(cond, &cursor.frame.props, cursor.loop_scope)
                        .as_bool()
                });
                let (branch, suffix) = if take_then {
                    (then_children, "then")
                } else {
                    (else_children, "else")
                };
                let path = format!("{child_key}:{suffix}");
                let next = MountCursor {
                    path: &path,
                    is_root: false,
                    ..cursor
                };
                mount_children(env, tree, branch, parent, next)?;
            }
            TemplateNode::Each {
                item_var,
                list_expr,
                children,
                design_count,
                ..
            } => {
                let list_val =
                    env.store
                        .eval_expr(list_expr, &cursor.frame.props, cursor.loop_scope);
                let items: Vec<PreviewValue> = match list_val {
                    PreviewValue::List(v) => v,
                    _ => Vec::new(),
                };
                let limit = design_count
                    .map_or(items.len(), |n| n as usize)
                    .min(MAX_EACH_RENDER_COUNT);
                for i in 0..limit {
                    let item = items
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| PreviewValue::Str(format!("Item {}", i + 1)));
                    let mut next_scope = cursor.loop_scope.clone();
                    next_scope.insert(item_var.clone(), item);
                    let path = format!("{child_key}:each[{i}]");
                    let next = MountCursor {
                        loop_scope: &next_scope,
                        path: &path,
                        is_root: false,
                        ..cursor
                    };
                    mount_children(env, tree, children, parent, next)?;
                }
            }
            TemplateNode::Text(parts, _) => {
                if let Some(pid) = parent {
                    let txt =
                        env.store
                            .eval_text_parts(parts, &cursor.frame.props, cursor.loop_scope);
                    if !txt.is_empty() {
                        let span_id = tree.create_html_element(Some(pid), "span");
                        tree.set_static_text(span_id, &txt);
                    }
                }
            }
        }
    }
    Ok(())
}

fn mount_component(
    env: &mut MountEnv<'_>,
    tree: &mut ViewTree,
    comp: &ComponentIr,
    parent: Option<NodeId>,
    cursor: MountCursor<'_>,
) -> Result<(), PreviewDiagnostic> {
    let caller_frame = cursor.frame;
    if cursor.depth >= MAX_COMPONENT_DEPTH {
        return Ok(());
    }
    let mut load_ctx = ComponentLoadCtx {
        workspace_root: env.workspace_root,
        vbufs: env.vbufs,
        tracked_files: &mut env.tracked_files,
        template_cache: &mut env.template_cache,
        markup_sources: &mut env.markup_sources,
    };
    let Some((parsed, rs_meta, htmlx_path, scope_tag)) = load_cached_component(
        &mut load_ctx,
        &caller_frame.file,
        &comp.kebab_tag,
        &caller_frame.rs_meta,
    )?
    else {
        let placeholder = tree.create_html_element(parent, "div");
        tree.set_static_text(placeholder, &format!("<{}>", comp.kebab_tag));
        env.node_meta.insert(
            placeholder,
            PreviewNodeMeta {
                path_key: format!("{}:{}", cursor.path, comp.kebab_tag),
                source_file: caller_frame.file.clone(),
                span: comp.span,
                call_site_file: Some(caller_frame.file.clone()),
                call_site_span: Some(comp.span),
                component_tag: Some(comp.kebab_tag.clone()),
                bindings: Vec::new(),
            },
        );
        return Ok(());
    };
    if env.child_detected_theme.is_none() {
        env.child_detected_theme = rs_meta.detected_theme;
    }
    env.record_mounted_component(&htmlx_path, &scope_tag);

    let mut props = BTreeMap::new();
    let mut external_classes = Vec::new();
    for (k, v) in &comp.attrs.static_attrs {
        if k == "class" {
            external_classes.extend(v.split_whitespace().map(ToOwned::to_owned));
        } else {
            props.insert(k.replace('-', "_"), PreviewValue::Str(v.clone()));
        }
    }
    for (cls, expr) in &comp.attrs.class_toggles {
        if env
            .store
            .eval_expr(expr, &caller_frame.props, cursor.loop_scope)
            .as_bool()
        {
            external_classes.push(cls.clone());
        }
    }
    for (k, expr) in &comp.attrs.bound_attrs {
        let val = env
            .store
            .eval_expr(expr, &caller_frame.props, cursor.loop_scope);
        if k == "class" {
            external_classes.extend(
                val.to_display_string()
                    .split_whitespace()
                    .map(ToOwned::to_owned),
            );
        } else {
            props.insert(k.replace('-', "_"), val);
        }
    }
    for (k, raw) in &comp.attrs.design.prop_overrides {
        props.insert(k.replace('-', "_"), parse_design_prop_value(raw));
    }
    seed_missing_defaults(&mut props, &rs_meta);
    derive_control_icon_props(&mut props);

    let mut slots = BTreeMap::new();
    for (slot_name, slot_nodes) in &comp.slots {
        slots.insert(
            slot_name.clone(),
            SlotContent {
                nodes: slot_nodes.clone(),
                owner: Box::new(caller_frame.clone()),
                loop_scope: cursor.loop_scope.clone(),
            },
        );
    }

    let child_frame = ComponentFrame {
        file: htmlx_path,
        scope_tag,
        host_scope_tag: Some(caller_frame.scope_tag.clone()),
        call_site_file: Some(caller_frame.file.clone()),
        call_site_span: Some(comp.span),
        rs_meta,
        props,
        external_classes,
        slots,
    };
    let empty_loop = BTreeMap::new();
    let path = format!("{}:{}", cursor.path, comp.kebab_tag);
    let next = MountCursor {
        frame: &child_frame,
        loop_scope: &empty_loop,
        path: &path,
        depth: cursor.depth + 1,
        is_root: true,
    };
    let _ = mount_element(env, tree, &parsed.root, parent, next)?;
    Ok(())
}
