//! Top-level code generator emitting `ComponentInstance`, marker traits, and hidden port accessors.

mod component_node;
mod control_flow;
mod emit_ctx;
mod expr_gen;
mod nodes;

use crate::htmlx_parse::ParsedTemplate;
use crate::struct_analyze::{ComponentKind, ComponentSpec, FieldRole, kebab_to_pascal};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::BTreeSet;
use std::path::PathBuf;

pub(crate) struct AssetPaths {
    pub(crate) htmlx_path: PathBuf,
    pub(crate) css: Option<(PathBuf, String)>,
}

pub(crate) fn emit_component(
    spec: &ComponentSpec,
    parsed: &ParsedTemplate,
    assets: &AssetPaths,
) -> syn::Result<TokenStream> {
    let root = &parsed.root;
    let ident = &spec.ident;
    let mut child_tags = BTreeSet::new();
    expr_gen::collect_child_tags(&root.children, &mut child_tags);
    let child_types: Vec<syn::Ident> = child_tags
        .iter()
        .map(|kebab| format_ident!("{}", kebab_to_pascal(kebab)))
        .collect();

    let mut cg = emit_ctx::CodegenCtx::new(spec);
    let root_tokens = nodes::emit_root_element(&mut cg, root, ident.span())?;
    let where_clauses = build_where_clauses(spec, &child_types);
    let dep_guards = emit_dep_guards(assets);
    let marker_impl = emit_marker_impl(spec);
    let port_methods = emit_port_methods(spec, &parsed.declared_slots);
    let state_and_impl = emit_state_and_impl(StateImplInput {
        spec,
        child_types: &child_types,
        assets,
        has_slots: !parsed.declared_slots.is_empty(),
        where_clauses: &where_clauses,
        extra_defs: cg.extra_defs,
        mount_fields: cg.root_fields,
        root_tokens,
    });

    Ok(quote! {
        #[doc(hidden)]
        const UI_SINGLE_COMPONENT_PER_FILE_GUARD: () = ();

        #dep_guards
        #marker_impl
        #port_methods
        #state_and_impl
    })
}

