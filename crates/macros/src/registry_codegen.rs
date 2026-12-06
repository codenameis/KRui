//! Metadata-rich `Registry` and method/action dispatch codegen (`preview` + `debug_assertions` only).
//!
//! Emits zero code unless `feature = "preview"` is active on `krui-macros`, and gates every
//! generated implementation with `#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]`
//! so release and WASM builds incur 0% binary/runtime overhead.

use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{FnArg, ImplItem, ItemImpl, Pat, ReturnType, Type};

fn emit_probe_marker_use() -> TokenStream2 {
    quote! {
        use krui::__private::ui_types::RegistryFieldFallback as _;
        struct __KruiProbeMarker;
        let _ = krui::__private::ui_types::ScopeFieldProbe(&__KruiProbeMarker).probe_field();
    }
}

fn emit_registry_get_and_signal(
    field_names: &[String],
    field_idents: &[&syn::Ident],
) -> (TokenStream2, TokenStream2) {
    let probe_marker = emit_probe_marker_use();
    let get_fn = quote! {
        fn get(&self, path: &str) -> ::std::option::Option<krui::__private::ui_types::Value> {
            #probe_marker
            let (head, tail) = match path.split_once(".") {
                ::std::option::Option::Some((h, t)) => (h, ::std::option::Option::Some(t)),
                ::std::option::Option::None => (path, ::std::option::Option::None),
            };
            match head {
                #(
                    #field_names => {
                        let (_, val_opt) = krui::__private::ui_types::ScopeFieldProbe(&self.#field_idents).probe_field();
                        let val = val_opt?;
                        if let ::std::option::Option::Some(rest) = tail {
                            if let krui::__private::ui_types::Value::Record(sub) = val {
                                return sub.get(rest);
                            }
                            return ::std::option::Option::None;
                        }
                        ::std::option::Option::Some(val)
                    }
                )*
                _ => ::std::option::Option::None,
            }
        }
    };
    let signal_fn = quote! {
        fn signal(&self, path: &str) -> ::std::option::Option<krui::__private::ui_types::DynSignal> {
            #probe_marker
            let (head, tail) = match path.split_once(".") {
                ::std::option::Option::Some((h, t)) => (h, ::std::option::Option::Some(t)),
                ::std::option::Option::None => (path, ::std::option::Option::None),
            };
            match head {
                #(
                    #field_names => {
                        let (sig_opt, val_opt) = krui::__private::ui_types::ScopeFieldProbe(&self.#field_idents).probe_field();
                        if let ::std::option::Option::Some(rest) = tail {
                            if let ::std::option::Option::Some(krui::__private::ui_types::Value::Record(sub)) = val_opt {
                                return sub.signal(rest);
                            }
                            if let ::std::option::Option::Some(sig) = sig_opt {
                                if let krui::__private::ui_types::Value::Record(sub) = sig.get() {
                                    return sub.signal(rest);
                                }
                            }
                            return ::std::option::Option::None;
                        }
                        sig_opt
                    }
                )*
                _ => ::std::option::Option::None,
            }
        }
    };
    (get_fn, signal_fn)
}

