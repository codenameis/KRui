//! Generational IDs, diagnostic `RuntimeStats`, and internal arena slot types for `krui-signals`.

use std::any::Any;
use std::rc::Rc;

/// Unique monotonic identifier isolating a window or host's reactive session.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RuntimeId(pub u32);

pub(crate) const SESSION_TAG_SHIFT: u32 = 20;
pub(crate) const LOCAL_GEN_MASK: u32 = (1 << SESSION_TAG_SHIFT) - 1;

/// Increments the 20-bit local generation while preserving the upper 12-bit session tag.
///
/// Returns `(next_generation, saturated)`. When `saturated` is `true`, `next_generation` has
/// local bits `0` (never matching any live handle) and the caller must retire the arena slot.
pub(crate) fn bump_preserving_tag(gen: u32) -> (u32, bool) {
    let tag = gen & !LOCAL_GEN_MASK;
    let local = gen & LOCAL_GEN_MASK;
    if local >= LOCAL_GEN_MASK {
        (tag, true)
    } else {
        (tag | (local + 1), false)
    }
}

/// Compositor-only 2D transform output produced by fast-path animation helpers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FastPathTransform {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotate_deg: f32,
}

impl Default for FastPathTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl FastPathTransform {
    /// Identity 2D transform (`translate = (0, 0)`, `scale = (1, 1)`, `rotate = 0`).
    pub const IDENTITY: Self = Self {
        translate_x: 0.0,
        translate_y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotate_deg: 0.0,
    };
}

/// Generational identifier for a signal node in the thread-local reactive arena.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SignalId {
    pub index: u32,
    pub generation: u32,
}

/// Generational identifier for a subscriber (`Computed` or `Effect`) in the reactive arena.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SubscriberId {
    pub index: u32,
    pub generation: u32,
}

/// Type alias for a `Computed` subscriber identifier.
pub type ComputedId = SubscriberId;

/// Type alias for an `Effect` subscriber identifier.
pub type EffectId = SubscriberId;

/// Generational identifier for a `Callback<T>` closure handle in the reactive arena.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CallbackId {
    pub index: u32,
    pub generation: u32,
}

impl CallbackId {
    /// Sentinel identifier representing an inert no-op callback handle.
    pub const NOOP: Self = Self {
        index: u32::MAX,
        generation: u32::MAX,
    };
}

/// Generational identifier for a reactive ownership `Scope`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ScopeId {
    pub index: u32,
    pub generation: u32,
}

impl ScopeId {
    /// The permanent root scope (`index: 0, generation: 0`).
    pub const ROOT: Self = Self {
        index: 0,
        generation: 0,
    };
}

/// Diagnostic snapshot of live reactive arena counts (used for memory/leak regression tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RuntimeStats {
    pub live_signals: usize,
    pub live_computed: usize,
    pub live_subscribers: usize,
    pub live_effects: usize,
    pub live_scopes: usize,
    pub total_subscriber_entries: usize,
    pub live_async_pollers: usize,
    /// Number of unbounded retained fallback/tombstone entries for disposed signals (always `0`).
    pub retained_disposed_fallbacks: usize,
}

/// Push-pull invalidation state for a `Computed` subscriber node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputedState {
    Clean,
    Check,
    Dirty,
    Computing,
}

thread_local! {
    static EMPTY_ANY_RC: Rc<dyn Any> = Rc::new(());
}

pub(crate) fn empty_any_rc() -> Rc<dyn Any> {
    EMPTY_ANY_RC.with(Rc::clone)
}

/// Stack frame entry allowing `Effect` runs to defer allocating a `ScopeSlot` until needed.
#[derive(Clone, Copy)]
pub(crate) enum ScopeStackEntry {
    Real(ScopeId),
    LazyEffectRun {
        sub_id: SubscriberId,
        owner_scope: ScopeId,
    },
}

/// Compact 1-byte bitfield replacing five independent `bool` fields on [`SignalSlot`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SignalFlags(u8);

impl SignalFlags {
    const ALIVE: u8 = 1 << 0;
    const FRAME_DRIVEN: u8 = 1 << 1;
    const DEFERRED_NOTIFY: u8 = 1 << 2;
    const UPDATING_IN_PLACE: u8 = 1 << 3;
    const OVERRIDDEN_DURING_UPDATE: u8 = 1 << 4;

    #[inline]
    pub(crate) const fn new(is_frame_driven: bool) -> Self {
        Self(
            Self::ALIVE
                | if is_frame_driven {
                    Self::FRAME_DRIVEN
                } else {
                    0
                },
        )
    }

