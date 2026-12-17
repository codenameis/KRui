//! Build-time `<Card ...>...</Card>` component and `<slot/>` expansion,
//! external `Card.krui` resolution, `<style>` merging, and cycle detection.

mod discovery;
use discovery::{
    count_raw_nodes_bounded, find_external_component_file, read_component_source,
    stamp_component_scope_on_nodes, validate_component_nesting,
};

use crate::component_slots::{
    compile_schema_defaults, merge_and_validate_props, partition_slot_children,
    validate_caller_slots, SlotBindings,
};
use crate::component_subst::instantiate_component_body;
use crate::css_collect::CollectedStylesheets;
use crate::expr::TemplateExpr;
use crate::html::{parse_html_document, RawAttr, RawHtmlNode, RawIfBranch, RawTemplateDef};
use crate::html_lexer::extract_style_and_link_blocks;
use crate::kit_loader::KitRegistry;
use crate::source_loader::{load_linked_and_companion_css, VirtualBufferMap};
use crate::CompileError;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
struct LoadedComponent {
    schema_defaults: Vec<(String, TemplateExpr)>,
    body: Vec<RawHtmlNode>,
    base_dir: Option<PathBuf>,
}

const MAX_EXPANDED_COMPONENT_NODES: usize = 32_768;

/// Stateful build-time component resolver and expander.
pub(crate) struct ComponentExpander<'a> {
    templates: HashMap<String, LoadedComponent>,
    loaded_kit_templates: HashMap<String, LoadedComponent>,
    kit_registry: KitRegistry,
    root_dir: Option<PathBuf>,
    virtual_buffers: Option<&'a VirtualBufferMap>,
    expanded_node_count: usize,
    allow_rust_components: bool,
    pub(crate) collector: &'a mut CollectedStylesheets,
    pub(crate) external_component_paths: &'a mut Vec<PathBuf>,
}