fn emit_registry_call_validate_and_meta(
    field_names: &[String],
    field_idents: &[&syn::Ident],
    is_props: &[bool],
) -> TokenStream2 {
    let probe_marker = emit_probe_marker_use();
    quote! {
        fn call(
            &self,
            name: &str,
            args: &[krui::__private::ui_types::Value],
        ) -> ::std::result::Result<krui::__private::ui_types::Value, krui::__private::ui_types::CallError> {
            use krui::__private::ui_types::RegistryMethodDispatchFallback as _;
            if let ::std::option::Option::Some((head, tail)) = name.split_once(".") {
                if let ::std::option::Option::Some(krui::__private::ui_types::Value::Record(sub)) = self.get(head) {
                    return sub.call(tail, args);
                }
            }
            if let ::std::option::Option::Some(res) = self.__krui_dispatch_method(name, args) {
                return res;
            }
            if let ::std::option::Option::Some(krui::__private::ui_types::Value::Command(cmd)) = self.get(name) {
                if !args.is_empty() {
                    return ::std::result::Result::Err(krui::__private::ui_types::CallError::ArityMismatch {
                        method: name.to_string(),
                        expected: 0,
                        actual: args.len(),
                    });
                }
                cmd.execute();
                return ::std::result::Result::Ok(krui::__private::ui_types::Value::Unit);
            }
            ::std::result::Result::Err(krui::__private::ui_types::CallError::UnknownMethod(name.to_string()))
        }

        fn validate_call(
            &self,
            name: &str,
            args: &[krui::__private::ui_types::Value],
        ) -> ::std::result::Result<krui::__private::ui_types::Value, krui::__private::ui_types::CallError> {
            use krui::__private::ui_types::RegistryMethodDispatchFallback as _;
            if let ::std::option::Option::Some((head, tail)) = name.split_once(".") {
                if let ::std::option::Option::Some(krui::__private::ui_types::Value::Record(sub)) = self.get(head) {
                    return sub.validate_call(tail, args);
                }
            }
            if let ::std::option::Option::Some(res) = self.__krui_validate_method(name, args) {
                return res;
            }
            if let ::std::option::Option::Some(krui::__private::ui_types::Value::Command(_)) = self.get(name) {
                if !args.is_empty() {
                    return ::std::result::Result::Err(krui::__private::ui_types::CallError::ArityMismatch {
                        method: name.to_string(),
                        expected: 0,
                        actual: args.len(),
                    });
                }
                return ::std::result::Result::Ok(krui::__private::ui_types::Value::Unit);
            }
            ::std::result::Result::Err(krui::__private::ui_types::CallError::UnknownMethod(name.to_string()))
        }

        fn list_fields(&self) -> ::std::vec::Vec<krui::__private::ui_types::FieldMeta> {
            #probe_marker
            ::std::vec![
                #(
                    (&krui::__private::ui_types::ScopeFieldProbe(&self.#field_idents))
                        .probe_field_meta(#field_names, #is_props)
                ),*
            ]
        }

        fn list_actions(&self) -> ::std::vec::Vec<krui::__private::ui_types::ActionMeta> {
            use krui::__private::ui_types::RegistryMethodDispatchFallback as _;
            self.__krui_list_actions()
        }
    }
}

pub(crate) fn emit_struct_registry_impl(
    struct_name: &syn::Ident,
    field_specs: &[(&syn::Ident, bool)],
    readonly_try_from: bool,
) -> TokenStream2 {
    if !cfg!(feature = "preview") {
        return quote! {};
    }
    let field_idents: Vec<&syn::Ident> = field_specs.iter().map(|(id, _)| *id).collect();
    let field_names: Vec<String> = field_idents.iter().map(|id| id.to_string()).collect();
    let is_props: Vec<bool> = field_specs.iter().map(|(_, p)| *p).collect();
    let (get_fn, signal_fn) = emit_registry_get_and_signal(&field_names, &field_idents);
    let methods_tail = emit_registry_call_validate_and_meta(&field_names, &field_idents, &is_props);
    let readonly_impl = if readonly_try_from {
        quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            impl krui::__private::ui_types::TryFromRegistryValue for #struct_name {
                fn try_from_registry_value(
                    _value: &krui::__private::ui_types::Value,
                ) -> ::std::option::Option<Self> {
                    ::std::option::Option::None
                }
            }
        }
    } else {
        quote! {}
    };

    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl krui::__private::ui_types::Registry for #struct_name {
            #get_fn
            #signal_fn
            #methods_tail
        }

        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl krui::__private::ui_types::RegistryFieldExt for #struct_name
        where
            Self: ::std::clone::Clone + 'static,
        {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::Value::Record(
                    ::std::rc::Rc::new(::std::clone::Clone::clone(self)),
                ))
            }
        }

        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl krui::__private::ui_types::IntoRegistryValue for #struct_name
        where
            Self: 'static,
        {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                krui::__private::ui_types::Value::Record(::std::rc::Rc::new(self))
            }
        }
        #readonly_impl
    }
}

fn extract_dispatchable_method_params(sig: &syn::Signature) -> Option<Vec<&Type>> {
    let m_name = sig.ident.to_string();
    if m_name == "new" || m_name == "render" || m_name.starts_with("__krui") {
        return None;
    }
    let Some(FnArg::Receiver(recv)) = sig.inputs.first() else {
        return None;
    };
    if recv.mutability.is_some() {
        return None;
    }
    let mut param_types = Vec::new();
    for arg in sig.inputs.iter().skip(1) {
        match arg {
            FnArg::Typed(pat_ty) => {
                if matches!(&*pat_ty.ty, Type::Reference(_))
                    || !matches!(&*pat_ty.pat, Pat::Ident(_))
                {
                    return None;
                }
                param_types.push(&*pat_ty.ty);
            }
            FnArg::Receiver(_) => return None,
        }
    }
    Some(param_types)
}

