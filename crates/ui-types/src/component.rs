//! Role-isolation compile-time markers and unified component builder trait for KRui.
//!
//! Track 1 (`#[component] struct`) and Track 2 (`#[component] pub fn`) both implement
//! [`KruiComponent`] so `.krui` and `krui! { ... }` compose any component identically.

/// Compile-time capability marker granted ONLY to `#[state_holder]` structs.
///
/// Permits `FromAppState` extraction while preventing `#[on_frame]` animation methods from
/// attaching to business state holders.
pub trait AllowFromAppState {}

/// Compile-time capability marker granted ONLY to `#[component]` structs.
///
/// Permits `#[on_frame]` per-frame callbacks while excluding `FromAppState` service injection.
pub trait AllowOnFrame {}

/// Enforces at compile time that `T` is a `#[component]` (implements [`AllowOnFrame`]).
#[inline(always)]
pub fn assert_allow_on_frame<T: AllowOnFrame>() {}

/// Enforces at compile time that `T` is a `#[state_holder]` (implements [`AllowFromAppState`]).
#[inline(always)]
pub fn assert_allow_from_app_state<T: AllowFromAppState>() {}

/// Unified component mounting contract shared by Track 1 `#[component] struct` and
/// Track 2 `#[component] pub fn` components.
pub trait KruiComponent {
    /// Strongly typed props bundle constructed by the component's compile-time props builder.
    type Props;
    /// Rendered fragment output (`krui::Element` / `krui::ViewFragment`).
    type Output;

    /// Builds and renders the component once for the given props bundle.
    fn render_with_props(props: Self::Props) -> Self::Output;
}

thread_local! {
    static COMPONENT_MOUNT_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct ComponentMountGuard;

impl Drop for ComponentMountGuard {
    fn drop(&mut self) {
        let _ = COMPONENT_MOUNT_DEPTH.try_with(|c| c.set(c.get().saturating_sub(1)));
    }
}

/// Returns `true` when executing inside a nested Rust component mount (disables top-level stylesheet replacement).
#[inline]
pub fn in_component_mount() -> bool {
    COMPONENT_MOUNT_DEPTH
        .try_with(|c| c.get() > 0)
        .unwrap_or(false)
}

/// Runs `f` marked as a nested component mount so top-level `set_document_stylesheets` is skipped.
pub fn with_component_mount<R>(f: impl FnOnce() -> R) -> R {
    COMPONENT_MOUNT_DEPTH.with(|c| c.set(c.get().saturating_add(1)));
    let _guard = ComponentMountGuard;
    f()
}
