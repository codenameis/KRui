//! Step 3 Slim `#[state_holder]` compile-fail doctest guards.

/// Rejects exceeding 6 `pub` binding fields on `#[state_holder]`.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct TooManyPubFields {
///     pub f1: Signal<i32>,
///     pub f2: Signal<i32>,
///     pub f3: Signal<i32>,
///     pub f4: Signal<i32>,
///     pub f5: Signal<i32>,
///     pub f6: Signal<i32>,
///     pub f7: Signal<i32>,
/// }
/// ```
pub fn too_many_pub_fields() {}

/// Rejects declaring more than 1 private field on `#[state_holder]`.
///
/// ```compile_fail
/// use krui::*;
/// use std::sync::Arc;
/// trait SvcA: Send + Sync + 'static {}
/// trait SvcB: Send + Sync + 'static {}
/// #[state_holder]
/// struct TooManyPrivateFields {
///     pub count: Signal<i32>,
///     svc_a: Arc<dyn SvcA>,
///     svc_b: Arc<dyn SvcB>,
/// }
/// ```
pub fn too_many_private_fields() {}

/// Rejects unapproved `pub` field types via `KruiBindingField` trait bounds.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct RawPubField {
///     pub count: i32,
/// }
/// ```
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct RawVecPubField {
///     pub items: Vec<String>,
/// }
/// ```
pub fn unapproved_pub_fields() {}

/// Rejects nesting another `#[state_holder]` as a `pub` field via `KruiBindingField`.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct ChildState {
///     pub title: Signal<String>,
/// }
/// #[state_holder]
/// struct ParentState {
///     pub child: ChildState,
/// }
/// ```
pub fn nested_state_holder_forbidden() {}

/// Rejects sneaking `!Send`/`!Sync` UI handles such as `Signal<T>` into the private `Service` slot.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct SneakyPrivateSignal {
///     pub count: Signal<i32>,
///     hidden: Signal<i32>,
/// }
/// ```
pub fn private_signal_forbidden() {}

/// Rejects removed legacy `#[state_holder] impl`, `from = ...`, `readonly`, `#[inject]`, and `#[default]`.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct PlainHolder {
///     pub count: Signal<i32>,
/// }
/// #[state_holder]
/// impl PlainHolder {
///     pub fn inc(&self) { self.count.update(|n| *n += 1); }
/// }
/// ```
///
/// ```compile_fail
/// use krui::*;
/// #[derive(Clone)]
/// struct AppState;
/// #[state_holder(from = AppState)]
/// struct LegacyInjected {
///     #[inject]
///     app: AppState,
///     pub count: Signal<i32>,
/// }
/// ```
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder(readonly)]
/// struct LegacyReadonly {
///     #[default = Signal::new(0)]
///     pub count: Signal<i32>,
/// }
/// ```
pub fn legacy_attrs_forbidden() {}

/// Ensures even an empty `#[state_holder]` remains `!Send + !Sync`.
///
/// ```compile_fail
/// use krui::*;
/// #[state_holder]
/// struct EmptyHolder {}
/// fn assert_send<T: Send>() {}
/// fn main() {
///     assert_send::<EmptyHolder>();
/// }
/// ```
pub fn empty_state_holder_not_send() {}
