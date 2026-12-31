//! Shared codegen accumulator, scope, and context types breaking module cycles between
//! `nodes`, `component_node`, and `control_flow`.

use crate::htmlx_parse::TemplateNode;
use crate::struct_analyze::ComponentSpec;
use proc_macro2::{Span, TokenStream};

pub(super) type EmitListFn =
    fn(&mut CodegenCtx<'_>, &[TemplateNode], &EmitScope<'_>) -> syn::Result<GeneratedBlock>;

#[derive(Clone)]
pub(super) struct EmitScope<'a> {
    pub(super) parent_ts: TokenStream,
    pub(super) state_ts: TokenStream,
    pub(super) loop_vars: &'a [String],
    pub(super) span: Span,
}

#[derive(Default)]
pub(super) struct GeneratedBlock {
    pub(super) fields: Vec<TokenStream>,
    pub(super) field_inits: Vec<TokenStream>,
    pub(super) mount: Vec<TokenStream>,
    pub(super) dispatch: Vec<TokenStream>,
    pub(super) apply_job: Vec<TokenStream>,
    pub(super) drain_emits: Vec<TokenStream>,
    pub(super) clear_emits: Vec<TokenStream>,
    pub(super) reconcile: Vec<TokenStream>,
    pub(super) unmount: Vec<TokenStream>,
    pub(super) flush_cmds: Vec<TokenStream>,
    pub(super) root_collect: Vec<TokenStream>,
    pub(super) slot_lookup: Vec<TokenStream>,
}

impl GeneratedBlock {
    pub(super) fn extend_children(&mut self, other: Self) {
        self.fields.extend(other.fields);
        self.field_inits.extend(other.field_inits);
        self.mount.extend(other.mount);
        self.dispatch.extend(other.dispatch);
        self.apply_job.extend(other.apply_job);
        self.drain_emits.extend(other.drain_emits);
        self.clear_emits.extend(other.clear_emits);
        self.reconcile.extend(other.reconcile);
        self.unmount.extend(other.unmount);
        self.flush_cmds.extend(other.flush_cmds);
        self.slot_lookup.extend(other.slot_lookup);
    }
}

pub(super) struct RootCodegen {
    pub(super) node_expr: TokenStream,
    pub(super) field_inits: Vec<TokenStream>,
    pub(super) mount: TokenStream,
    pub(super) dispatch: TokenStream,
    pub(super) apply_job: TokenStream,
    pub(super) drain_emits: TokenStream,
    pub(super) clear_emits: TokenStream,
    pub(super) reconcile: TokenStream,
    pub(super) unmount: TokenStream,
    pub(super) flush_cmds: TokenStream,
    pub(super) sync_external_classes: TokenStream,
    pub(super) slot_lookup: TokenStream,
}

pub(super) struct CodegenCtx<'a> {
    pub(super) spec: &'a ComponentSpec,
    next_id: usize,
    pub(super) extra_defs: Vec<TokenStream>,
    pub(super) root_fields: Vec<TokenStream>,
}

impl<'a> CodegenCtx<'a> {
    pub(super) fn new(spec: &'a ComponentSpec) -> Self {
        Self {
            spec,
            next_id: 0,
            extra_defs: Vec::new(),
            root_fields: Vec::new(),
        }
    }

    pub(super) fn alloc_id(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}