fn build_where_clauses(spec: &ComponentSpec, child_types: &[syn::Ident]) -> Vec<TokenStream> {
    let mut clauses = Vec::new();
    if spec.kind == ComponentKind::View {
        for field in &spec.fields {
            if let FieldRole::Use { service_ty } = &field.role {
                clauses.push(quote! { __Ctx: ::ui::__private::Provide<#service_ty> });
            }
        }
    }
    for child in child_types {
        clauses.push(quote! { #child: ::ui::__private::ComponentInstance<__Ctx> });
    }
    clauses
}

fn emit_marker_impl(spec: &ComponentSpec) -> TokenStream {
    let ident = &spec.ident;
    match spec.kind {
        ComponentKind::Widget => quote! {
            impl ::ui::__private::WidgetNode for #ident {}
        },
        ComponentKind::View => {
            let has_emit = spec
                .fields
                .iter()
                .any(|f| matches!(f.role, FieldRole::Emit { .. }));
            if has_emit {
                // [Domain Why]: Emitting Views may be nested inside parents, never mounted as app roots.
                quote! {}
            } else {
                quote! {
                    impl ::ui::__private::RootViewHasNoEmit for #ident {}
                    impl<__Ctx> ::ui::__private::ViewRoot<__Ctx> for #ident
                    where
                        Self: ::ui::__private::ComponentInstance<__Ctx> + ::ui::__private::RootViewHasNoEmit,
                    {}
                }
            }
        }
    }
}

struct StateImplInput<'a> {
    spec: &'a ComponentSpec,
    child_types: &'a [syn::Ident],
    assets: &'a AssetPaths,
    has_slots: bool,
    where_clauses: &'a [TokenStream],
    extra_defs: Vec<TokenStream>,
    mount_fields: Vec<TokenStream>,
    root_tokens: emit_ctx::RootCodegen,
}

fn emit_state_and_impl(input: StateImplInput<'_>) -> TokenStream {
    let ident = &input.spec.ident;
    let mount_state_ident = format_ident!("UiMountState{}", ident);
    let where_clauses = input.where_clauses;
    let extra_defs = input.extra_defs;
    let mount_fields = input.mount_fields;
    let header_parts = build_impl_header_parts(input.spec, input.child_types, input.assets);
    let impl_body = emit_component_impl_body(
        &mount_state_ident,
        &header_parts,
        input.has_slots,
        input.spec.on_init.as_ref(),
        input.spec.before_reconcile.as_ref(),
        input.root_tokens,
    );

    quote! {
        #[doc(hidden)]
        const _: () = {
            #(#extra_defs)*

            pub struct #mount_state_ident<__Ctx>
            where
                #(#where_clauses,)*
            {
                owner_id: ::ui::__private::ComponentId,
                external_classes: ::std::vec::Vec<::std::string::String>,
                __ui_self_dirty: bool,
                __ui_child_dirty: bool,
                #(#mount_fields,)*
                _ctx: ::std::marker::PhantomData<fn(&__Ctx)>,
            }

            impl<__Ctx> ::ui::__private::ComponentInstance<__Ctx> for #ident
            where
                #(#where_clauses,)*
            {
                type MountState = #mount_state_ident<__Ctx>;
                #impl_body
            }
        };
    }
}

struct ImplHeaderParts {
    create_fields: Vec<TokenStream>,
    widget_checks: Vec<TokenStream>,
    css_register: TokenStream,
    self_job_arms: Vec<TokenStream>,
    self_emit_clears: Vec<TokenStream>,
    self_ref_flushes: Vec<TokenStream>,
    self_sheet_unmounts: Vec<TokenStream>,
}

fn build_impl_header_parts(
    spec: &ComponentSpec,
    child_types: &[syn::Ident],
    assets: &AssetPaths,
) -> ImplHeaderParts {
    let ident = &spec.ident;
    let widget_checks = if spec.kind == ComponentKind::Widget {
        child_types
            .iter()
            .map(|c| quote! { ::ui::__private::assert_widget_node::<#c>(); })
            .collect()
    } else {
        Vec::new()
    };
    let css_register = assets.css.as_ref().map_or_else(
        || quote! {},
        |(_, scoped)| {
            let scope_key = format!("{}::{}", spec.kebab_tag, ident);
            quote! {
                __tree.register_scoped_stylesheet(
                    ::std::concat!(::std::module_path!(), "::", #scope_key),
                    #scoped,
                );
            }
        },
    );
    let self_emit_clears: Vec<TokenStream> = spec
        .fields
        .iter()
        .filter_map(|f| match f.role {
            FieldRole::Emit { .. } => {
                let fid = &f.ident;
                Some(quote! { let _ = self.#fid.__drain(); })
            }
            _ => None,
        })
        .collect();
    let self_ref_flushes: Vec<TokenStream> = spec
        .fields
        .iter()
        .filter_map(|f| match f.role {
            FieldRole::NodeRef => {
                let fid = &f.ident;
                Some(quote! { self.#fid.__flush_commands(__tree); })
            }
            FieldRole::StylesheetSlot => {
                let fid = &f.ident;
                Some(quote! { self.#fid.__flush(__tree); })
            }
            _ => None,
        })
        .collect();
    let self_sheet_unmounts: Vec<TokenStream> = spec
        .fields
        .iter()
        .filter_map(|f| match f.role {
            FieldRole::StylesheetSlot => {
                let fid = &f.ident;
                Some(quote! { self.#fid.__unmount(__tree); })
            }
            _ => None,
        })
        .collect();
    ImplHeaderParts {
        create_fields: emit_create_fields(spec),
        widget_checks,
        css_register,
        self_job_arms: emit_self_job_arms(spec),
        self_emit_clears,
        self_ref_flushes,
        self_sheet_unmounts,
    }
}

fn emit_component_impl_body(
    mount_state_ident: &syn::Ident,
    parts: &ImplHeaderParts,
    has_slots: bool,
    on_init: Option<&syn::Ident>,
    before_reconcile: Option<&syn::Ident>,
    root_tokens: emit_ctx::RootCodegen,
) -> TokenStream {
    let create_fields = &parts.create_fields;
    let widget_checks = &parts.widget_checks;
    let css_register = &parts.css_register;
    let self_job_arms = &parts.self_job_arms;
    let self_emit_clears = &parts.self_emit_clears;
    let self_ref_flushes = &parts.self_ref_flushes;
    let self_sheet_unmounts = &parts.self_sheet_unmounts;
    let emit_ctx::RootCodegen {
        node_expr,
        field_inits,
        mount,
        dispatch,
        apply_job,
        drain_emits,
        clear_emits,
        reconcile,
        unmount,
        flush_cmds,
        sync_external_classes,
        slot_lookup,
    } = root_tokens;
    let slot_anchor_fn = if has_slots {
        quote! {
            fn __slot_anchor(
                __state: &Self::MountState,
                __slot_name: &str,
            ) -> ::std::option::Option<::ui::__private::SlotAnchor> {
                #slot_lookup
                ::std::option::Option::None
            }
        }
    } else {
        quote! {}
    };
    let before_reconcile_call = before_reconcile.map_or_else(
        || quote! {},
        |hook| {
            quote! {
                if __state.__ui_self_dirty {
                    self.#hook();
                }
            }
        },
    );
    let mount_and_lifecycle = emit_mount_and_lifecycle(
        mount_state_ident,
        css_register,
        &field_inits,
        &mount,
        &node_expr,
        &sync_external_classes,
    );
    let job_and_emit = emit_job_and_emit_methods(
        self_job_arms,
        self_emit_clears,
        &apply_job,
        &drain_emits,
        &clear_emits,
    );

    let create_fn = emit_create_fn(widget_checks, create_fields, on_init);

    quote! {
        #create_fn

        #mount_and_lifecycle

        fn dispatch_event(
            &mut self,
            __state: &mut Self::MountState,
            __event: &::ui::__private::DispatchedEvent,
            __ctx: &__Ctx,
            __runtime: &::ui::__private::RuntimeHandle,
        ) -> bool {
            #dispatch
            false
        }

        #job_and_emit

        fn needs_reconcile(&self, __state: &Self::MountState) -> bool {
            __state.__ui_self_dirty || __state.__ui_child_dirty
        }

        fn mark_self_dirty(&mut self, __state: &mut Self::MountState) {
            __state.__ui_self_dirty = true;
        }

        fn reconcile(
            &mut self,
            __state: &mut Self::MountState,
            __tree: &mut dyn ::ui::__private::RetainedTreeBridge,
            __ctx: &__Ctx,
            __runtime: &::ui::__private::RuntimeHandle,
        ) {
            if !__state.__ui_self_dirty && !__state.__ui_child_dirty {
                return;
            }
            ::ui::__private::__record_turn_diff_visit();
            #before_reconcile_call
            #reconcile
            __state.__ui_self_dirty = false;
            __state.__ui_child_dirty = false;
        }

        fn unmount(
            mut self,
            __state: Self::MountState,
            __tree: &mut dyn ::ui::__private::RetainedTreeBridge,
        ) {
            #(#self_sheet_unmounts)*
            #unmount
        }

        fn flush_node_commands(
            &mut self,
            __state: &mut Self::MountState,
            __tree: &mut dyn ::ui::__private::RetainedTreeBridge,
        ) {
            #(#self_ref_flushes)*
            #flush_cmds
        }

        #slot_anchor_fn
    }
}

fn emit_create_fn(
    widget_checks: &[TokenStream],
    create_fields: &[TokenStream],
    on_init: Option<&syn::Ident>,
) -> TokenStream {
    let create_body = match on_init {
        Some(init_fn) => quote! {
            let mut __me = Self { #(#create_fields,)* };
            __me.#init_fn();
            __me
        },
        None => quote! { Self { #(#create_fields,)* } },
    };
    quote! {
        fn create(
            __ctx: &__Ctx,
            __owner_id: ::ui::__private::ComponentId,
            __runtime: &::ui::__private::RuntimeHandle,
        ) -> Self {
            #(#widget_checks)*
            #create_body
        }
    }
}

fn emit_job_and_emit_methods(
    self_job_arms: &[TokenStream],
    self_emit_clears: &[TokenStream],
    apply_job: &TokenStream,
    drain_emits: &TokenStream,
    clear_emits: &TokenStream,
) -> TokenStream {
    quote! {
        fn apply_completed_job(
            &mut self,
            __state: &mut Self::MountState,
            mut __job: ::ui::__private::CompletedJob,
        ) -> ::std::option::Option<::ui::__private::CompletedJob> {
            if __job.owner_id == __state.owner_id {
                __state.__ui_self_dirty = true;
                match __job.slot_id {
                    #(#self_job_arms,)*
                    _ => {}
                }
                return ::std::option::Option::None;
            }
            let mut __pending = ::std::option::Option::Some(__job);
            #apply_job
            __pending
        }

        fn drain_child_emits(&mut self, __state: &mut Self::MountState) -> bool {
            let mut __did = false;
            #drain_emits
            __did
        }

        fn clear_pending_emits(&mut self, __state: &mut Self::MountState) {
            #(#self_emit_clears)*
            #clear_emits
        }
    }
}

fn emit_mount_and_lifecycle(
    mount_state_ident: &syn::Ident,
    css_register: &TokenStream,
    field_inits: &[TokenStream],
    mount: &TokenStream,
    node_expr: &TokenStream,
    sync_external_classes: &TokenStream,
) -> TokenStream {
    quote! {
        fn mount(
            &mut self,
            __owner_id: ::ui::__private::ComponentId,
            __tree: &mut dyn ::ui::__private::RetainedTreeBridge,
            __parent: ::std::option::Option<::ui::__private::BridgeNodeId>,
            __ctx: &__Ctx,
            __runtime: &::ui::__private::RuntimeHandle,
        ) -> Self::MountState {
            #css_register
            let external_classes: ::std::vec::Vec<::std::string::String> = ::std::vec::Vec::new();
            #mount
            #mount_state_ident {
                owner_id: __owner_id,
                external_classes,
                __ui_self_dirty: true,
                __ui_child_dirty: false,
                #(#field_inits,)*
                _ctx: ::std::marker::PhantomData,
            }
        }

        fn root_node(__state: &Self::MountState) -> ::ui::__private::BridgeNodeId {
            #node_expr
        }

        fn set_external_classes(
            &mut self,
            __state: &mut Self::MountState,
            __classes: &[&str],
            __tree: &mut dyn ::ui::__private::RetainedTreeBridge,
        ) {
            __state.external_classes.clear();
            for &__cls in __classes {
                if !__cls.is_empty() {
                    __state.external_classes.push(::std::string::String::from(__cls));
                }
            }
            #sync_external_classes
        }
    }
}

fn emit_dep_guards(assets: &AssetPaths) -> TokenStream {
    let htmlx_str = assets.htmlx_path.to_string_lossy().into_owned();
    let css_guard = assets.css.as_ref().map(|(path, _)| {
        let css_str = path.to_string_lossy().into_owned();
        quote! { const _: &str = ::std::include_str!(#css_str); }
    });
    quote! {
        const _: &str = ::std::include_str!(#htmlx_str);
        #css_guard
    }
}

fn emit_port_methods(
    spec: &ComponentSpec,
    declared_slots: &BTreeSet<Option<String>>,
) -> TokenStream {
    let ident = &spec.ident;
    let mut methods = Vec::new();
    for field in &spec.fields {
        let fname = &field.ident;
        match &field.role {
            FieldRole::Prop { inner_ty } => {
                let setter = format_ident!("__ui_set_prop_{}", fname);
                let slot_getter = format_ident!("__ui_prop_slot_{}", fname);
                let sync_setter = format_ident!("__ui_sync_prop_{}", fname);
                let sync_body = match &field.two_way_emit {
                    Some(emit_ident) => quote! {
                        if let ::std::option::Option::Some(__val) = self.#emit_ident.__last_cloned() {
                            if *__target != __val {
                                *__target = __val;
                                return true;
                            }
                        }
                        false
                    },
                    None => quote! {
                        let _ = __target;
                        false
                    },
                };
                methods.push(quote! {
                    #[doc(hidden)]
                    pub fn #setter(
                        &mut self,
                        _: ::ui::__private::PortAccessToken,
                        __next: &#inner_ty,
                    ) -> bool {
                        self.#fname.__update_if_changed(__next)
                    }

                    #[doc(hidden)]
                    pub fn #slot_getter(
                        &mut self,
                        _: ::ui::__private::PortAccessToken,
                    ) -> &mut ::ui::__private::Prop<#inner_ty> {
                        &mut self.#fname
                    }

                    #[doc(hidden)]
                    pub fn #sync_setter(
                        &mut self,
                        _: ::ui::__private::PortAccessToken,
                        __target: &mut #inner_ty,
                    ) -> bool {
                        #sync_body
                    }
                });
            }
            FieldRole::Emit { payload_ty } => {
                let drainer = format_ident!("__ui_drain_emit_{}", fname);
                methods.push(quote! {
                    #[doc(hidden)]
                    pub fn #drainer(
                        &mut self,
                        _: ::ui::__private::PortAccessToken,
                    ) -> ::std::vec::Drain<'_, #payload_ty> {
                        self.#fname.__drain()
                    }
                });
            }
            FieldRole::Use { .. }
            | FieldRole::Job { .. }
            | FieldRole::NodeRef
            | FieldRole::StylesheetSlot
            | FieldRole::Local => {}
        }
    }
    for slot in declared_slots {
        let (method, slot_key) = match slot {
            None => (format_ident!("__ui_slot_default"), ""),
            Some(name) => (
                format_ident!(
                    "__ui_slot_named_{}",
                    crate::struct_analyze::kebab_to_snake(name)
                ),
                name.as_str(),
            ),
        };
        methods.push(quote! {
            #[doc(hidden)]
            pub fn #method<__Ctx>(
                &self,
                _: ::ui::__private::PortAccessToken,
                __state: &<Self as ::ui::__private::ComponentInstance<__Ctx>>::MountState,
            ) -> ::std::option::Option<::ui::__private::SlotAnchor>
            where
                Self: ::ui::__private::ComponentInstance<__Ctx>,
            {
                <Self as ::ui::__private::ComponentInstance<__Ctx>>::__slot_anchor(__state, #slot_key)
            }
        });
    }
    if methods.is_empty() {
        quote! {}
    } else {
        quote! { impl #ident { #(#methods)* } }
    }
}

fn emit_create_fields(spec: &ComponentSpec) -> Vec<TokenStream> {
    spec.fields
        .iter()
        .map(|field| {
            let fname = &field.ident;
            let default_val = field.default_expr.as_ref().map(|expr| {
                if field.is_string_ty
                    && let syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(s),
                        ..
                    }) = expr
                {
                    quote! { ::std::string::String::from(#s) }
                } else {
                    quote! { (#expr) }
                }
            });
            match &field.role {
                FieldRole::Prop { .. } => match default_val {
                    Some(v) => quote! { #fname: ::ui::__private::Prop::__with_default(#v) },
                    None => quote! { #fname: ::ui::__private::Prop::default() },
                },
                FieldRole::Emit { .. } => quote! { #fname: ::ui::__private::Emit::default() },
                FieldRole::Use { service_ty } => quote! {
                    #fname: <__Ctx as ::ui::__private::Provide<#service_ty>>::provide(__ctx)
                },
                FieldRole::Job { slot_id } => quote! {
                    #fname: ::ui::__private::Job::<Self>::__new_bound(__owner_id, #slot_id, __runtime.clone())
                },
                FieldRole::NodeRef => quote! { #fname: ::ui::NodeRef::default() },
                FieldRole::StylesheetSlot => quote! { #fname: ::std::default::Default::default() },
                FieldRole::Local => match default_val {
                    Some(v) => quote! { #fname: #v },
                    None => quote! { #fname: ::std::default::Default::default() },
                },
            }
        })
        .collect()
}

pub(super) fn parse_ident(raw: &str, span: proc_macro2::Span) -> syn::Result<syn::Ident> {
    syn::parse_str::<syn::Ident>(raw)
        .map_err(|_| syn::Error::new(span, format!("invalid Rust identifier `{raw}` in `.htmlx`")))
}

fn emit_self_job_arms(spec: &ComponentSpec) -> Vec<TokenStream> {
    spec.fields
        .iter()
        .filter_map(|field| match field.role {
            FieldRole::Job { slot_id } => {
                let fname = &field.ident;
                Some(quote! {
                    #slot_id => {
                        if self.#fname.__finish_if_current(__job.generation) {
                            (__job.apply)(self);
                        }
                    }
                })
            }
            _ => None,
        })
        .collect()
}