impl<'a> ComponentExpander<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "Build-time expander wires compiler collector state without extra allocation"
    )]
    pub(crate) fn new(
        source: &str,
        inline_templates: Vec<RawTemplateDef>,
        kit_registry: KitRegistry,
        krui_path: Option<&Path>,
        virtual_buffers: Option<&'a VirtualBufferMap>,
        collector: &'a mut CollectedStylesheets,
        external_component_paths: &'a mut Vec<PathBuf>,
        allow_rust_components: bool,
    ) -> Result<Self, CompileError> {
        let root_dir = krui_path.and_then(|p| p.parent()).map(Path::to_path_buf);
        let mut templates = HashMap::with_capacity(inline_templates.len());
        for mut tpl in inline_templates {
            stamp_component_scope_on_nodes(&mut tpl.body, &tpl.name);
            let schema_defaults = compile_schema_defaults(source, &tpl.name, &tpl.default_props)?;
            templates.insert(
                tpl.name,
                LoadedComponent {
                    schema_defaults,
                    body: tpl.body,
                    base_dir: root_dir.clone(),
                },
            );
        }
        Ok(Self {
            templates,
            loaded_kit_templates: HashMap::new(),
            kit_registry,
            root_dir,
            virtual_buffers,
            expanded_node_count: 0,
            allow_rust_components,
            collector,
            external_component_paths,
        })
    }

    /// Expands all uppercase `<Component>` tags recursively across `nodes`.
    pub(crate) fn expand_root_nodes(
        &mut self,
        caller_source: &str,
        nodes: Vec<RawHtmlNode>,
    ) -> Result<Vec<RawHtmlNode>, CompileError> {
        let cur_dir = self.root_dir.clone();
        let mut active_stack = Vec::new();
        self.expand_node_list(caller_source, nodes, cur_dir.as_deref(), &mut active_stack)
    }

    fn expand_node_list(
        &mut self,
        caller_source: &str,
        nodes: Vec<RawHtmlNode>,
        cur_dir: Option<&Path>,
        active_stack: &mut Vec<String>,
    ) -> Result<Vec<RawHtmlNode>, CompileError> {
        let mut out = Vec::with_capacity(nodes.len());
        for node in nodes {
            match node {
                RawHtmlNode::Component {
                    name,
                    tag_offset,
                    end_offset,
                    resolved_span,
                    attributes,
                    children,
                } => {
                    let expanded = self.expand_single_component(
                        caller_source,
                        (
                            name,
                            tag_offset,
                            end_offset,
                            resolved_span,
                            attributes,
                            children,
                        ),
                        cur_dir,
                        active_stack,
                    )?;
                    out.extend(expanded);
                }
                other => out.push(self.expand_non_component(
                    caller_source,
                    other,
                    cur_dir,
                    active_stack,
                )?),
            }
        }
        Ok(out)
    }

    fn expand_non_component(
        &mut self,
        caller_source: &str,
        node: RawHtmlNode,
        cur_dir: Option<&Path>,
        active_stack: &mut Vec<String>,
    ) -> Result<RawHtmlNode, CompileError> {
        match node {
            RawHtmlNode::Element {
                tag,
                custom_tag,
                tag_offset,
                end_offset,
                resolved_span,
                attributes,
                text_content,
                text_offset,
                children,
            } => Ok(RawHtmlNode::Element {
                tag,
                custom_tag,
                tag_offset,
                end_offset,
                resolved_span,
                attributes,
                text_content,
                text_offset,
                children: self.expand_node_list(caller_source, children, cur_dir, active_stack)?,
            }),
            RawHtmlNode::If {
                tag_offset,
                end_offset,
                resolved_span,
                branches,
            } => Ok(RawHtmlNode::If {
                tag_offset,
                end_offset,
                resolved_span,
                branches: self.expand_if_branches(
                    caller_source,
                    branches,
                    cur_dir,
                    active_stack,
                )?,
            }),
            RawHtmlNode::For {
                tag_offset,
                end_offset,
                resolved_span,
                item_var,
                list_expr,
                key_expr,
                body,
                empty_body,
            } => Ok(RawHtmlNode::For {
                tag_offset,
                end_offset,
                resolved_span,
                item_var,
                list_expr,
                key_expr,
                body: self.expand_node_list(caller_source, body, cur_dir, active_stack)?,
                empty_body: self.expand_node_list(
                    caller_source,
                    empty_body,
                    cur_dir,
                    active_stack,
                )?,
            }),
            other => Ok(other),
        }
    }

    fn expand_if_branches(
        &mut self,
        caller_source: &str,
        branches: Vec<RawIfBranch>,
        cur_dir: Option<&Path>,
        active_stack: &mut Vec<String>,
    ) -> Result<Vec<RawIfBranch>, CompileError> {
        let mut exp_branches = Vec::with_capacity(branches.len());
        for br in branches {
            exp_branches.push(RawIfBranch {
                condition: br.condition,
                children: self.expand_node_list(
                    caller_source,
                    br.children,
                    cur_dir,
                    active_stack,
                )?,
            });
        }
        Ok(exp_branches)
    }

    fn expand_single_component(
        &mut self,
        caller_source: &str,
        (name, tag_offset, end_offset, resolved_span, attributes, caller_children): (
            String,
            usize,
            usize,
            Option<crate::source_span::SourceSpan>,
            Vec<RawAttr>,
            Vec<RawHtmlNode>,
        ),
        cur_dir: Option<&Path>,
        active_stack: &mut Vec<String>,
    ) -> Result<Vec<RawHtmlNode>, CompileError> {
        validate_component_nesting(caller_source, tag_offset, &name, active_stack)?;
        let loaded = match self.resolve_or_load_component(
            caller_source,
            tag_offset,
            &name,
            cur_dir,
        )? {
            Some(loaded) => loaded,
            None if self.allow_rust_components => {
                let expanded_children =
                    self.expand_node_list(caller_source, caller_children, cur_dir, active_stack)?;
                return Ok(vec![RawHtmlNode::Component {
                    name,
                    tag_offset,
                    end_offset,
                    resolved_span,
                    attributes,
                    children: expanded_children,
                }]);
            }
            None => {
                return Err(CompileError::at_offset(
                        caller_source,
                        tag_offset,
                        format!(
                            "Unknown component `<{name}>` (define `<component name=\"{name}\">`, create `components/{name}.krui`, or link `<link rel=\"krui-kit\" href=\"pkg://krui-ui/kit.krui\" />`)"
                        ),
                    ));
            }
        };
        let raw_slots = partition_slot_children(caller_source, caller_children)?;
        validate_caller_slots(caller_source, &name, &raw_slots.named, &loaded.body)?;
        let (props, two_way_props) =
            merge_and_validate_props(caller_source, &name, &loaded.schema_defaults, &attributes)?;
        let slot_bindings =
            self.expand_slot_bindings(caller_source, raw_slots, cur_dir, active_stack)?;
        let call_span = resolved_span.unwrap_or_else(|| {
            crate::source_span::build_span_from_offsets(caller_source, tag_offset, end_offset, None)
        });
        let instantiated = instantiate_component_body(
            &loaded.body,
            &props,
            &two_way_props,
            &slot_bindings,
            tag_offset,
            &call_span,
        );
        self.charge_expanded_nodes(caller_source, tag_offset, &instantiated)?;

        active_stack.push(name);
        let next_dir = loaded.base_dir.as_deref().or(cur_dir);
        let result = self.expand_node_list(caller_source, instantiated, next_dir, active_stack);
        active_stack.pop();
        result
    }

    fn charge_expanded_nodes(
        &mut self,
        caller_source: &str,
        tag_offset: usize,
        instantiated: &[RawHtmlNode],
    ) -> Result<(), CompileError> {
        let remaining_budget =
            MAX_EXPANDED_COMPONENT_NODES.saturating_sub(self.expanded_node_count);
        let added_nodes = count_raw_nodes_bounded(instantiated, remaining_budget);
        self.expanded_node_count = self.expanded_node_count.saturating_add(added_nodes);
        if self.expanded_node_count > MAX_EXPANDED_COMPONENT_NODES {
            return Err(CompileError::at_offset(
                caller_source,
                tag_offset,
                format!(
                    "Component expansion exceeded maximum of {MAX_EXPANDED_COMPONENT_NODES} nodes"
                ),
            ));
        }
        Ok(())
    }

    fn expand_slot_bindings(
        &mut self,
        caller_source: &str,
        raw: crate::component_slots::RawSlotChildren,
        cur_dir: Option<&Path>,
        active_stack: &mut Vec<String>,
    ) -> Result<SlotBindings, CompileError> {
        let default = self.expand_node_list(caller_source, raw.default, cur_dir, active_stack)?;
        let mut named = HashMap::with_capacity(raw.named.len());
        for (slot_name, _, nodes) in raw.named {
            let expanded = self.expand_node_list(caller_source, nodes, cur_dir, active_stack)?;
            named.insert(slot_name, expanded);
        }
        Ok(SlotBindings { default, named })
    }

    fn resolve_or_load_component(
        &mut self,
        caller_source: &str,
        tag_offset: usize,
        name: &str,
        cur_dir: Option<&Path>,
    ) -> Result<Option<LoadedComponent>, CompileError> {
        if let Some(existing) = self.templates.get(name) {
            return Ok(Some(existing.clone()));
        }
        if let Some(comp_path) = find_external_component_file(
            name,
            cur_dir,
            self.root_dir.as_deref(),
            self.virtual_buffers,
        ) {
            return self
                .load_external_component_file(caller_source, tag_offset, name, &comp_path)
                .map(Some);
        }
        if let Some(kit_tpl) = self.loaded_kit_templates.get(name) {
            return Ok(Some(kit_tpl.clone()));
        }
        if let Some(mut kit_data) = self.kit_registry.activate_for_component(
            name,
            self.virtual_buffers,
            self.collector,
            self.external_component_paths,
        )? {
            if kit_data.has_own_scope {
                stamp_component_scope_on_nodes(&mut kit_data.body, &kit_data.name);
            }
            let loaded = LoadedComponent {
                schema_defaults: kit_data.schema_defaults,
                body: kit_data.body,
                base_dir: kit_data.base_dir,
            };
            self.loaded_kit_templates
                .insert(name.to_string(), loaded.clone());
            return Ok(Some(loaded));
        }
        Ok(None)
    }

    fn load_external_component_file(
        &mut self,
        caller_source: &str,
        tag_offset: usize,
        name: &str,
        comp_path: &Path,
    ) -> Result<LoadedComponent, CompileError> {
        let (canonical, comp_src) =
            read_component_source(caller_source, tag_offset, comp_path, self.virtual_buffers)?;
        if !self.external_component_paths.contains(&canonical) {
            self.external_component_paths.push(canonical.clone());
        }
        let html_text = self.merge_component_styles(name, &canonical, &comp_src)?;
        let attach = |mut err: CompileError| {
            if err.file.is_none() {
                err.file = Some(canonical.clone());
            }
            err
        };
        let (sub_templates, mut body) = parse_html_document(&html_text).map_err(attach)?;
        crate::source_span::stamp_raw_node_spans(&mut body, &comp_src, Some(&canonical));
        stamp_component_scope_on_nodes(&mut body, name);
        let comp_dir = canonical.parent().map(Path::to_path_buf);
        for mut sub in sub_templates {
            crate::source_span::stamp_raw_node_spans(&mut sub.body, &comp_src, Some(&canonical));
            stamp_component_scope_on_nodes(&mut sub.body, name);
            let schema_defaults = compile_schema_defaults(&comp_src, &sub.name, &sub.default_props)
                .map_err(attach)?;
            self.templates.entry(sub.name).or_insert(LoadedComponent {
                schema_defaults,
                body: sub.body,
                base_dir: comp_dir.clone(),
            });
        }
        if body.is_empty() {
            if let Some(existing) = self.templates.get(name) {
                return Ok(existing.clone());
            }
        }
        let loaded = LoadedComponent {
            schema_defaults: Vec::new(),
            body,
            base_dir: comp_dir,
        };
        self.templates.insert(name.to_string(), loaded.clone());
        Ok(loaded)
    }

    fn merge_component_styles(
        &mut self,
        comp_name: &str,
        canonical: &Path,
        comp_src: &str,
    ) -> Result<String, CompileError> {
        let attach = |mut err: CompileError| {
            if err.file.is_none() {
                err.file = Some(canonical.to_path_buf());
            }
            err
        };
        let (styles, links, html_text) = extract_style_and_link_blocks(comp_src).map_err(attach)?;
        load_linked_and_companion_css(
            comp_src,
            &links,
            Some(canonical),
            self.virtual_buffers,
            Some(comp_name),
            self.collector,
        )
        .map_err(attach)?;
        for (css_text, start) in &styles {
            self.collector.push_component_css(
                crate::css_collect::CssSourceSlice {
                    full_source: comp_src,
                    base_offset: *start,
                    css: css_text,
                },
                Some(canonical),
                Some(comp_name),
                self.virtual_buffers,
            )?;
        }
        Ok(html_text)
    }
}
