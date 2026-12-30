//! # `krui-bevy`
//!
//! Optional Bevy 0.15 ECS data bridge crate (`bevy_ecs` + `bevy_app`) decoupled from `bevy_render`.
//!
//! KRui renders on `wgpu 31` independently of Bevy 0.15's bundled `wgpu 23`, so this crate does
//! not link `bevy_render` or exchange raw Bevy `wgpu` handles. Instead it provides:
//! - **Viewport Control (`viewport_control::BevyViewportControl`, feature `viewport`)**: Displays
//!   a host-supplied `wgpu 31` offscreen `wgpu::TextureView` (`ExternalTextureId`) via
//!   `krui_renderer::ExternalViewport` alongside a bidirectional ECS Inspector bridge.
//! - **ECS Sync (`ecs_sync`, optional `bevy-ecs`)**: Direct `bevy_ecs::world::World` +
//!   `bevy_app::Plugin` bindings.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod bevy_viewport_widget;
#[cfg(feature = "bevy-ecs")]
pub mod bevy_world;
pub mod ecs_sync;
#[cfg(feature = "viewport")]
pub mod viewport_control;

pub use bevy_viewport_widget::BevyViewportWidget;

#[cfg(feature = "bevy-ecs")]
pub use bevy_world::{BevyWorldAdapter, KruiBevyHudResource, KruiBevyPlugin, KruiInspectable};
pub use ecs_sync::{
    EcsSyncBridge, EntityHandle, EntityNodeSnapshot, InspectorPatch, ReactiveEcsInspector,
    TransformSnapshot,
};
#[cfg(feature = "viewport")]
pub use viewport_control::{BevyViewportConfig, BevyViewportControl};
#[cfg(feature = "bevy-ecs")]
pub use {bevy_app, bevy_ecs};
