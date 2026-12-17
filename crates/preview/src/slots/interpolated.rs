//! Shared interpolated static/dynamic text-part slot binder for `krui-preview`.

use crate::eval::eval_interpolated_parts;
use krui_compiler::CompiledTextPart;
use krui_core::{NodeId, RegistryRef, ViewTree};

pub(crate) fn bind_interpolated(
    tree: &mut ViewTree,
    node_id: NodeId,
    parts: &[CompiledTextPart],
    registry: &RegistryRef,
    set_static: fn(&mut ViewTree, NodeId, &str),
    bind_dyn: fn(&mut ViewTree, NodeId, Box<dyn Fn() -> String>),
) {
    if parts.is_empty() {
        return;
    }
    let has_dyn = parts
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        let mut combined = String::new();
        for p in parts {
            if let CompiledTextPart::Static(s) = p {
                combined.push_str(s);
            }
        }
        set_static(tree, node_id, &combined);
    } else {
        let owned_parts = parts.to_vec();
        let reg = registry.clone();
        bind_dyn(
            tree,
            node_id,
            Box::new(move || eval_interpolated_parts(&owned_parts, reg.as_ref(), true)),
        );
    }
}
