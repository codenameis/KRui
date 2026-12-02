//! Allocation-free `<for>` loop key representation, autoref key probe, and optional `PartialEq` change-skipping probe.

use std::fmt;

/// Typed key extracted from `<for each="{...}" key="{...}">` without string formatting on integer or boolean keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum KruiForKey {
    /// Signed integer key.
    Int(i64),
    /// Unsigned integer key.
    Uint(u64),
    /// Boolean key.
    Bool(bool),
    /// String key (`String`, `&str`, or `Display` fallback).
    Str(String),
}

/// Autoref probe converting common `<for>` key types without `format!` overhead when inherent methods match.
pub struct KruiForKeyProbe<'a, T: ?Sized>(pub &'a T);

/// Fallback trait for `<for>` keys that rely on [`fmt::Display`] formatting.
pub trait KruiFallbackForKey {
    /// Converts `&self` into a [`KruiForKey::Str`] via `Display`.
    fn to_krui_for_key(&self) -> KruiForKey;
}

impl<T: fmt::Display + ?Sized> KruiFallbackForKey for KruiForKeyProbe<'_, T> {
    #[inline]
    fn to_krui_for_key(&self) -> KruiForKey {
        KruiForKey::Str(self.0.to_string())
    }
}

macro_rules! impl_uint_for_key_probe {
    ($($ty:ty),* $(,)?) => {
        $(
            impl KruiForKeyProbe<'_, $ty> {
                /// Converts this unsigned integer key directly into [`KruiForKey::Uint`].
                #[inline]
                pub fn to_krui_for_key(&self) -> KruiForKey {
                    KruiForKey::Uint(*self.0 as u64)
                }
            }
        )*
    };
}

macro_rules! impl_int_for_key_probe {
    ($($ty:ty),* $(,)?) => {
        $(
            impl KruiForKeyProbe<'_, $ty> {
                /// Converts this signed integer key directly into [`KruiForKey::Int`].
                #[inline]
                pub fn to_krui_for_key(&self) -> KruiForKey {
                    KruiForKey::Int(*self.0 as i64)
                }
            }
        )*
    };
}

impl_uint_for_key_probe!(u8, u16, u32, u64, usize);
impl_int_for_key_probe!(i8, i16, i32, i64, isize);

impl KruiForKeyProbe<'_, bool> {
    /// Converts this boolean key directly into [`KruiForKey::Bool`].
    #[inline]
    pub fn to_krui_for_key(&self) -> KruiForKey {
        KruiForKey::Bool(*self.0)
    }
}

impl KruiForKeyProbe<'_, String> {
    /// Clones this `String` key into [`KruiForKey::Str`] without `Display` formatting overhead.
    #[inline]
    pub fn to_krui_for_key(&self) -> KruiForKey {
        KruiForKey::Str(self.0.clone())
    }
}

impl KruiForKeyProbe<'_, str> {
    /// Copies this string slice key into [`KruiForKey::Str`].
    #[inline]
    pub fn to_krui_for_key(&self) -> KruiForKey {
        KruiForKey::Str(self.0.to_owned())
    }
}

impl KruiForKeyProbe<'_, &str> {
    /// Copies this borrowed `&str` key into [`KruiForKey::Str`].
    #[inline]
    pub fn to_krui_for_key(&self) -> KruiForKey {
        KruiForKey::Str((*self.0).to_owned())
    }
}

impl KruiForKeyProbe<'_, KruiForKey> {
    /// Clones an already-typed [`KruiForKey`].
    #[inline]
    pub fn to_krui_for_key(&self) -> KruiForKey {
        self.0.clone()
    }
}

/// Autoref probe comparing two `<for>` items via `PartialEq` when implemented, falling back to `false`.
pub struct KruiEqProbe<'a, T>(pub &'a T, pub &'a T);

/// Fallback trait when a `<for>` item type does not implement [`PartialEq`].
pub trait KruiFallbackEq {
    /// Conservative inequality fallback so `!PartialEq` rows always update.
    #[inline]
    fn krui_items_equal(&self) -> bool {
        false
    }
}

impl<T> KruiFallbackEq for KruiEqProbe<'_, T> {}

impl<T: PartialEq> KruiEqProbe<'_, T> {
    /// Compares two loop items via [`PartialEq`] to skip redundant signal updates.
    #[inline]
    pub fn krui_items_equal(&self) -> bool {
        self.0 == self.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CustomDisplay(&'static str);
    impl fmt::Display for CustomDisplay {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    #[derive(PartialEq)]
    struct EqItem(u32);

    struct NonEqItem;

    #[test]
    fn key_probe_specializes_primitives_and_display_fallback() {
        assert_eq!(
            KruiForKeyProbe(&42_u32).to_krui_for_key(),
            KruiForKey::Uint(42)
        );
        assert_eq!(
            KruiForKeyProbe(&-7_i32).to_krui_for_key(),
            KruiForKey::Int(-7)
        );
        assert_eq!(
            KruiForKeyProbe(&true).to_krui_for_key(),
            KruiForKey::Bool(true)
        );
        let s = String::from("row-1");
        assert_eq!(
            KruiForKeyProbe(&s).to_krui_for_key(),
            KruiForKey::Str(String::from("row-1"))
        );
        let disp = CustomDisplay("custom-key");
        assert_eq!(
            KruiForKeyProbe(&disp).to_krui_for_key(),
            KruiForKey::Str(String::from("custom-key"))
        );
    }

    #[test]
    fn eq_probe_uses_partial_eq_when_available_and_false_otherwise() {
        let a = EqItem(10);
        let b = EqItem(10);
        let c = EqItem(11);
        assert!(KruiEqProbe(&a, &b).krui_items_equal());
        assert!(!KruiEqProbe(&a, &c).krui_items_equal());

        let x = NonEqItem;
        let y = NonEqItem;
        assert!(!KruiEqProbe(&x, &y).krui_items_equal());
    }
}
