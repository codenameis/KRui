//! Recursive `<link rel="krui-kit">` manifest indexer and on-demand kit pack activator.

use crate::component_slots::compile_schema_defaults;
use crate::css_collect::CollectedStylesheets;
use crate::expr::TemplateExpr;
use crate::html::{parse_html_document, RawHtmlNode, RawTemplateDef};
use crate::html_lexer::{extract_style_and_typed_links, ExtractedLink, LinkKind};
use crate::source_loader::{
    load_kit_pack_stylesheets, read_text_with_virtual, resolve_link_target_with_root,
    VirtualBufferMap,
};
use crate::CompileError;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_KIT_DEPTH: usize = 4;

#[derive(Clone, Debug)]
pub(crate) struct KitTemplateData {
    pub(crate) name: String,
    pub(crate) schema_defaults: Vec<(String, TemplateExpr)>,
    pub(crate) body: Vec<RawHtmlNode>,
    pub(crate) has_own_scope: bool,
    pub(crate) base_dir: Option<PathBuf>,
}

struct KitTemplateEntry {
    name: String,
    schema_defaults: Vec<(String, TemplateExpr)>,
    body: Vec<RawHtmlNode>,
    own_styles: Vec<(String, usize)>,
    own_styles_emitted: bool,
    base_dir: Option<PathBuf>,
}

struct KitPackRecord {
    canonical_path: PathBuf,
    crate_root: Option<PathBuf>,
    raw_source: String,
    linked_css: Vec<(String, usize)>,
    pack_styles: Vec<(String, usize)>,
    activated: bool,
    templates: Vec<KitTemplateEntry>,
}

struct KitWalkCtx<'a> {
    active_stack: &'a mut Vec<PathBuf>,
    seen_manifests: &'a mut HashSet<PathBuf>,
    virtual_buffers: Option<&'a VirtualBufferMap>,
    external_component_paths: &'a mut Vec<PathBuf>,
}

#[derive(Clone, Copy)]
struct KitLocation<'a> {
    path: &'a Path,
    crate_root: Option<&'a Path>,
    depth: usize,
}

struct ParsedKitFile {
    raw_source: String,
    styles: Vec<(String, usize)>,
    links: Vec<ExtractedLink>,
    tpls: Vec<RawTemplateDef>,
}

/// Lazily indexed `<link rel="krui-kit">` packs with on-demand stylesheet activation.
pub(crate) struct KitRegistry {
    packs: Vec<KitPackRecord>,
    by_name: HashMap<String, (usize, usize)>,
}

impl KitRegistry {
    pub(crate) fn index_links(
        caller_source: &str,
        links: &[ExtractedLink],
        base_krui_path: Option<&Path>,
        virtual_buffers: Option<&VirtualBufferMap>,
        external_component_paths: &mut Vec<PathBuf>,
    ) -> Result<Self, CompileError> {
        let mut reg = Self {
            packs: Vec::new(),
            by_name: HashMap::new(),
        };
        let mut active_stack = Vec::new();
        let mut seen_manifests = HashSet::new();
        let mut ctx = KitWalkCtx {
            active_stack: &mut active_stack,
            seen_manifests: &mut seen_manifests,
            virtual_buffers,
            external_component_paths,
        };
        for link in links {
            if link.kind != LinkKind::KruiKit {
                continue;
            }
            let (target, crate_root) = resolve_link_target_with_root(
                caller_source,
                &link.href,
                link.offset,
                base_krui_path,
                None,
                ctx.virtual_buffers,
            )?;
            reg.index_recursive(&target, crate_root.as_deref(), 0, &mut ctx)?;
        }
        Ok(reg)
    }

