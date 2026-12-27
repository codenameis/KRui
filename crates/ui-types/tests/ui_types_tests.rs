#![forbid(unsafe_code)]

use krui_style::Color;
use krui_ui_types::{
    clear_prevent_default_key, prevent_default_key, take_prevent_default_key, CanvasCommand,
    CanvasContext2D, ClickBinding, InputTarget, KeydownOutcome, PointerButton, PointerEvent,
    PointerHandler, PointerTarget, Size, WheelEvent, WheelHandler, WheelTarget,
};

#[test]
fn canvas_context_records_shapes_and_transforms() {
    let mut ctx = CanvasContext2D::with_size(200.0, 100.0);
    ctx.translate(10.0, 20.0);
    ctx.fill_rect(0.0, 0.0, 50.0, 30.0, Color::rgba(255, 0, 0, 255));
    let cmds = ctx.into_commands();
    assert_eq!(cmds.len(), 2);
    assert!(matches!(cmds[0], CanvasCommand::SetTransform(_)));
    assert!(matches!(cmds[1], CanvasCommand::FillRect { w, h, .. } if w == 50.0 && h == 30.0));
    assert_eq!(Size::new(200.0, 100.0).width, 200.0);
}

#[test]
fn event_targets_and_prevent_default_work_without_core() {
    clear_prevent_default_key();
    let cb = (|_: String| -> bool { true }).into_input_fn();
    cb("Enter".to_string());
    assert!(take_prevent_default_key());
    assert!(!take_prevent_default_key());

    prevent_default_key();
    assert!(take_prevent_default_key());

    let binding = ClickBinding::from(|| {});
    (binding.action)();
    assert!(binding.can_execute.is_none());

    let ptr = PointerHandler::new(|ev: PointerEvent| {
        assert_eq!(ev.button, PointerButton::Primary);
    });
    (ptr.into_pointer_fn())(PointerEvent::default());

    let wh = WheelHandler::new(|ev: WheelEvent| ev.delta_y > 0.0);
    assert!((wh.into_wheel_fn())(WheelEvent {
        delta_y: 12.0,
        ..WheelEvent::default()
    }));
    assert!(!().into_prevent_default());
}

#[test]
fn compact_svg_codec_round_trips_and_rejects_truncated_bytes() {
    use krui_ui_types::{
        decode_svg_data_uri, decode_svg_template_compact, encode_svg_template_compact,
        CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment, SvgColor, SvgVectorOp,
        SvgVectorTemplate,
    };
    use std::sync::Arc;

    let tpl = SvgVectorTemplate {
        view_box: [0.0, -960.0, 960.0, 960.0],
        intrinsic_size: (24.0, 24.0),
        ops: Arc::from(vec![
            SvgVectorOp::FillPath {
                segments: vec![
                    PathSegment::MoveTo(10.0, 20.0),
                    PathSegment::LineTo(30.0, 40.0),
                    PathSegment::Close,
                ],
                fill_rule: CanvasFillRule::EvenOdd,
                color: SvgColor::CurrentColor,
            },
            SvgVectorOp::StrokeCircle {
                cx: 12.0,
                cy: 12.0,
                radius: 8.0,
                line_width: 2.0,
                color: SvgColor::Explicit(Color::rgba(10, 20, 30, 255)),
            },
            SvgVectorOp::StrokePath {
                segments: vec![
                    PathSegment::MoveTo(1.0, 2.0),
                    PathSegment::Arc {
                        cx: 5.0,
                        cy: 6.0,
                        rx: 3.0,
                        ry: 4.0,
                        start_rad: 0.0,
                        sweep_rad: 1.5,
                        x_rotation_rad: 0.2,
                    },
                ],
                line_width: 2.0,
                line_cap: CanvasLineCap::Round,
                line_join: CanvasLineJoin::Bevel,
                color: SvgColor::CurrentColor,
            },
        ]),
    };

    let bytes = encode_svg_template_compact(&tpl);
    let decoded = decode_svg_template_compact(&bytes).expect("valid compact KSVG");
    assert_eq!(decoded, tpl);
    assert!(decode_svg_template_compact(&bytes[..bytes.len() - 3]).is_err());

    let uri_plain = "data:image/svg+xml;utf8,%3Csvg%20viewBox%3D%220%200%2024%2024%22%3E%3C/svg%3E";
    assert_eq!(
        decode_svg_data_uri(uri_plain).as_deref(),
        Some("<svg viewBox=\"0 0 24 24\"></svg>")
    );
    let uri_b64 = "data:image/svg+xml;base64,PHN2Zy8+";
    assert_eq!(decode_svg_data_uri(uri_b64).as_deref(), Some("<svg/>"));
}