    #[inline]
    const fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }

    #[inline]
    fn set(&mut self, bit: u8, val: bool) {
        if val {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }

    #[inline]
    pub(crate) const fn is_alive(self) -> bool {
        self.has(Self::ALIVE)
    }

    #[inline]
    pub(crate) const fn is_frame_driven(self) -> bool {
        self.has(Self::FRAME_DRIVEN)
    }

    #[inline]
    pub(crate) const fn is_deferred_notify(self) -> bool {
        self.has(Self::DEFERRED_NOTIFY)
    }

    #[inline]
    pub(crate) fn set_deferred_notify(&mut self, val: bool) {
        self.set(Self::DEFERRED_NOTIFY, val);
    }

    #[inline]
    pub(crate) const fn is_updating_in_place(self) -> bool {
        self.has(Self::UPDATING_IN_PLACE)
    }

    #[inline]
    pub(crate) fn set_updating_in_place(&mut self, val: bool) {
        self.set(Self::UPDATING_IN_PLACE, val);
    }

    #[inline]
    pub(crate) const fn is_overridden_during_update(self) -> bool {
        self.has(Self::OVERRIDDEN_DURING_UPDATE)
    }

    #[inline]
    pub(crate) fn set_overridden_during_update(&mut self, val: bool) {
        self.set(Self::OVERRIDDEN_DURING_UPDATE, val);
    }
}

pub(crate) struct SignalSlot {
    pub(crate) generation: u32,
    pub(crate) borrow_depth: u32,
    pub(crate) flags: SignalFlags,
    pub(crate) value: Rc<dyn Any>,
    pub(crate) producer: Option<SubscriberId>,
    pub(crate) subscribers: Vec<SubscriberId>,
    pub(crate) last_subscribed_sub: SubscriberId,
    pub(crate) last_subscribed_run_id: u64,
}

impl SignalSlot {
    pub(crate) fn dispose(&mut self, deferred_drops: &mut Vec<Rc<dyn Any>>, next_gen: u32) {
        self.flags = SignalFlags(0);
        self.producer = None;
        self.subscribers.clear();
        self.last_subscribed_run_id = 0;
        self.borrow_depth = 0;
        let old = std::mem::replace(&mut self.value, empty_any_rc());
        deferred_drops.push(old);
        self.generation = next_gen;
    }
}

/// Execution role of a reactive subscriber slot inside [`ReactiveRuntime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubscriberKind {
    Computed,
    ImmediateEffect,
    DeferredEffect,
}

impl SubscriberKind {
    pub(crate) const fn is_effect(self) -> bool {
        matches!(self, Self::ImmediateEffect | Self::DeferredEffect)
    }
}

pub(crate) struct SubscriberSlot {
    pub(crate) generation: u32,
    pub(crate) alive: bool,
    pub(crate) kind: SubscriberKind,
    pub(crate) state: ComputedState,
    pub(crate) depth: u32,
    pub(crate) owner_scope: ScopeId,
    pub(crate) run_scope: Option<ScopeId>,
    pub(crate) produced_signal: Option<SignalId>,
    pub(crate) dependencies: Vec<SignalId>,
    pub(crate) callback: Option<Rc<dyn Fn()>>,
}

pub(crate) struct CallbackSlot {
    pub(crate) generation: u32,
    pub(crate) alive: bool,
    pub(crate) invoker: Rc<dyn Any>,
}

impl CallbackSlot {
    pub(crate) fn dispose(&mut self, deferred_drops: &mut Vec<Rc<dyn Any>>, next_gen: u32) {
        self.alive = false;
        let old = std::mem::replace(&mut self.invoker, empty_any_rc());
        deferred_drops.push(old);
        self.generation = next_gen;
    }
}

pub(crate) struct ScopeSlot {
    pub(crate) generation: u32,
    pub(crate) alive: bool,
    pub(crate) paused: bool,
    pub(crate) paused_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) parent: Option<ScopeId>,
    pub(crate) owned_signals: Vec<SignalId>,
    pub(crate) owned_subscribers: Vec<SubscriberId>,
    pub(crate) owned_callbacks: Vec<CallbackId>,
    pub(crate) owned_children: Vec<ScopeId>,
    pub(crate) contexts: Vec<(std::any::TypeId, Rc<dyn Any>)>,
}

impl ScopeSlot {
    pub(crate) fn new(generation: u32, parent: Option<ScopeId>) -> Self {
        Self {
            generation,
            alive: true,
            paused: false,
            paused_flag: None,
            parent,
            owned_signals: Vec::new(),
            owned_subscribers: Vec::new(),
            owned_callbacks: Vec::new(),
            owned_children: Vec::new(),
            contexts: Vec::new(),
        }
    }
}

pub(crate) struct ScopedAsyncPoller {
    pub(crate) scope_id: ScopeId,
    /// Polls any completed async tasks on the UI thread and returns `(keep_registered, active)`.
    pub(crate) poll: Box<dyn Fn() -> (bool, bool)>,
}

pub(crate) struct ScopedDtCallback {
    pub(crate) scope_id: ScopeId,
    pub(crate) callback: Box<dyn FnMut(f32)>,
}

#[derive(Clone, Copy)]
pub(crate) struct TrackingFrame {
    pub(crate) sub_id: SubscriberId,
    pub(crate) run_id: u64,
    pub(crate) had_nested: bool,
}

#[cfg(test)]
mod tests {
    use super::SignalSlot;

    #[test]
    fn signal_slot_stays_compact() {
        #[cfg(target_pointer_width = "64")]
        assert!(
            std::mem::size_of::<SignalSlot>() <= 88,
            "SignalSlot must stay <= 88B, got {}",
            std::mem::size_of::<SignalSlot>()
        );
    }
}