    fn index_recursive(
        &mut self,
        kit_path: &Path,
        crate_root: Option<&Path>,
        depth: usize,
        ctx: &mut KitWalkCtx<'_>,
    ) -> Result<(), CompileError> {
        validate_kit_visit(kit_path, depth, ctx.active_stack)?;
        if !ctx.seen_manifests.insert(kit_path.to_path_buf()) {
            return Ok(());
        }
        let raw_source = read_kit_source(kit_path, ctx.virtual_buffers)?;
        let (styles, links, html_text) =
            extract_style_and_typed_links(&raw_source).map_err(|e| attach_kit_file(e, kit_path))?;
        let sub_kits = self.index_child_kits(
            &raw_source,
            &links,
            KitLocation {
                path: kit_path,
                crate_root,
                depth,
            },
            ctx,
        )?;
        let (mut tpls, roots) =
            parse_html_document(&html_text).map_err(|e| attach_kit_file(e, kit_path))?;
        for tpl in &mut tpls {
            crate::source_span::stamp_raw_node_spans(&mut tpl.body, &raw_source, Some(kit_path));
        }
        if roots
            .iter()
            .any(|n| !matches!(n, RawHtmlNode::TextRun { text, .. } if text.trim().is_empty()))
        {
            return Err(CompileError::new(
                1,
                1,
                format!(
                    "Kit file `{}` may only declare `<component>`, `<style>`, and `<link>` items",
                    kit_path.display()
                ),
            )
            .with_file(kit_path.to_path_buf()));
        }
        if sub_kits > 0 || tpls.is_empty() {
            record_external_path(ctx.external_component_paths, kit_path);
        }
        if !tpls.is_empty() {
            self.register_pack(
                kit_path,
                crate_root,
                ParsedKitFile {
                    raw_source,
                    styles,
                    links,
                    tpls,
                },
            )?;
        }
        Ok(())
    }

    fn index_child_kits(
        &mut self,
        raw_source: &str,
        links: &[ExtractedLink],
        loc: KitLocation<'_>,
        ctx: &mut KitWalkCtx<'_>,
    ) -> Result<usize, CompileError> {
        ctx.active_stack.push(loc.path.to_path_buf());
        let mut sub_kits = 0usize;
        for link in links {
            if link.kind == LinkKind::KruiKit {
                sub_kits += 1;
                let (sub_path, sub_root) = resolve_link_target_with_root(
                    raw_source,
                    &link.href,
                    link.offset,
                    Some(loc.path),
                    loc.crate_root,
                    ctx.virtual_buffers,
                )?;
                self.index_recursive(&sub_path, sub_root.as_deref(), loc.depth + 1, ctx)?;
            }
        }
        ctx.active_stack.pop();
        Ok(sub_kits)
    }

    fn register_pack(
        &mut self,
        kit_path: &Path,
        crate_root: Option<&Path>,
        parsed: ParsedKitFile,
    ) -> Result<(), CompileError> {
        let ParsedKitFile {
            raw_source,
            styles,
            links,
            tpls,
        } = parsed;
        let (pack_styles, mut per_tpl_styles) = partition_pack_styles(styles, &tpls);
        let linked_css: Vec<(String, usize)> = links
            .into_iter()
            .filter(|l| l.kind == LinkKind::Stylesheet)
            .map(|l| (l.href, l.offset))
            .collect();
        let base_dir = kit_path.parent().map(Path::to_path_buf);
        let pack_idx = self.packs.len();
        let mut entries = Vec::with_capacity(tpls.len());
        for (tpl_idx, tpl) in tpls.into_iter().enumerate() {
            let schema_defaults =
                compile_schema_defaults(&raw_source, &tpl.name, &tpl.default_props)
                    .map_err(|e| attach_kit_file(e, kit_path))?;
            self.by_name.insert(tpl.name.clone(), (pack_idx, tpl_idx));
            entries.push(KitTemplateEntry {
                name: tpl.name,
                schema_defaults,
                body: tpl.body,
                own_styles: std::mem::take(&mut per_tpl_styles[tpl_idx]),
                own_styles_emitted: false,
                base_dir: base_dir.clone(),
            });
        }
        self.packs.push(KitPackRecord {
            canonical_path: kit_path.to_path_buf(),
            crate_root: crate_root.map(Path::to_path_buf),
            raw_source,
            linked_css,
            pack_styles,
            activated: false,
            templates: entries,
        });
        Ok(())
    }

