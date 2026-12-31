//! Backend abstraction (`DomBackend`) decoupling `WebDomTree` reactivity from browser DOM APIs.

use krui_style::ColorSchemePreference;
use krui_ui_types::{
    CanvasCommand, KeyEvent, LongPressEvent, PinchEvent, PointerEvent, Size, SvgVectorTemplate,
    SwipeEvent, WheelEvent,
};
use std::rc::Rc;

/// Opaque DOM node identifier managed by a [`DomBackend`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DomNodeId(pub u32);

/// Opaque event-listener handle returned by [`DomBackend::add_event_listener`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListenerId(pub u64);

/// Deferred DOM side-effect executed outside `WebDomTree`'s `RefCell` borrow (`I11`).
pub type DeferredDomEffect = Box<dyn FnOnce()>;

/// Controls whether a [`DomBackend`] runs live DOM side-effects inline or defers them (`I11`).
///
/// Precondition: callers enabling [`Self::Deferred`] must drain and execute deferred effects
/// after each single operation before issuing dependent structural mutations (such as
/// `insert_before`) whose validation inspects live DOM ancestry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectDispatchMode {
    #[default]
    Immediate,
    Deferred,
}

/// Single-op outcome returned by [`DomBackend::step_batch_flush`].
pub enum BatchFlushStep {
    /// No more queued operations remain for this flush pass.
    Done,
    /// One op updated backend state and yielded live DOM/callback effects to run unborrowed.
    Applied(Vec<DeferredDomEffect>),
}

/// Legacy/recorded DOM mutation event emitted by [`crate::WebMount`] and diagnostic hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomMutation {
    /// Element created with `tag`.
    CreateElement {
        /// Assigned node id.
        id: DomNodeId,
        /// HTML tag name.
        tag: String,
    },
    /// Comment anchor created with `data`.
    CreateComment {
        /// Assigned node id.
        id: DomNodeId,
        /// Comment text.
        data: String,
    },
    /// Appended `child` under `parent`.
    AppendChild {
        /// Parent node, or `None` for mount root.
        parent: Option<DomNodeId>,
        /// Child node.
        child: DomNodeId,
    },
    /// Set text content of `id`.
    SetText {
        /// Target node.
        id: DomNodeId,
        /// New text content.
        text: String,
    },
    /// Set HTML attribute on `id`.
    SetAttribute {
        /// Target node.
        id: DomNodeId,
        /// Attribute name.
        name: String,
        /// Attribute value.
        value: String,
    },
    /// Applied CSS classes on `id`.
    SetClasses {
        /// Target node.
        id: DomNodeId,
        /// Space-joined or individual classes.
        classes: Vec<String>,
    },
    /// Applied inline style declaration on `id`.
    SetInlineStyle {
        /// Target node.
        id: DomNodeId,
        /// CSS style string.
        style: String,
    },
    /// Set form element `.value` property.
    SetInputValue {
        /// Target node.
        id: DomNodeId,
        /// New value.
        value: String,
    },
    /// Mounted or replaced rendered SVG template on `id`.
    MountSvgTemplate {
        /// Target node.
        id: DomNodeId,
    },
    /// Assigned an external or local SVG resource `src` onto `id`.
    SetSvgSrc {
        /// Target node.
        id: DomNodeId,
        /// Source URL or path.
        src: String,
    },
    /// Removed `id` and its subtree.
    RemoveNode {
        /// Removed node.
        id: DomNodeId,
    },
}

/// Supported DOM event categories bound through [`DomBackend::add_event_listener`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DomEventKind {
    /// Mouse/keyboard activation (`click`).
    Click,
    /// Mouse/keyboard activation (`click`) that calls `stopPropagation()` on the DOM event.
    ClickStop,
    /// Committed or live text input (`input`, IME composition-guarded).
    Input,
    /// Committed value/checked change (`change`).
    Change,
    /// Keyboard press (`keydown`).
    KeyDown,
    /// Keyboard release (`keyup`).
    KeyUp,
    /// Focus gained (`focus`).
    Focus,
    /// Focus lost (`blur`).
    Blur,
    /// Pointer press (`pointerdown`).
    PointerDown,
    /// Pointer release (`pointerup`).
    PointerUp,
    /// Pointer move (`pointermove`).
    PointerMove,
    /// Pointer cancellation (`pointercancel`).
    PointerCancel,
    /// Double-click (`dblclick`).
    DblClick,
    /// Context menu invocation (`contextmenu`).
    ContextMenu,
    /// Context menu invocation (`contextmenu`) that calls `preventDefault()`.
    ContextMenuPrevent,
    /// Wheel scroll (`wheel`, with negated Y delta matching KRui core).
    Wheel,
    /// Multi-touch / touch fling `onswipe` gesture.
    Swipe,
    /// Multi-touch / Ctrl+wheel `onpinch` gesture.
    Pinch,
    /// Stationary hold `onlongpress` gesture.
    LongPress,
    /// Scroll offset notification (`scroll`).
    Scroll,
    /// Form submit (`submit`, default prevented).
    Submit,
    /// Form reset (`reset`, default prevented).
    Reset,
}

