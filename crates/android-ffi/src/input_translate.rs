//! Single translation boundary converting Android JNI / Wear inputs into [`HostInputEvent`].

use krui_host_api::{HostImeCommand, HostInputEvent};
use krui_ui_types::{NodeId, TouchPhaseKind};

/// Builds a normalized [`HostInputEvent::Touch`] from Android pointer coordinates and scale factor.
pub(crate) fn translate_touch(
    pointer_id: u64,
    phase: TouchPhaseKind,
    x_px: f32,
    y_px: f32,
    scale_factor: f32,
    dt_seconds: f32,
) -> HostInputEvent {
    let s = scale_factor.max(1.0);
    let dt = if dt_seconds.is_finite() {
        dt_seconds.max(0.0)
    } else {
        0.0
    };
    HostInputEvent::Touch {
        id: pointer_id,
        phase,
        x: x_px / s,
        y: y_px / s,
        dt_secs: dt,
    }
}

/// Wraps a platform-neutral [`HostImeCommand`] into [`HostInputEvent::Ime`].
pub(crate) fn translate_ime(cmd: HostImeCommand) -> HostInputEvent {
    HostInputEvent::Ime(cmd)
}

/// Translates a Wear OS rotary crown step targeting `node_id` into [`HostInputEvent::FocusNode`].
pub(crate) fn translate_focus_node(node_id: NodeId) -> HostInputEvent {
    HostInputEvent::FocusNode(node_id)
}
