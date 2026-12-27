//! Stylo cascade synchronization, pseudo-element DOM maintenance, layout modes, transitions, and animations.

pub(crate) mod clip_path_resolve;
pub(crate) mod clip_shape;
pub(crate) mod content_box;
pub(crate) mod content_visibility;
pub(crate) mod flip;
pub(crate) mod image_dedup;
pub(crate) mod insets;
pub(crate) mod keyframes_driver;
pub(crate) mod layout_modes;
pub(crate) mod lifecycle;
pub(crate) mod perspective_geom;
pub(crate) mod pointer_vars;
pub(crate) mod pseudo_sync;
pub(crate) mod resolver;
pub(crate) mod restyle_sync;
pub(crate) mod semantic_visibility;
pub(crate) mod stacking_env;
pub(crate) mod sticky_pos;
pub(crate) mod style_state;
pub(crate) mod sync;
pub(crate) mod transitions;
pub(crate) mod transitions_layout;
pub(crate) mod viewport_quarantine;
mod viewport_quarantine_geom;
pub(crate) mod world_geom;
pub(crate) mod world_rects;
