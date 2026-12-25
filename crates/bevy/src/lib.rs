//! # `krui-bevy`
//!
//! Optional Bevy 0.15 ECS data bridge crate (`bevy_ecs` + `bevy_app`) decoupled from `bevy_render`.
//!
//! KRui renders on `wgpu 31` independently of Bevy 0.15's bundled `wgpu 23`, so this crate does
//! not link `bevy_render` or exchange raw Bevy `wgpu` handles. Instead it provides two host modes:
//! - **Mode A (`mode_a::BevyEditorViewportHost`)**: Displays a host-supplied `wgpu 31` offscreen
//!   `wgpu::TextureView` (`ExternalTextureId`) alongside a bidirectional ECS Inspector bridge.
//! - **Mode B (`mode_b::BevyInPassHudHost`)**: Composites KRui HUD overlays directly onto a
//!   host-owned `wgpu 31` `wgpu::Device` & `wgpu::Queue` (`krui-engine-host` + `LoadOp::Load`).
//!
//! Enable feature `bevy-ecs` for direct `bevy_ecs::world::World` + `bevy_app::Plugin` bindings.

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

#[cfg(feature = "bevy-ecs")]
pub mod bevy_world;
pub mod ecs_sync;
pub mod mode_a;
pub mod mode_b;

#[cfg(feature = "bevy-ecs")]
pub use bevy_world::{BevyWorldAdapter, KruiBevyHudResource, KruiBevyPlugin, KruiInspectable};
pub use ecs_sync::{
    EcsSyncBridge, EntityHandle, EntityNodeSnapshot, InspectorPatch, ReactiveEcsInspector,
    TransformSnapshot,
};
pub use mode_a::{BevyEditorConfig, BevyEditorViewportHost};
pub use mode_b::{BevyHudConfig, BevyInPassHudHost};
#[cfg(feature = "bevy-ecs")]
pub use {bevy_app, bevy_ecs};