#[cfg(feature = "svg-runtime")]
#[test]
fn runtime_svg_parser_parses_material_and_lucide_icons_and_skips_scripts() {
    use krui_ui_types::{parse_svg_markup_to_template, SvgColor, SvgVectorOp};

    let svg = r##"<?xml version="1.0"?>
    <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
      <script>alert('xss')</script>
      <circle cx="11" cy="11" r="8"/>
      <path d="m21 21-4.3-4.3"/>
      <g fill="#ff0000" stroke="none"><rect x="1" y="2" width="3" height="4" rx="1"/></g>
    </svg>"##;

    let tpl = parse_svg_markup_to_template(svg).expect("parse lucide-style svg");
    assert_eq!(tpl.view_box, [0.0, 0.0, 24.0, 24.0]);
    assert_eq!(tpl.intrinsic_size, (24.0, 24.0));
    assert_eq!(tpl.ops.len(), 3);
    assert!(matches!(
        &tpl.ops[0],
        SvgVectorOp::StrokeCircle {
            color: SvgColor::CurrentColor,
            ..
        }
    ));
    assert!(matches!(
        &tpl.ops[1],
        SvgVectorOp::StrokePath {
            color: SvgColor::CurrentColor,
            ..
        }
    ));
    assert!(matches!(
        &tpl.ops[2],
        SvgVectorOp::FillRect {
            color: SvgColor::Explicit(_),
            ..
        }
    ));
}

#[test]
fn hangul_automaton_composes_2bulsik_jamo_without_core() {
    use krui_ui_types::Hangul2BulsikAutomaton;

    let mut auto = Hangul2BulsikAutomaton::new();
    let s1 = auto.push_ascii_key('g');
    assert_eq!(s1.committed, None);
    assert_eq!(s1.composing, Some('ㅎ'));
    let s2 = auto.push_ascii_key('k');
    assert_eq!(s2.composing, Some('하'));
    let s3 = auto.push_ascii_key('s');
    assert_eq!(s3.composing, Some('한'));
    assert_eq!(auto.flush(), Some('한'));
}

#[test]
fn prevent_default_scope_guards_isolate_nested_early_return_and_panic() {
    use krui_ui_types::{
        prevent_default_wheel, scope_prevent_default_key, scope_prevent_default_wheel,
        take_prevent_default_wheel, PreventDefaultKeyGuard, PreventDefaultWheelGuard,
    };

    // Nested dispatch preserves outer flag without leaking inner state.
    let ((), outer_key_prevented) = scope_prevent_default_key(|| {
        prevent_default_key();
        let ((), inner_key_prevented) = scope_prevent_default_key(|| {});
        assert!(!inner_key_prevented);
    });
    assert!(outer_key_prevented);
    assert!(!take_prevent_default_key());

    // Early return drops guard and restores clean state.
    fn early_return_key() -> bool {
        let _guard = PreventDefaultKeyGuard::enter();
        prevent_default_key();
        true
    }
    assert!(early_return_key());
    assert!(!take_prevent_default_key());

    // Unwinding panic inside scope restores outer state cleanly.
    let panicked = std::panic::catch_unwind(|| {
        let _ = scope_prevent_default_key(|| {
            prevent_default_key();
            panic!("simulated handler panic");
        });
    });
    assert!(panicked.is_err());
    assert!(!take_prevent_default_key());

    // Wheel guard: nested + early return + unwind.
    let ((), outer_wheel_prevented) = scope_prevent_default_wheel(|| {
        prevent_default_wheel();
        let ((), inner_wheel_prevented) = scope_prevent_default_wheel(|| {});
        assert!(!inner_wheel_prevented);
        let early = || {
            let _g = PreventDefaultWheelGuard::enter();
            prevent_default_wheel();
        };
        early();
        let res = std::panic::catch_unwind(|| {
            let _ = scope_prevent_default_wheel(|| {
                prevent_default_wheel();
                panic!("wheel panic");
            });
        });
        assert!(res.is_err());
    });
    assert!(outer_wheel_prevented);
    assert!(!take_prevent_default_wheel());
}