/// Registered DOM event handler variant executed by a [`DomBackend`].
#[derive(Clone)]
pub enum DomEventCallback {
    /// Zero-argument event callback (`click`, `focus`, `blur`, `scroll`, `submit`, `reset`).
    Notify(Rc<dyn Fn()>),
    /// String payload callback (`input`, `change`, `keydown`).
    Text(Rc<dyn Fn(String)>),
    /// Typed keyboard payload callback (`keydown`, `keyup`).
    Key(Rc<dyn Fn(KeyEvent)>),
    /// Boolean payload callback (`checked` change on checkbox/radio).
    Bool(Rc<dyn Fn(bool)>),
    /// Pointer payload callback (`pointerdown`, `pointerup`, `pointermove`, `contextmenu`).
    Pointer(Rc<dyn Fn(PointerEvent)>),
    /// Wheel payload callback (`wheel`), returning `true` to prevent default scrolling.
    Wheel(Rc<dyn Fn(WheelEvent) -> bool>),
    /// Swipe gesture payload callback (`onswipe`).
    Swipe(Rc<dyn Fn(SwipeEvent) -> bool>),
    /// Pinch gesture payload callback (`onpinch`).
    Pinch(Rc<dyn Fn(PinchEvent) -> bool>),
    /// Long-press gesture payload callback (`onlongpress`).
    LongPress(Rc<dyn Fn(LongPressEvent) -> bool>),
}

/// Replayed DOM order adjustment emitted after a batched `insert_before` fallback so
/// `WebDomTree` logical sibling order remains synchronized with live DOM order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconciledDomOrderOp {
    /// Moves `child` to the end of `parent`'s children (or mount roots if `None`).
    Append {
        parent: Option<DomNodeId>,
        child: DomNodeId,
    },
    /// Moves `child` directly before `anchor` inside `parent` (or mount roots if `None`).
    InsertBefore {
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    },
}

/// Platform abstraction for mutating live DOM trees, CSS rules, 2D `<canvas>`, and `<svg>` icons.
pub trait DomBackend {
    /// Creates an HTML element with normalized tag `tag`.
    fn create_element(&mut self, tag: &str) -> DomNodeId;

    /// Creates an SVG namespace element with tag `tag`.
    fn create_svg_element(&mut self, tag: &str) -> DomNodeId;

    /// Creates a raw DOM `Text` node (used for synthetic inline text runs).
    fn create_text(&mut self, text: &str) -> DomNodeId;

    /// Creates a DOM `Comment` node used as a zero-box `<if>` / `<for>` insertion anchor.
    fn create_comment(&mut self, data: &str) -> DomNodeId;

    /// Appends `child` as the last child of `parent` (or mount root if `None`).
    fn append_child(&mut self, parent: Option<DomNodeId>, child: DomNodeId);

    /// Inserts `child` under `parent` immediately before `anchor`; returns `false` if invalid.
    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool;

    /// Detaches `id` and recursively releases listeners/observers in its subtree.
    fn remove_node(&mut self, id: DomNodeId);

    /// Detaches event listeners and observers for `id` before an ancestor is removed from DOM.
    fn clear_node_listeners(&mut self, _id: DomNodeId) {}

    /// Releases Rust-side state for a descendant whose ancestor is already being detached (`W4`).
    fn remove_node_detached(&mut self, id: DomNodeId) {
        self.remove_node(id);
    }

    /// Starts a stepwise batch flush (`W6` / `I11`); returns `false` if empty or already flushing.
    fn begin_batch_flush(&mut self) -> bool {
        false
    }

    /// Applies one queued batch op with inner live effects deferred outside `RefCell` borrows (`I11`).
    fn step_batch_flush(&mut self) -> BatchFlushStep {
        BatchFlushStep::Done
    }

    /// Finishes or aborts a stepwise batch flush scope (`I11`).
    fn end_batch_flush(&mut self) {}

    /// Returns `true` when queued batch operations remain unapplied (for example after hitting
    /// the per-flush re-entrant wave cap).
    fn has_pending_batch(&self) -> bool {
        false
    }

