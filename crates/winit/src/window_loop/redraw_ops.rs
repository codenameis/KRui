//! Frame presentation, accessibility updates, and title refresh helpers for `StandardWindowHost`.

use crate::frame_pacing::WindowEventHooks;
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{HostedApp, NextFrame};
use krui_ui_types::Timestamp;
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

pub(super) fn present_scene_and_check_upgrade<A: HostedApp>(
    session: &mut EngineSession<A>,
    presenter: &mut Option<DesktopWindowPresenter>,
    now: Timestamp,
) -> (bool, NextFrame, krui_host_api::PlatformOutput) {
    session.present_frame(now, |renderer, scene, dirty, shifts| {
        if let Some(presenter) = presenter {
            #[cfg(feature = "gpu")]
            let is_softbuffer = presenter.is_softbuffer();
            #[cfg(feature = "gpu")]
            let present_start = Instant::now();
            let presented = presenter
                .present_scene_damaged(scene, dirty, shifts)
                .is_some();
            #[cfg(feature = "gpu")]
            {
                if presented && is_softbuffer {
                    let present_us = present_start.elapsed().as_micros();
                    renderer.observe_external_cpu_frame(scene, present_us);
                    renderer.poll_gpu_upgrade()
                } else {
                    false
                }
            }
            #[cfg(not(feature = "gpu"))]
            {
                let _ = (presented, renderer);
                false
            }
        } else {
            let _ = renderer.render_scene_damaged(scene, dirty, shifts);
            false
        }
    })
}

pub(super) fn sync_a11y_tree_if_ready<A: HostedApp>(
    session: &mut EngineSession<A>,
    a11y_adapter: &mut Option<accesskit_winit::Adapter>,
    a11y_dirty: &mut bool,
    has_pending_resize: bool,
) {
    if let Some(adapter) = a11y_adapter {
        if *a11y_dirty && !has_pending_resize && !session.last_platform.ime.state.has_preedit() {
            adapter.update_if_active(|| session.app_mut().semantics().into_accesskit_update());
            *a11y_dirty = false;
        }
    }
}

pub(super) fn refresh_window_title<A: HostedApp, H: WindowEventHooks<A>>(
    hooks: &mut H,
    session: &EngineSession<A>,
    title_target: Option<(&Arc<Window>, &mut String)>,
    last_resize_event: Option<Instant>,
    (frame_us, reload_count): (u128, u64),
) {
    if last_resize_event.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(120)) {
        return;
    }
    if let Some(new_title) = hooks.on_after_frame(session, frame_us, reload_count) {
        if let Some((win, last_title)) = title_target {
            if new_title != *last_title {
                win.set_title(&new_title);
                *last_title = new_title;
            }
        }
    }
}
