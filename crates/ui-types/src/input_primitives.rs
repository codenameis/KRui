//! Keyboard modifiers, mouse button identity, form control kinds, and prevent-default guards.

use std::cell::Cell;

thread_local! {
    static PREVENT_DEFAULT_KEY: Cell<bool> = const { Cell::new(false) };
    static PREVENT_DEFAULT_WHEEL: Cell<bool> = const { Cell::new(false) };
}

/// Marks the currently executing `onkeydown` event as handled so KRui skips its default key action.
pub fn prevent_default_key() {
    PREVENT_DEFAULT_KEY.with(|flag| flag.set(true));
}

/// Clears the thread-local `prevent_default_key` flag before dispatching a keydown callback.
pub fn clear_prevent_default_key() {
    PREVENT_DEFAULT_KEY.with(|flag| flag.set(false));
}

/// Reads and clears the thread-local `prevent_default_key` flag after dispatching a keydown callback.
pub fn take_prevent_default_key() -> bool {
    PREVENT_DEFAULT_KEY.with(|flag| flag.replace(false))
}

/// Marks the currently executing `onwheel` handler as handled so ancestor containers do not scroll.
pub fn prevent_default_wheel() {
    PREVENT_DEFAULT_WHEEL.with(|flag| flag.set(true));
}

/// Clears the thread-local `prevent_default_wheel` flag before dispatching a wheel callback.
pub fn clear_prevent_default_wheel() {
    PREVENT_DEFAULT_WHEEL.with(|flag| flag.set(false));
}

/// Reads and clears the thread-local `prevent_default_wheel` flag after dispatching a wheel callback.
pub fn take_prevent_default_wheel() -> bool {
    PREVENT_DEFAULT_WHEEL.with(|flag| flag.replace(false))
}

/// RAII scope guard isolating the thread-local `prevent_default_key` flag for one event dispatch.
///
/// Saves any enclosing flag on entry, resets the active flag to `false`, and restores the enclosing
/// flag on [`Drop`] so early returns, nested dispatches, or panics never leak stale state.
pub struct PreventDefaultKeyGuard {
    prev: bool,
    restored: bool,
}

impl PreventDefaultKeyGuard {
    /// Saves the enclosing flag, resets the current flag to `false`, and returns an active guard.
    #[must_use]
    pub fn enter() -> Self {
        let prev = PREVENT_DEFAULT_KEY.with(|flag| flag.replace(false));
        Self {
            prev,
            restored: false,
        }
    }

    /// Consumes the guard, returning whether `prevent_default_key()` was triggered inside this scope
    /// and restoring the enclosing flag.
    #[must_use]
    pub fn take_and_restore(mut self) -> bool {
        self.restored = true;
        PREVENT_DEFAULT_KEY.with(|flag| flag.replace(self.prev))
    }
}

impl Drop for PreventDefaultKeyGuard {
    fn drop(&mut self) {
        if !self.restored {
            PREVENT_DEFAULT_KEY.with(|flag| flag.set(self.prev));
        }
    }
}

/// Runs `f` inside an isolated `prevent_default_key` scope, returning `(result, prevented)`.
pub fn scope_prevent_default_key<R>(f: impl FnOnce() -> R) -> (R, bool) {
    let guard = PreventDefaultKeyGuard::enter();
    let result = f();
    let prevented = guard.take_and_restore();
    (result, prevented)
}

/// RAII scope guard isolating the thread-local `prevent_default_wheel` flag for one event dispatch.
///
/// Saves any enclosing flag on entry, resets the active flag to `false`, and restores the enclosing
/// flag on [`Drop`] so early returns, nested dispatches, or panics never leak stale state.
pub struct PreventDefaultWheelGuard {
    prev: bool,
    restored: bool,
}

impl PreventDefaultWheelGuard {
    /// Saves the enclosing flag, resets the current flag to `false`, and returns an active guard.
    #[must_use]
    pub fn enter() -> Self {
        let prev = PREVENT_DEFAULT_WHEEL.with(|flag| flag.replace(false));
        Self {
            prev,
            restored: false,
        }
    }

    /// Consumes the guard, returning whether `prevent_default_wheel()` was triggered inside this
    /// scope and restoring the enclosing flag.
    #[must_use]
    pub fn take_and_restore(mut self) -> bool {
        self.restored = true;
        PREVENT_DEFAULT_WHEEL.with(|flag| flag.replace(self.prev))
    }
}

impl Drop for PreventDefaultWheelGuard {
    fn drop(&mut self) {
        if !self.restored {
            PREVENT_DEFAULT_WHEEL.with(|flag| flag.set(self.prev));
        }
    }
}

/// Runs `f` inside an isolated `prevent_default_wheel` scope, returning `(result, prevented)`.
pub fn scope_prevent_default_wheel<R>(f: impl FnOnce() -> R) -> (R, bool) {
    let guard = PreventDefaultWheelGuard::enter();
    let result = f();
    let prevented = guard.take_and_restore();
    (result, prevented)
}

/// Return-type adapter for `onkeydown` / `onwheel` / `InputTarget` closures.
pub trait KeydownOutcome {
    /// Converts `self` into `true` if the default action should be prevented.
    fn into_prevent_default(self) -> bool;
}