    /// Switches live DOM side-effect dispatch between inline execution and deferred capture (`I11`).
    ///
    /// See [`EffectDispatchMode`] for the single-op drain precondition.
    fn set_effect_dispatch_mode(&mut self, _mode: EffectDispatchMode) {}

    /// Drains any deferred DOM side-effects recorded during [`EffectDispatchMode::Deferred`] (`I11`).
    fn drain_deferred_effects(&mut self) -> Vec<DeferredDomEffect> {
        Vec::new()
    }

    /// Drains order reconciliation ops emitted after a batched `insert_before` fallback.
    fn drain_reconciled_order_ops(&mut self) -> Vec<ReconciledDomOrderOp> {
        Vec::new()
    }

    /// Flushes any queued DOM mutation batch (`W6` / `I11`), returning applied op count.
    fn flush_batch(&mut self) -> usize {
        0
    }

    /// Takes any one-shot hook executed outside `WebDomTree.inner` borrow before batch replay (`I11`).
    fn take_before_flush_hook(&mut self) -> Option<Box<dyn FnMut()>> {
        None
    }

    /// Updates the text content of an element or `Text` node.
    fn set_text(&mut self, id: DomNodeId, text: &str);

    /// Sets HTML attribute `name` to `value` on `id`.
    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str);

    /// Removes HTML attribute `name` from `id`.
    fn remove_attr(&mut self, id: DomNodeId, name: &str);

    /// Replaces the CSS class token list on `id`.
    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]);

    /// Adds or removes a single CSS class token on `id`.
    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool);

    /// Replaces the inline `style` attribute CSS text on `id`.
    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str);

    /// Sets an individual CSS property on `id.style`.
    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str);

    /// Sets live `.value` on `<input>`, `<textarea>`, or `<select>` without breaking IME composition.
    fn set_input_value(&mut self, id: DomNodeId, value: &str);

    /// Sets live `.checked` on checkbox/radio `<input>` elements.
    fn set_checked(&mut self, id: DomNodeId, checked: bool);

    /// Sets disabled property/attribute state on interactive controls.
    fn set_disabled(&mut self, id: DomNodeId, disabled: bool);

    /// Populates `<option>` children and selection state inside a `<select>` element.
    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]);

    /// Renders an [`SvgVectorTemplate`] directly as crisp SVG DOM vector elements.
    fn set_svg_template(&mut self, id: DomNodeId, template: &SvgVectorTemplate);

    /// Loads and renders a local or external SVG resource (`src` path, `data:`, or `http(s)://`).
    fn set_svg_src(&mut self, id: DomNodeId, src: &str);

    /// Attaches decoded-type raw image bytes (PNG/JPEG/WebP) to an `<img>` element via Blob/Data URL.
    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]);

    /// Registers embedded font bytes under `krui://inline/<key>` for `@font-face` URL resolution.
    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]);

    /// Injects a compiled or UA stylesheet into the document `<head>`.
    fn inject_stylesheet(&mut self, css: &str, is_ua: bool);

    /// Installs or replaces a managed stylesheet identified by `slot_key`.
    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str);

    /// Removes a managed stylesheet previously installed under `slot_key`.
    fn remove_managed_stylesheet(&mut self, slot_key: &'static str);

    /// Sets active `data-krui-scheme` and browser color scheme hint.
    fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference);

    /// Sets `:root[data-krui-anim-paused="true"]` when `paused` is `true`.
    fn set_animations_paused(&mut self, paused: bool);

    /// Attaches an event listener on `id`, returning a handle for deterministic cleanup.
    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: DomEventCallback,
    ) -> ListenerId;

    /// Detaches an event listener previously attached on `id`.
    fn remove_event_listener(&mut self, id: DomNodeId, listener_id: ListenerId);

    /// Returns the current logical CSS `(width, height)` of `<canvas>` node `id`.
    fn canvas_logical_size(&mut self, id: DomNodeId) -> Size;

    /// Attaches a resize observer to `<canvas>` node `id` that invokes `on_resize` outside backend borrows.
    fn attach_canvas_resize_observer(&mut self, id: DomNodeId, on_resize: Rc<dyn Fn()>);

    /// Replays already-recorded 2D [`CanvasCommand`]s onto `<canvas>` node `id` at logical `size`.
    fn submit_canvas_commands(&mut self, id: DomNodeId, size: Size, commands: &[CanvasCommand]);

    /// Executes a turn-deferred imperative command (`focus`, `scroll_into_view`, `select_all`).
    fn execute_node_command(&mut self, _id: DomNodeId, _cmd: krui_ui_types::NodeCommand) {}

    /// Returns the recorded mutation log in mock/test backends (empty on live browser backend).
    fn drain_mutations(&mut self) -> Vec<DomMutation> {
        Vec::new()
    }

    /// Optional runtime downcast handle for deterministic unit-test inspection.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Optional downcast handle penetrating wrapper backends such as `BatchedDomBackend`.
    fn inner_any(&self) -> Option<&dyn std::any::Any> {
        self.as_any()
    }

    /// Optional mutable runtime downcast handle for deterministic event simulation in tests.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct MappedBlitRect {
    pub(crate) src: [f64; 4],
    pub(crate) dst: [f64; 4],
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn clamp_src_and_dst(
    src_rect: [f32; 4],
    w: u32,
    h: u32,
    dst: krui_style::LayoutRect,
) -> Option<MappedBlitRect> {
    let [sx, sy, sw, sh] = src_rect;
    if !(sx.is_finite() && sy.is_finite() && sw.is_finite() && sh.is_finite())
        || sw <= 0.0
        || sh <= 0.0
    {
        return None;
    }
    let (wf, hf) = (w as f32, h as f32);
    let sx0 = sx.max(0.0).min(wf);
    let sy0 = sy.max(0.0).min(hf);
    let sx1 = (sx + sw).max(0.0).min(wf);
    let sy1 = (sy + sh).max(0.0).min(hf);
    let cw = sx1 - sx0;
    let ch = sy1 - sy0;
    if cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let (sw64, sh64) = (f64::from(sw), f64::from(sh));
    let dx = f64::from(dst.x) + (f64::from(sx0 - sx) / sw64) * f64::from(dst.width);
    let dy = f64::from(dst.y) + (f64::from(sy0 - sy) / sh64) * f64::from(dst.height);
    let dw = (f64::from(cw) / sw64) * f64::from(dst.width);
    let dh = (f64::from(ch) / sh64) * f64::from(dst.height);
    Some(MappedBlitRect {
        src: [f64::from(sx0), f64::from(sy0), f64::from(cw), f64::from(ch)],
        dst: [dx, dy, dw, dh],
    })
}