    pub(crate) fn activate_for_component(
        &mut self,
        name: &str,
        virtual_buffers: Option<&VirtualBufferMap>,
        collector: &mut CollectedStylesheets,
        external_component_paths: &mut Vec<PathBuf>,
    ) -> Result<Option<KitTemplateData>, CompileError> {
        let Some(&(pack_idx, tpl_idx)) = self.by_name.get(name) else {
            return Ok(None);
        };
        let pack = &mut self.packs[pack_idx];
        if !pack.activated {
            pack.activated = true;
            record_external_path(external_component_paths, &pack.canonical_path);
            load_kit_pack_stylesheets(
                &pack.raw_source,
                &pack.linked_css,
                &pack.canonical_path,
                pack.crate_root.as_deref(),
                virtual_buffers,
                collector,
            )?;
            for (css_text, start) in &pack.pack_styles {
                collector.push_component_css(
                    crate::css_collect::CssSourceSlice {
                        full_source: &pack.raw_source,
                        base_offset: *start,
                        css: css_text,
                    },
                    Some(&pack.canonical_path),
                    None,
                    virtual_buffers,
                )?;
            }
        }
        let tpl = &mut pack.templates[tpl_idx];
        let has_own_scope = !tpl.own_styles.is_empty();
        if has_own_scope && !tpl.own_styles_emitted {
            tpl.own_styles_emitted = true;
            for (css_text, start) in &tpl.own_styles {
                collector.push_component_css(
                    crate::css_collect::CssSourceSlice {
                        full_source: &pack.raw_source,
                        base_offset: *start,
                        css: css_text,
                    },
                    Some(&pack.canonical_path),
                    Some(&tpl.name),
                    virtual_buffers,
                )?;
            }
        }
        Ok(Some(KitTemplateData {
            name: tpl.name.clone(),
            schema_defaults: tpl.schema_defaults.clone(),
            body: tpl.body.clone(),
            has_own_scope,
            base_dir: tpl.base_dir.clone(),
        }))
    }
}

fn validate_kit_visit(
    kit_path: &Path,
    depth: usize,
    active_stack: &[PathBuf],
) -> Result<(), CompileError> {
    if depth > MAX_KIT_DEPTH {
        return Err(CompileError::new(
            1,
            1,
            format!(
                "`<link rel=\"krui-kit\">` nesting exceeded limit ({MAX_KIT_DEPTH}) at `{}`",
                kit_path.display()
            ),
        )
        .with_file(kit_path.to_path_buf()));
    }
    if active_stack.iter().any(|p| p == kit_path) {
        return Err(CompileError::new(
            1,
            1,
            format!(
                "Cyclic `<link rel=\"krui-kit\">` detected for `{}`",
                kit_path.display()
            ),
        )
        .with_file(kit_path.to_path_buf()));
    }
    Ok(())
}

fn read_kit_source(
    kit_path: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<String, CompileError> {
    read_text_with_virtual(kit_path, virtual_buffers).map_err(|e| {
        CompileError::new(
            1,
            1,
            format!("Failed to read kit file `{}`: {e}", kit_path.display()),
        )
        .with_file(kit_path.to_path_buf())
    })
}

fn attach_kit_file(mut err: CompileError, kit_path: &Path) -> CompileError {
    if err.file.is_none() {
        err.file = Some(kit_path.to_path_buf());
    }
    err
}

type PartitionedPackStyles = (Vec<(String, usize)>, Vec<Vec<(String, usize)>>);

fn partition_pack_styles(
    styles: Vec<(String, usize)>,
    tpls: &[RawTemplateDef],
) -> PartitionedPackStyles {
    let mut pack_styles = Vec::new();
    let mut per_tpl_styles = vec![Vec::new(); tpls.len()];
    for (css, start) in styles {
        if let Some((idx, _)) = tpls
            .iter()
            .enumerate()
            .find(|(_, t)| start >= t.tag_offset && start < t.end_offset)
        {
            per_tpl_styles[idx].push((css, start));
        } else {
            pack_styles.push((css, start));
        }
    }
    (pack_styles, per_tpl_styles)
}

fn record_external_path(dst: &mut Vec<PathBuf>, path: &Path) {
    let owned = path.to_path_buf();
    if !dst.contains(&owned) {
        dst.push(owned);
    }
}