fn build_method_dispatch_arms(
    sig: &syn::Signature,
) -> Option<(TokenStream2, TokenStream2, Option<String>)> {
    let param_types = extract_dispatchable_method_params(sig)?;
    let m_ident = &sig.ident;
    let m_name = m_ident.to_string();
    let expected_arity = param_types.len();
    let zero_arg_action = (expected_arity == 0).then(|| m_name.clone());
    let arg_extractions: Vec<TokenStream2> = param_types
        .iter()
        .enumerate()
        .map(|(idx, pty)| {
            quote! {
                <#pty as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(&args[#idx])
                    .ok_or_else(|| krui::__private::ui_types::CallError::TypeMismatch {
                        method: #m_name.to_string(),
                        arg_index: #idx,
                        expected: ::std::any::type_name::<#pty>(),
                        actual: ::std::format!("{:?}", args[#idx]),
                    })?
            }
        })
        .collect();
    let call_expr = match &sig.output {
        ReturnType::Default => quote! {
            self.#m_ident(#(#arg_extractions),*);
            ::std::result::Result::Ok(krui::__private::ui_types::Value::Unit)
        },
        ReturnType::Type(_, _) => quote! {
            let res = self.#m_ident(#(#arg_extractions),*);
            ::std::result::Result::Ok(krui::__private::ui_types::IntoRegistryValue::into_registry_value(res))
        },
    };
    let call_arm = quote! {
        #m_name => {
            if args.len() != #expected_arity {
                return ::std::option::Option::Some(::std::result::Result::Err(
                    krui::__private::ui_types::CallError::ArityMismatch {
                        method: #m_name.to_string(),
                        expected: #expected_arity,
                        actual: args.len(),
                    },
                ));
            }
            ::std::option::Option::Some((|| -> ::std::result::Result<
                krui::__private::ui_types::Value,
                krui::__private::ui_types::CallError,
            > { #call_expr })())
        }
    };
    let validate_arm = quote! {
        #m_name => {
            if args.len() != #expected_arity {
                return ::std::option::Option::Some(::std::result::Result::Err(
                    krui::__private::ui_types::CallError::ArityMismatch {
                        method: #m_name.to_string(),
                        expected: #expected_arity,
                        actual: args.len(),
                    },
                ));
            }
            ::std::option::Option::Some((|| -> ::std::result::Result<
                krui::__private::ui_types::Value,
                krui::__private::ui_types::CallError,
            > {
                #(let _ = #arg_extractions;)*
                ::std::result::Result::Ok(krui::__private::ui_types::Value::Unit)
            })())
        }
    };
    Some((call_arm, validate_arm, zero_arg_action))
}

pub(crate) fn emit_impl_dispatch_helper(item_impl: &ItemImpl) -> TokenStream2 {
    if !cfg!(feature = "preview") {
        return quote! {};
    }
    let self_ty = &item_impl.self_ty;
    let (impl_generics, _, where_clause) = item_impl.generics.split_for_impl();
    let mut arms = Vec::new();
    let mut validate_arms = Vec::new();
    let mut action_names = Vec::new();

    for item in &item_impl.items {
        if let ImplItem::Fn(method) = item {
            if let Some((call_arm, validate_arm, act_opt)) = build_method_dispatch_arms(&method.sig)
            {
                arms.push(call_arm);
                validate_arms.push(validate_arm);
                if let Some(act) = act_opt {
                    action_names.push(act);
                }
            }
        }
    }

    let dead_code_anchors = emit_impl_dead_code_anchors(item_impl);

    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_generics #self_ty #where_clause {
            #[doc(hidden)]
            pub fn __krui_dispatch_method(
                &self,
                name: &str,
                args: &[krui::__private::ui_types::Value],
            ) -> ::std::option::Option<
                ::std::result::Result<
                    krui::__private::ui_types::Value,
                    krui::__private::ui_types::CallError,
                >,
            > {
                match name {
                    #(#arms)*
                    _ => ::std::option::Option::None,
                }
            }

            #[doc(hidden)]
            pub fn __krui_validate_method(
                &self,
                name: &str,
                args: &[krui::__private::ui_types::Value],
            ) -> ::std::option::Option<
                ::std::result::Result<
                    krui::__private::ui_types::Value,
                    krui::__private::ui_types::CallError,
                >,
            > {
                match name {
                    #(#validate_arms)*
                    _ => ::std::option::Option::None,
                }
            }

            #[doc(hidden)]
            pub fn __krui_list_actions(
                &self,
            ) -> ::std::vec::Vec<krui::__private::ui_types::ActionMeta> {
                ::std::vec![
                    #(
                        krui::__private::ui_types::ActionMeta {
                            name: #action_names.to_string(),
                            arg_count: 0,
                        }
                    ),*
                ]
            }
        }
        #dead_code_anchors
    }
}

fn emit_impl_dead_code_anchors(item_impl: &ItemImpl) -> TokenStream2 {
    if !item_impl.generics.params.is_empty() {
        return quote! {};
    }
    let self_ty = &item_impl.self_ty;
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        const _: fn(
            &#self_ty,
            &str,
            &[krui::__private::ui_types::Value],
        ) -> ::std::option::Option<
            ::std::result::Result<
                krui::__private::ui_types::Value,
                krui::__private::ui_types::CallError,
            >,
        > = <#self_ty>::__krui_dispatch_method;
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        const _: fn(
            &#self_ty,
            &str,
            &[krui::__private::ui_types::Value],
        ) -> ::std::option::Option<
            ::std::result::Result<
                krui::__private::ui_types::Value,
                krui::__private::ui_types::CallError,
            >,
        > = <#self_ty>::__krui_validate_method;
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        const _: fn(&#self_ty) -> ::std::vec::Vec<krui::__private::ui_types::ActionMeta> =
            <#self_ty>::__krui_list_actions;
    }
}