impl KeydownOutcome for () {
    fn into_prevent_default(self) -> bool {
        false
    }
}

impl KeydownOutcome for bool {
    fn into_prevent_default(self) -> bool {
        self
    }
}

/// Semantic `<button type="...">` behavior inside or outside a `<form>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// Default `<button>` (`submit` when inside a `<form>`, ordinary button otherwise).
    #[default]
    Auto,
    /// `<button type="button">` (never submits or resets a form).
    Button,
    /// `<button type="submit">` (validates and submits the enclosing `<form>`).
    Submit,
    /// `<button type="reset">` (resets all controls in the enclosing `<form>` to their initial values).
    Reset,
}

/// Virtual keyboard / HTML input type hint for `<input>` elements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputKind {
    /// Standard plain-text input (`<input type="text">`).
    #[default]
    Text,
    /// Masked password input (`<input type="password">`).
    Password,
    /// Numeric input (`<input type="number">`).
    Number,
    /// Email address input (`<input type="email">`).
    Email,
    /// Search box input (`<input type="search">`).
    Search,
}

/// Active keyboard modifier flags attached to key, pointer, and wheel events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods(u8);

impl Mods {
    /// No modifier keys held.
    pub const NONE: Self = Self(0);
    /// Control key bitflag.
    pub const CTRL: Self = Self(1 << 0);
    /// Alt / Option key bitflag.
    pub const ALT: Self = Self(1 << 1);
    /// Shift key bitflag.
    pub const SHIFT: Self = Self(1 << 2);
    /// Super / Command / Windows key bitflag.
    pub const SUPER: Self = Self(1 << 3);

    /// Returns a copy with the Control flag set to `on`.
    #[must_use]
    pub const fn with_ctrl(self, on: bool) -> Self {
        self.with_bit(Self::CTRL.0, on)
    }

    /// Returns a copy with the Alt / Option flag set to `on`.
    #[must_use]
    pub const fn with_alt(self, on: bool) -> Self {
        self.with_bit(Self::ALT.0, on)
    }

    /// Returns a copy with the Shift flag set to `on`.
    #[must_use]
    pub const fn with_shift(self, on: bool) -> Self {
        self.with_bit(Self::SHIFT.0, on)
    }

    /// Returns a copy with the Super / Command / Windows flag set to `on`.
    #[must_use]
    pub const fn with_super(self, on: bool) -> Self {
        self.with_bit(Self::SUPER.0, on)
    }

    const fn with_bit(self, bit: u8, on: bool) -> Self {
        if on {
            Self(self.0 | bit)
        } else {
            Self(self.0 & !bit)
        }
    }

    /// Returns `true` if the Control key is held.
    #[must_use]
    pub const fn ctrl(self) -> bool {
        (self.0 & Self::CTRL.0) != 0
    }

    /// Returns `true` if the Alt / Option key is held.
    #[must_use]
    pub const fn alt(self) -> bool {
        (self.0 & Self::ALT.0) != 0
    }

    /// Returns `true` if the Shift key is held.
    #[must_use]
    pub const fn shift(self) -> bool {
        (self.0 & Self::SHIFT.0) != 0
    }

    /// Returns `true` if the Super / Command / Windows key is held.
    #[must_use]
    pub const fn super_key(self) -> bool {
        (self.0 & Self::SUPER.0) != 0
    }

    /// Returns `true` if `AltGr` (`Ctrl + Alt`) is held on Windows/Linux international keyboards.
    #[must_use]
    pub const fn is_altgr(self) -> bool {
        self.ctrl() && self.alt()
    }

    /// Returns `true` if a shortcut command modifier (`Ctrl` or `Super`, excluding `AltGr`) is held.
    #[must_use]
    pub const fn is_shortcut_ctrl(self) -> bool {
        (self.ctrl() && !self.alt()) || self.super_key()
    }
}

/// Mouse button identity reported in [`crate::events::PointerEvent::button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PointerButton {
    /// Left / primary mouse button (`code == 0`).
    #[default]
    Primary,
    /// Middle / wheel mouse button (`code == 1`).
    Middle,
    /// Right / context-menu mouse button (`code == 2`).
    Secondary,
    /// Browser back / thumb X1 button (`code == 3`).
    Back,
    /// Browser forward / thumb X2 button (`code == 4`).
    Forward,
}

impl PointerButton {
    /// Converts a wire/platform button index (`0=Left, 1=Middle, 2=Right, 3=Back, 4=Forward`).
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Primary),
            1 => Some(Self::Middle),
            2 => Some(Self::Secondary),
            3 => Some(Self::Back),
            4 => Some(Self::Forward),
            _ => None,
        }
    }

    /// Returns the DOM `PointerEvent.buttons` bitmask flag for this button.
    #[must_use]
    pub const fn mask(self) -> u8 {
        match self {
            Self::Primary => 1 << 0,
            Self::Secondary => 1 << 1,
            Self::Middle => 1 << 2,
            Self::Back => 1 << 3,
            Self::Forward => 1 << 4,
        }
    }
}
