//! `krui-showcase`용 앱 아이콘, 백그라운드 트레이 및 OS 컨텍스트 메뉴 설정.

use super::services::{ColorSchemeMode, ShowcaseServices};
use krui::{
    poll_async_tasks, run_app_window_with_options, AppIcon, CloseBehavior, EngineSession,
    FramePacingMode, TrayClickButton, TrayConfig, TrayEvent, TrayMenuItem, WindowCommand,
    WindowEventHooks, WindowOptions,
};

pub(crate) const MENU_TOGGLE_WINDOW: u32 = 1;
pub(crate) const MENU_TOGGLE_DARK: u32 = 2;
pub(crate) const MENU_TOGGLE_HIDE_ON_CLOSE: u32 = 3;
pub(crate) const MENU_QUIT: u32 = 99;

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/krui_icon.png");

pub(crate) fn load_gallery_app_icon() -> Option<AppIcon> {
    AppIcon::from_png_bytes(ICON_PNG_BYTES).ok()
}

#[derive(Clone, Copy)]
pub(crate) struct GalleryTrayState {
    pub dark_mode: bool,
    pub hide_on_close: bool,
}

pub(crate) fn build_gallery_tray_menu(state: GalleryTrayState) -> Vec<TrayMenuItem> {
    vec![
        TrayMenuItem::action(MENU_TOGGLE_WINDOW, "창 열기 / 숨기기"),
        TrayMenuItem::check(MENU_TOGGLE_DARK, "다크 테마 사용", state.dark_mode),
        TrayMenuItem::check(
            MENU_TOGGLE_HIDE_ON_CLOSE,
            "닫기 시 트레이로 숨기기",
            state.hide_on_close,
        ),
        TrayMenuItem::separator(),
        TrayMenuItem::action(MENU_QUIT, "KRui 종료"),
    ]
}

/// Parses `--uncapped` or `--pacing <display-native|low-latency|uncapped>` from CLI arguments.
pub(crate) fn parse_gallery_pacing_mode(args: &[String]) -> FramePacingMode {
    let mut mode = FramePacingMode::DisplayNative;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--uncapped" {
            mode = FramePacingMode::Uncapped;
            continue;
        }
        let raw = if let Some(val) = arg.strip_prefix("--pacing=") {
            Some(val)
        } else if arg == "--pacing" {
            iter.next().map(String::as_str)
        } else {
            None
        };
        if let Some(val) = raw {
            mode = match val.to_ascii_lowercase().as_str() {
                "low-latency" | "low_latency" | "lowlatency" => FramePacingMode::LowLatency,
                "uncapped" => FramePacingMode::Uncapped,
                _ => FramePacingMode::DisplayNative,
            };
        }
    }
    mode
}

pub(crate) fn build_gallery_window_options(
    args: &[String],
    services: &ShowcaseServices,
) -> (WindowOptions, bool) {
    let start_hidden = args.iter().any(|a| a == "--start-hidden");
    let hide_on_close = start_hidden || args.iter().any(|a| a == "--tray" || a == "--background");
    let pacing_mode = parse_gallery_pacing_mode(args);
    let dark_mode = services.shell.color_scheme_mode() == ColorSchemeMode::Dark;
    let close_behavior = if hide_on_close {
        CloseBehavior::HideToTray
    } else {
        CloseBehavior::Exit
    };
    let mut options = WindowOptions::default()
        .with_close_behavior(close_behavior)
        .with_start_hidden(start_hidden)
        .with_pacing_mode(pacing_mode);
    if let Some(icon) = load_gallery_app_icon() {
        let tray = TrayConfig::new(icon.clone(), "KRui Component Gallery")
            .with_menu(build_gallery_tray_menu(GalleryTrayState {
                dark_mode,
                hide_on_close,
            }))
            .with_template_icon(true);
        options = options.with_icon(icon).with_tray(tray);
    }
    (options, hide_on_close)
}

pub(crate) fn handle_gallery_tray_event(
    services: &ShowcaseServices,
    hide_on_close: &mut bool,
    session: &mut EngineSession,
    event: &TrayEvent,
) -> WindowCommand {
    match event {
        TrayEvent::IconClicked {
            button: TrayClickButton::Left,
            ..
        }
        | TrayEvent::MenuSelected(MENU_TOGGLE_WINDOW) => WindowCommand::ToggleWindowVisibility,
        TrayEvent::MenuSelected(MENU_TOGGLE_DARK) => {
            let next_mode = if services.shell.color_scheme_mode() == ColorSchemeMode::Dark {
                ColorSchemeMode::Light
            } else {
                ColorSchemeMode::Dark
            };
            services.shell.set_color_scheme_mode(next_mode);
            let dark = next_mode == ColorSchemeMode::Dark;
            session
                .tree
                .set_color_scheme_preference(next_mode.preference());
            session.reactive_session.clone().enter(poll_async_tasks);
            WindowCommand::RebuildTrayMenu(build_gallery_tray_menu(GalleryTrayState {
                dark_mode: dark,
                hide_on_close: *hide_on_close,
            }))
        }
        TrayEvent::MenuSelected(MENU_TOGGLE_HIDE_ON_CLOSE) => {
            *hide_on_close = !*hide_on_close;
            let behavior = if *hide_on_close {
                CloseBehavior::HideToTray
            } else {
                CloseBehavior::Exit
            };
            let dark = services.shell.color_scheme_mode() == ColorSchemeMode::Dark;
            WindowCommand::UpdateCloseBehaviorAndMenu {
                close_behavior: behavior,
                menu_items: build_gallery_tray_menu(GalleryTrayState {
                    dark_mode: dark,
                    hide_on_close: *hide_on_close,
                }),
            }
        }
        TrayEvent::MenuSelected(MENU_QUIT) => WindowCommand::Quit,
        _ => WindowCommand::None,
    }
}

pub(crate) fn take_gallery_window_command(services: &ShowcaseServices) -> WindowCommand {
    if !services.shell.take_tray_hide_request() {
        return WindowCommand::None;
    }
    WindowCommand::HideToTray
}

pub(crate) fn run_gallery_window<H: WindowEventHooks>(
    session: EngineSession,
    hooks: H,
    options: WindowOptions,
) {
    run_app_window_with_options(
        "KRui [component_gallery] — 순수 CSS 컴포넌트 갤러리 (Material 3 · Tailwind v4)",
        session,
        Some("apps/showcase/views/component_gallery.krui"),
        hooks,
        options,
    );
}

#[cfg(test)]
mod tests {
    use super::parse_gallery_pacing_mode;
    use krui::FramePacingMode;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_gallery_pacing_mode_handles_cli_variants() {
        assert_eq!(
            parse_gallery_pacing_mode(&args(&["krui-showcase"])),
            FramePacingMode::DisplayNative
        );
        assert_eq!(
            parse_gallery_pacing_mode(&args(&["krui-showcase", "--pacing", "low-latency"])),
            FramePacingMode::LowLatency
        );
        assert_eq!(
            parse_gallery_pacing_mode(&args(&["krui-showcase", "--pacing=uncapped"])),
            FramePacingMode::Uncapped
        );
        assert_eq!(
            parse_gallery_pacing_mode(&args(&["krui-showcase", "--uncapped"])),
            FramePacingMode::Uncapped
        );
        assert_eq!(
            parse_gallery_pacing_mode(&args(&["krui-showcase", "--pacing", "unknown-value"])),
            FramePacingMode::DisplayNative
        );
    }
}
