//! KRui Showcase Binary (`krui-showcase.exe`)
//!
//! Launches the pure-CSS Component Gallery showcase (`apps/showcase`) in desktop,
//! `--headless`, `--snapshot <path>`, or `--screenshots <dir>` verification mode.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod desktop_3d;
mod desktop_tray;
mod dom_probe;
mod geometry_gates;
mod headless_verify;
mod interaction_gates;
mod runner;
mod screenshots;

pub(crate) use krui_showcase::frame_driver::ShowcaseFrameDriver;
pub(crate) use krui_showcase::{charts3d_wgpu, features, services, viewport3d};
pub(crate) use runner::{build_gallery_session, step_showcase_frame, WINDOW_HEIGHT, WINDOW_WIDTH};

fn main() -> std::process::ExitCode {
    runner::run_cli()
}
