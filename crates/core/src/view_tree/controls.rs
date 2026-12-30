//! Interactive widget controls, forms, submit/reset, `<select>` popups, HTML5 semantics, and AccessKit A11y.

pub(crate) mod focus_transition;
pub(crate) mod form_submit;
pub(crate) mod forms;
pub(crate) mod select_popup;
pub(crate) mod semantics;
mod widgets;

pub(crate) use widgets::{
    CHECKABLE_DEFAULT_SIZE_PX, CheckedCallback, ControlActivationCallbacks, ControlIndicatorCtx,
    IndicatorLayer, SLIDER_DEFAULT_HEIGHT_PX, SLIDER_DEFAULT_MIN_WIDTH_PX, SliderUpdateMode,
    StringValCallback, activate_control_node, apply_slider_pointer_at,
    emit_control_indicator_primitives, format_range_value, parse_and_clamp_range_value,
    quantize_range_value, resolve_label_target_node, sanitize_range_bounds, select_radio_in_group,
    step_focused_control, take_slider_release_change,
};
