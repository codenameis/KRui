//! Sealed binding-field whitelist trait ([`KruiBindingField`]) and standalone preview
//! default synthesizer ([`PreviewDefault`]).

use krui_signals::{AsyncCommand, AsyncQuery, AsyncWatch, Computed, ReadSignal, Signal};

mod sealed {
    pub trait Sealed {}
}

impl<T: 'static> sealed::Sealed for Signal<T> {}
impl<T: 'static> sealed::Sealed for ReadSignal<T> {}
impl<T: 'static> sealed::Sealed for Computed<T> {}
impl<T: 'static, E: 'static> sealed::Sealed for AsyncQuery<T, E> {}
impl<T: 'static, E: 'static> sealed::Sealed for AsyncCommand<T, E> {}
impl<T: 'static> sealed::Sealed for AsyncWatch<T> {}

/// Sealed marker trait restricting reactive host `pub` fields strictly to KRui's
/// 6 approved reactive and async binding primitives:
/// `Signal<T>`, `ReadSignal<T>`, `Computed<T>`, `AsyncQuery<T, E>`, `AsyncCommand<T, E>`,
/// and `AsyncWatch<T>`.
///
/// External structs, nested state holders, `Service` references, and raw collections (`Vec`,
/// `HashMap`) cannot implement this trait:
///
/// ```compile_fail
/// use krui_ui_types::KruiBindingField;
/// #[derive(Clone, Copy)]
/// struct UnauthorizedField(i32);
/// impl KruiBindingField for UnauthorizedField {}
/// ```
pub trait KruiBindingField: sealed::Sealed + Copy + 'static {}

/// Synthesizes a service-free default instance of a [`KruiBindingField`] inside the active
/// `Scope` so standalone live previews can run without constructing a backend `Service`.
pub trait PreviewDefault: KruiBindingField {
    /// Creates a detached default binding instance in the current `Scope`.
    fn preview_default() -> Self;
}

impl<T: 'static> KruiBindingField for Signal<T> {}
impl<T: 'static> KruiBindingField for ReadSignal<T> {}
impl<T: 'static> KruiBindingField for Computed<T> {}
impl<T: 'static, E: 'static> KruiBindingField for AsyncQuery<T, E> {}
impl<T: 'static, E: 'static> KruiBindingField for AsyncCommand<T, E> {}
impl<T: 'static> KruiBindingField for AsyncWatch<T> {}

impl<T: Default + 'static> PreviewDefault for Signal<T> {
    fn preview_default() -> Self {
        Self::new(T::default())
    }
}

impl<T: Default + 'static> PreviewDefault for ReadSignal<T> {
    fn preview_default() -> Self {
        Signal::new(T::default()).read_only()
    }
}

impl<T: Default + Clone + 'static> PreviewDefault for Computed<T> {
    fn preview_default() -> Self {
        Self::new(T::default)
    }
}

impl<T: Default + 'static, E: 'static> PreviewDefault for AsyncQuery<T, E> {
    fn preview_default() -> Self {
        Self::new()
    }
}

impl<T: 'static, E: 'static> PreviewDefault for AsyncCommand<T, E> {
    fn preview_default() -> Self {
        Self::drop_while_pending()
    }
}

impl<T: Default + 'static> PreviewDefault for AsyncWatch<T> {
    fn preview_default() -> Self {
        Self::constant(T::default())
    }
}
