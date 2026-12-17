//! Slim `#[state_holder]` for pure-CSS ThemePack (`Material`/`Tailwind`),
//! color scheme (`System`/`Light`/`Dark`), and global motion-pause controls.

use crate::services::{ColorSchemeMode, ShowcaseShellService, ThemePack};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ThemeState {
    pub theme: AsyncWatch<ThemePack>,
    pub color_scheme_mode: AsyncWatch<ColorSchemeMode>,
    pub color_scheme_label: Signal<String>,
    pub animations_paused: Signal<bool>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ThemeState {
    /// Constructs [`ThemeState`] subscribed to shell theme/scheme/motion streams.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial_theme = service.theme();
        let initial_scheme = service.color_scheme_mode();
        let theme = AsyncWatch::from_stream(initial_theme, service.subscribe_theme());
        let color_scheme_mode =
            AsyncWatch::from_stream(initial_scheme, service.subscribe_color_scheme());
        let color_scheme_label = Signal::new(initial_scheme.label().to_string());
        let anim_watch = AsyncWatch::from_stream(
            service.animations_paused(),
            service.subscribe_animations_paused(),
        );
        let animations_paused = Signal::new(anim_watch.get_untracked());

        Effect::new(move || {
            color_scheme_label.set(color_scheme_mode.get().label().to_string());
        });
        Effect::new(move || {
            animations_paused.set(anim_watch.get());
        });

        Self {
            theme,
            color_scheme_mode,
            color_scheme_label,
            animations_paused,
            service,
        }
    }

    /// Selects a pure-CSS [`ThemePack`] (`Material` | `Tailwind`).
    pub fn select_theme(&self, pack: ThemePack) {
        self.service.select_theme_pack(pack);
        self.service.publish_status(format!(
            "테마 변경: {} (순수 CSS 0-relayout)",
            pack.display_name()
        ));
    }

    /// Cycles color scheme preference (`Auto -> Light -> Dark -> Auto`).
    pub fn cycle_color_scheme_mode(&self) {
        let next = self.service.color_scheme_mode().next();
        self.service.set_color_scheme_mode(next);
        self.service
            .publish_status(format!("색상 스킴: {}", next.label()));
    }

    /// Toggles explicit Light / Dark mode.
    pub fn toggle_dark_mode(&self) {
        let next = if self.service.color_scheme_mode() == ColorSchemeMode::Dark {
            ColorSchemeMode::Light
        } else {
            ColorSchemeMode::Dark
        };
        self.service.set_color_scheme_mode(next);
        self.service
            .publish_status(format!("색상 스킴: {}", next.label()));
    }

    /// Toggles global reduced-motion / animation pause state.
    pub fn toggle_animations_paused(&self) {
        let paused = self.service.toggle_animations_paused();
        let msg = if paused {
            "전역 애니메이션 일시정지"
        } else {
            "전역 애니메이션 재생 재개"
        };
        self.service.publish_status(msg.to_string());
    }
}
