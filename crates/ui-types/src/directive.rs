//! Shared directive lifecycle contracts (`DirectiveControl`, `IntoDirectiveControl`,
//! `InvokeBareDirective`) decoupled from UI tree backend implementations.

/// Lifecycle hooks optionally returned by a `use:<action>` directive handler.
///
/// Returning `()` instead of [`DirectiveControl`] configures the runtime to run cleanup and
/// re-invoke the directive whenever its reactive option expression changes. Returning a
/// [`DirectiveControl`] preserves mounted listeners/captures across option updates and invokes
/// [`DirectiveControl::call_update`] instead.
pub struct DirectiveControl<T: 'static = ()> {
    on_update: Option<Box<dyn FnMut(T)>>,
    on_destroy: Option<Box<dyn FnOnce()>>,
}

impl<T: 'static> Default for DirectiveControl<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static> DirectiveControl<T> {
    /// Creates an empty [`DirectiveControl`] with no update or destroy hooks.
    #[must_use]
    pub fn new() -> Self {
        Self {
            on_update: None,
            on_destroy: None,
        }
    }

    /// Constructs a [`DirectiveControl`] registering only a reactive option update hook.
    pub fn on_update(f: impl FnMut(T) + 'static) -> Self {
        Self::new().with_on_update(f)
    }

    /// Constructs a [`DirectiveControl`] registering only an unmount cleanup hook.
    pub fn on_destroy(f: impl FnOnce() + 'static) -> Self {
        Self::new().with_on_destroy(f)
    }

    /// Attaches an option-update callback invoked when the bound `use:*={expr}` expression changes.
    #[must_use]
    pub fn with_on_update(mut self, f: impl FnMut(T) + 'static) -> Self {
        self.on_update = Some(Box::new(f));
        self
    }

    /// Attaches a one-shot cleanup callback invoked when the host element unmounts.
    #[must_use]
    pub fn with_on_destroy(mut self, f: impl FnOnce() + 'static) -> Self {
        self.on_destroy = Some(Box::new(f));
        self
    }

    /// Returns `true` when an `on_update` handler was registered.
    #[must_use]
    pub fn has_update(&self) -> bool {
        self.on_update.is_some()
    }

    /// Delivers the updated option value `next` to the registered `on_update` callback, if any.
    pub fn call_update(&mut self, next: T) {
        if let Some(ref mut cb) = self.on_update {
            cb(next);
        }
    }

    /// Runs the registered `on_destroy` cleanup callback, if any.
    pub fn destroy(mut self) {
        self.on_update = None;
        if let Some(cb) = self.on_destroy.take() {
            cb();
        }
    }
}

/// Converts either `()` (auto teardown & re-run on option updates) or [`DirectiveControl<T>`]
/// into unified runtime directive lifecycle hooks.
pub trait IntoDirectiveControl<T: 'static> {
    /// Converts `self` into a [`DirectiveControl<T>`].
    fn into_directive_control(self) -> DirectiveControl<T>;
}

impl<T: 'static> IntoDirectiveControl<T> for () {
    fn into_directive_control(self) -> DirectiveControl<T> {
        DirectiveControl::new()
    }
}

impl<T: 'static> IntoDirectiveControl<T> for DirectiveControl<T> {
    fn into_directive_control(self) -> DirectiveControl<T> {
        self
    }
}

/// Marker distinguishing single-argument `fn(ctx)` bare directives.
pub struct BareDirectiveZeroArg;
/// Marker distinguishing unit-option `fn(ctx, ())` bare directives.
pub struct BareDirectiveUnitArg;

/// Adapter allowing bare `use:action` attributes to invoke either `fn(ctx)` or `fn(ctx, ())`.
pub trait InvokeBareDirective<Ctx, Marker> {
    /// Executes the bare directive once at mount time and returns its lifecycle control hooks.
    fn invoke_bare(&mut self, ctx: Ctx) -> DirectiveControl<()>;
}

impl<Ctx, F, R> InvokeBareDirective<Ctx, BareDirectiveZeroArg> for F
where
    F: FnMut(Ctx) -> R,
    R: IntoDirectiveControl<()>,
{
    fn invoke_bare(&mut self, ctx: Ctx) -> DirectiveControl<()> {
        (self)(ctx).into_directive_control()
    }
}

impl<Ctx, F, R> InvokeBareDirective<Ctx, BareDirectiveUnitArg> for F
where
    F: FnMut(Ctx, ()) -> R,
    R: IntoDirectiveControl<()>,
{
    fn invoke_bare(&mut self, ctx: Ctx) -> DirectiveControl<()> {
        (self)(ctx, ()).into_directive_control()
    }
}
