//! [`IntoKruiTemplateScalar`], [`KruiIterableSource`], and [`KruiLoopItem`] conversions.

use super::KruiTemplateScalar;
use krui_signals::{AsyncStatus, AsyncWatch, Computed, ReadSignal, Signal};

/// Converts a value or reactive signal (`Signal<T>`, `Computed<T>`) into a [`KruiTemplateScalar`]
/// so `.krui` arithmetic, comparison, and boolean operators work identically in macro codegen and preview.
pub trait IntoKruiTemplateScalar {
    /// Reads `self` (subscribing if reactive) and converts it into a [`KruiTemplateScalar`].
    fn to_krui_scalar(&self) -> KruiTemplateScalar;
}

impl IntoKruiTemplateScalar for KruiTemplateScalar {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.clone()
    }
}

impl IntoKruiTemplateScalar for bool {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Bool(*self)
    }
}

impl IntoKruiTemplateScalar for i32 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(*self as i64)
    }
}

impl IntoKruiTemplateScalar for i64 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(*self)
    }
}

impl IntoKruiTemplateScalar for u32 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(*self as i64)
    }
}

impl IntoKruiTemplateScalar for usize {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::try_from(*self).unwrap_or(i64::MAX))
    }
}

impl IntoKruiTemplateScalar for u8 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::from(*self))
    }
}

impl IntoKruiTemplateScalar for u16 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::from(*self))
    }
}

impl IntoKruiTemplateScalar for u64 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::try_from(*self).unwrap_or(i64::MAX))
    }
}

impl IntoKruiTemplateScalar for i8 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::from(*self))
    }
}

impl IntoKruiTemplateScalar for i16 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(i64::from(*self))
    }
}

impl IntoKruiTemplateScalar for isize {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Int(*self as i64)
    }
}

impl IntoKruiTemplateScalar for AsyncStatus {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Str(self.to_string())
    }
}

impl IntoKruiTemplateScalar for f32 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Float(*self as f64)
    }
}

impl IntoKruiTemplateScalar for f64 {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Float(*self)
    }
}

impl IntoKruiTemplateScalar for String {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Str(self.clone())
    }
}

impl IntoKruiTemplateScalar for str {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Str(self.to_string())
    }
}

impl IntoKruiTemplateScalar for &str {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        KruiTemplateScalar::Str((*self).to_string())
    }
}

impl<T: IntoKruiTemplateScalar + 'static> IntoKruiTemplateScalar for Signal<T> {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.try_with(IntoKruiTemplateScalar::to_krui_scalar)
            .unwrap_or(KruiTemplateScalar::Bool(false))
    }
}

impl<T: IntoKruiTemplateScalar + 'static> IntoKruiTemplateScalar for Computed<T> {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.as_signal()
            .try_with(IntoKruiTemplateScalar::to_krui_scalar)
            .unwrap_or(KruiTemplateScalar::Bool(false))
    }
}

impl<T: IntoKruiTemplateScalar + 'static> IntoKruiTemplateScalar for ReadSignal<T> {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.try_with(IntoKruiTemplateScalar::to_krui_scalar)
            .unwrap_or(KruiTemplateScalar::Bool(false))
    }
}

impl<T: IntoKruiTemplateScalar + 'static> IntoKruiTemplateScalar for AsyncWatch<T> {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.try_with(IntoKruiTemplateScalar::to_krui_scalar)
            .unwrap_or(KruiTemplateScalar::Bool(false))
    }
}

/// Trait allowing `.krui` `<for each={item in list}>` to iterate over `Signal<Vec<T>>`, `Computed<Vec<T>>`, or `Vec<T>`.
pub trait KruiIterableSource {
    /// Cloned element item type.
    type Item: Clone + 'static;
    /// Reads and returns the current items list.
    fn read_krui_items(&self) -> Vec<Self::Item>;
    /// Borrows a slice of current items without cloning when backed by contiguous storage.
    fn with_krui_items(&self, f: &mut dyn FnMut(&[Self::Item])) {
        let owned = self.read_krui_items();
        f(&owned);
    }
}

/// Invokes `cb` with a borrowed item slice from `source` without cloning `Vec` elements.
#[inline]
pub fn with_krui_for_source<S: KruiIterableSource + ?Sized>(
    source: &S,
    cb: &mut dyn FnMut(&[S::Item]),
) {
    source.with_krui_items(cb);
}

impl<T: Clone + 'static> KruiIterableSource for Signal<Vec<T>> {
    type Item = T;
    fn read_krui_items(&self) -> Vec<T> {
        self.try_get().unwrap_or_default()
    }
    fn with_krui_items(&self, f: &mut dyn FnMut(&[T])) {
        if self.try_with(|v| f(v.as_slice())).is_none() {
            f(&[]);
        }
    }
}

impl<T: Clone + 'static> KruiIterableSource for Computed<Vec<T>> {
    type Item = T;
    fn read_krui_items(&self) -> Vec<T> {
        self.as_signal().try_get().unwrap_or_default()
    }
    fn with_krui_items(&self, f: &mut dyn FnMut(&[T])) {
        if self.as_signal().try_with(|v| f(v.as_slice())).is_none() {
            f(&[]);
        }
    }
}

impl<T: Clone + 'static> KruiIterableSource for ReadSignal<Vec<T>> {
    type Item = T;
    fn read_krui_items(&self) -> Vec<T> {
        self.try_get().unwrap_or_default()
    }
    fn with_krui_items(&self, f: &mut dyn FnMut(&[T])) {
        if self.try_with(|v| f(v.as_slice())).is_none() {
            f(&[]);
        }
    }
}

impl<T: Clone + 'static> KruiIterableSource for Vec<T> {
    type Item = T;
    fn read_krui_items(&self) -> Vec<T> {
        self.clone()
    }
    fn with_krui_items(&self, f: &mut dyn FnMut(&[T])) {
        f(self.as_slice());
    }
}

impl<T: Clone + 'static> KruiIterableSource for [T] {
    type Item = T;
    fn read_krui_items(&self) -> Vec<T> {
        self.to_vec()
    }
    fn with_krui_items(&self, f: &mut dyn FnMut(&[T])) {
        f(self);
    }
}

/// Zero-allocation stack wrapper giving non-reactive `<for>` item bindings (`key_fn`, `<select><for>`)
/// the same `.get()` access syntax as `Signal<T>`.
#[derive(Clone, Debug)]
pub struct KruiLoopItem<T>(pub T);

impl<T: Clone> KruiLoopItem<T> {
    /// Returns a clone of the wrapped loop item without allocating a reactive signal.
    #[inline]
    pub fn get(&self) -> T {
        self.0.clone()
    }

    /// Non-panicking parity helper matching `Signal::try_get` on loop items.
    #[inline]
    pub fn try_get(&self) -> Option<T> {
        Some(self.0.clone())
    }

    /// Borrows the wrapped loop item without cloning (`Some(f(&self.0))`).
    #[inline]
    pub fn try_with<R>(&self, f: impl FnOnce(&T) -> R) -> Option<R> {
        Some(f(&self.0))
    }
}

impl<T: IntoKruiTemplateScalar> IntoKruiTemplateScalar for KruiLoopItem<T> {
    fn to_krui_scalar(&self) -> KruiTemplateScalar {
        self.0.to_krui_scalar()
    }
}