#[test]
fn is_remote_url_handles_multibyte_utf8_without_panicking() {
    use krui_ui_types::is_remote_url;

    assert!(!is_remote_url("가나다라마"));
    assert!(!is_remote_url("한글://example.com"));
    assert!(is_remote_url("http://example.com/a.svg"));
    assert!(is_remote_url("HTTPS://example.com/a.svg"));
}

#[test]
fn frame_clock_shake_and_scope_disposal_return_all_counts_to_baseline() {
    use krui_signals::{
        debug_stats, register_async_poller, reset_reactive_runtime, Computed, Effect, FrameClock,
        Scope, Signal,
    };
    use krui_ui_types::FrameClockTransformExt;
    use std::cell::Cell;
    use std::rc::Rc;

    reset_reactive_runtime();
    let mut clock = FrameClock::new();
    let root_sig = Signal::new(10_i32);
    let baseline = debug_stats();

    let scope = Scope::new();
    let (scoped_sig, run_count) = scope.run(|| {
        let s = Signal::new(100_i32);
        let (shake_tx, trigger) = clock.shake(12.0, 20.0, 0.25);
        trigger.set(true);
        let _ = shake_tx.get();
        let _sp = clock.spring_to(0.0, Signal::new(10.0), 180.0, 20.0);
        let comp = Computed::new(move || root_sig.get() + s.get());
        let runs = Rc::new(Cell::new(0));
        let runs_c = runs.clone();
        let _eff = Effect::new(move || {
            let _ = comp.get();
            runs_c.set(runs_c.get() + 1);
        });
        register_async_poller(|| true);
        (s, runs)
    });

    assert_eq!(run_count.get(), 1);
    assert!(clock.active_callback_count() >= 2);
    let _ = clock.tick(0.05);

    scope.dispose();
    clock.prune_disposed_scopes();
    assert!(!scoped_sig.is_alive());
    assert_eq!(scoped_sig.try_get(), None);
    assert_eq!(clock.active_callback_count(), 0);
    assert_eq!(debug_stats(), baseline);

    root_sig.set(20);
    assert_eq!(run_count.get(), 1);
    root_sig.with(|val| root_sig.set(*val + 1));
    assert_eq!(root_sig.get(), 21);
}

#[test]
fn frame_clock_shake_nan_and_negative_duration_do_not_spin() {
    use krui_signals::{reset_reactive_runtime, FrameClock};
    use krui_ui_types::FrameClockTransformExt;

    reset_reactive_runtime();
    let mut clock = FrameClock::new();
    let (tx, trigger) = clock.shake(f32::NAN, f32::INFINITY, -5.0);
    trigger.set(true);
    assert!(clock.has_active_animations());
    let _ = clock.tick(1.0 / 60.0);
    let val = tx.get_untracked();
    assert!(val.translate_x.is_finite() && val.translate_y.is_finite());
    assert!(!clock.has_active_animations());
}

#[test]
fn krui_binding_field_and_preview_default_cover_all_six_types() {
    use krui_signals::{
        reset_reactive_runtime, AsyncCommand, AsyncQuery, AsyncStatus, AsyncWatch, CommandPolicy,
        Computed, ReadSignal, Signal,
    };
    use krui_ui_types::{KruiBindingField, PreviewDefault};

    reset_reactive_runtime();
    fn assert_binding<T: KruiBindingField + PreviewDefault>() -> T {
        T::preview_default()
    }

    let sig: Signal<i32> = assert_binding();
    let ro: ReadSignal<String> = assert_binding();
    let comp: Computed<i32> = assert_binding();
    let query: AsyncQuery<String, String> = assert_binding();
    let cmd: AsyncCommand<(), String> = assert_binding();
    let watch: AsyncWatch<i32> = assert_binding();

    assert_eq!(sig.get_untracked(), 0);
    assert_eq!(ro.get_untracked(), "");
    assert_eq!(comp.get_untracked(), 0);
    assert_eq!(query.status.get_untracked(), AsyncStatus::Idle);
    assert_eq!(cmd.status.get_untracked(), AsyncStatus::Idle);
    assert_eq!(cmd.policy(), CommandPolicy::DropWhilePending);
    assert_eq!(watch.get_untracked(), 0);
}
