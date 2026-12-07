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
#[cfg_attr(
    not(test),
    expect(
        clippy::expect_used,
        clippy::panic,
        reason = "Headless gallery DOM/a11y probe harness intentionally fails fast on missing nodes"
    )
)]
mod dom_probe;
mod frame_driver;
#[cfg_attr(
    not(test),
    expect(
        clippy::expect_used,
        clippy::panic,
        reason = "Headless gallery geometry verification harness intentionally fails fast on invariant breaches"
    )
)]
mod geometry_gates;
#[cfg_attr(
    not(test),
    expect(
        clippy::expect_used,
        clippy::panic,
        reason = "Headless gallery 120Hz suite runner intentionally fails fast on invariant breaches"
    )
)]
mod headless_verify;
#[cfg_attr(
    not(test),
    expect(
        clippy::expect_used,
        reason = "Headless gallery interaction verification harness intentionally fails fast on invariant breaches"
    )
)]
mod interaction_gates;
mod runner;
#[cfg_attr(
    not(test),
    expect(
        clippy::expect_used,
        clippy::panic,
        reason = "Gallery screenshot CLI capture harness fails fast on filesystem or render errors"
    )
)]
mod screenshots;

pub(crate) use frame_driver::ShowcaseFrameDriver;
pub(crate) use krui_showcase::{charts3d_wgpu, features, orbit_camera, services, viewport3d};
pub(crate) use runner::{build_gallery_session, step_showcase_frame, WINDOW_HEIGHT, WINDOW_WIDTH};

fn main() {
    runner::run_cli();
}
