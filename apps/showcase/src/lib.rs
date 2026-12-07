//! KRui Component Gallery showcase library exposing pure domain `services`
//! and Slim `#[state_holder]` vertical/horizontal UI `features`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod features;
pub mod orbit_camera;
pub mod services;

#[cfg(feature = "desktop")]
pub mod charts3d_wgpu;
#[cfg(feature = "desktop")]
pub mod viewport3d;
