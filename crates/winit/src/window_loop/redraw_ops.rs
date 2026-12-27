//! Frame animation ticking, presenter submission, accessibility updates, and title refresh helpers
//! for `StandardWindowHost`.

use crate::frame_pacing::WindowEventHooks;
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

pub(super) fn tick_session_animations_and_hooks<H: WindowEventHooks>(
    session: &mut EngineSession,
    hooks: &mut H,
    is_drag_sel: bool,
    (lw, lh): (u32, u32),
    dt: f32,
) {
    let rs = session.reactive_session.clone();
    rs.enter(|| {
        let _ = session.tree.sync_viewport_and_media(lw as f32, lh as f32);
        if session.clock.has_active_animations() {
            let _ = session.clock.tick(dt);
        }
        session.tree.flush_pending_restyle_if_dirty();
        if session.tree.has_active_transitions() {
            let _ = session.tree.tick_transitions(dt);
        }
        if is_drag_sel && session.tree.is_text_drag_selecting() {
            let _ = session.tree.tick_pointer_drag_autoscroll(dt);
        }
        hooks.on_frame(session, dt);
    });
}

pub(super) fn present_scene_and_check_upgrade(
    session: &mut EngineSession,
    presenter: &mut Option<DesktopWindowPresenter>,
    (lw, lh): (u32, u32),
) -> bool {
    let scene_ref = &session.cached_scene;
    let mut full_buf = [krui_style::DamageRect::default(); 1];
    let (dirty, shifts) = crate::session::resolve_damage_slices(
        &session.last_frame_damage,
        lw,
        lh,
        session.scale_factor,
        &mut full_buf,
    );
    if let Some(presenter) = presenter {
        #[cfg(feature = "gpu")]
        let is_softbuffer = presenter.is_softbuffer();
        #[cfg(feature = "gpu")]
        let present_start = Instant::now();
        let presented = presenter
            .present_scene_damaged(scene_ref, dirty, shifts)
            .is_some();
        #[cfg(feature = "gpu")]
        {
            if presented && is_softbuffer {
                let present_us = present_start.elapsed().as_micros();
                session
                    .renderer
                    .observe_external_cpu_frame(scene_ref, present_us);
                session.renderer.poll_gpu_upgrade()
            } else {
                false
            }
        }
        #[cfg(not(feature = "gpu"))]
        {
            let _ = presented;
            false
        }
    } else {
        let _ = session
            .renderer
            .render_scene_damaged(scene_ref, dirty, shifts);
        false
    }
}

pub(super) fn sync_a11y_tree_if_ready(
    session: &mut EngineSession,
    a11y_adapter: &mut Option<accesskit_winit::Adapter>,
    has_pending_resize: bool,
) {
    if let Some(adapter) = a11y_adapter {
        if !has_pending_resize
            && session.tree.needs_a11y_update()
            && !session.tree.has_active_ime_preedit()
        {
            adapter.update_if_active(|| session.tree.build_a11y_tree_update());
        }
    }
}

pub(super) fn refresh_window_title<H: WindowEventHooks>(
    hooks: &mut H,
    session: &EngineSession,
    title_target: Option<(&Arc<Window>, &mut String)>,
    last_resize_event: Option<Instant>,
    (frame_us, reload_count): (u128, u64),
) {
    if last_resize_event.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(120)) {
        return;
    }
    let title_opt = session
        .reactive_session
        .enter(|| hooks.on_after_frame(session, frame_us, reload_count));
    if let Some(new_title) = title_opt {
        if let Some((win, last_title)) = title_target {
            if new_title != *last_title {
                win.set_title(&new_title);
                *last_title = new_title;
            }
        }
    }
}