#[cfg(test)]
mod tests {
    use super::clamp_src_and_dst;
    use krui_style::LayoutRect;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> LayoutRect {
        LayoutRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn clamp_src_and_dst_scales_destination_proportionally_and_rejects_invalid() {
        let left = clamp_src_and_dst(
            [-20.0, 0.0, 60.0, 100.0],
            100,
            100,
            rect(0.0, 0.0, 60.0, 100.0),
        )
        .expect("left clip");
        assert_eq!(left.src, [0.0, 0.0, 40.0, 100.0]);
        assert_eq!(left.dst, [20.0, 0.0, 40.0, 100.0]);

        let rb = clamp_src_and_dst(
            [70.0, 80.0, 50.0, 40.0],
            100,
            100,
            rect(10.0, 20.0, 100.0, 80.0),
        )
        .expect("right-bottom clip");
        assert_eq!(rb.src, [70.0, 80.0, 30.0, 20.0]);
        assert_eq!(rb.dst, [10.0, 20.0, 60.0, 40.0]);

        let inside = clamp_src_and_dst(
            [10.0, 20.0, 30.0, 40.0],
            100,
            100,
            rect(5.0, 6.0, 30.0, 40.0),
        )
        .expect("in-bounds identity");
        assert_eq!(inside.src, [10.0, 20.0, 30.0, 40.0]);
        assert_eq!(inside.dst, [5.0, 6.0, 30.0, 40.0]);

        assert!(
            clamp_src_and_dst(
                [100.0, 0.0, 20.0, 20.0],
                100,
                100,
                rect(0.0, 0.0, 20.0, 20.0)
            )
            .is_none()
        );
        assert!(
            clamp_src_and_dst([0.0, 0.0, 0.0, 20.0], 100, 100, rect(0.0, 0.0, 20.0, 20.0))
                .is_none()
        );
        assert!(
            clamp_src_and_dst(
                [0.0, 0.0, -10.0, 20.0],
                100,
                100,
                rect(0.0, 0.0, 20.0, 20.0)
            )
            .is_none()
        );
        assert!(
            clamp_src_and_dst(
                [f32::NAN, 0.0, 20.0, 20.0],
                100,
                100,
                rect(0.0, 0.0, 20.0, 20.0)
            )
            .is_none()
        );
        assert!(
            clamp_src_and_dst(
                [0.0, f32::INFINITY, 20.0, 20.0],
                100,
                100,
                rect(0.0, 0.0, 20.0, 20.0)
            )
            .is_none()
        );
    }
}
