//! Minimal 7-symbol JNI C-ABI boundary (`0` `unsafe {}` blocks, `7` `#[unsafe(no_mangle)]` attributes).

use crate::owner::{
    create_registered_session, create_registered_widget_host, destroy_registered_session,
    destroy_registered_widget_host, with_registered_session, with_registered_widget_host,
};
use jni::objects::{JClass, JIntArray, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static JNI_INT_SCRATCH: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

const fn to_jbool(value: bool) -> jboolean {
    if value {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// Guards an `extern "system"` JNI boundary so a Rust panic never unwinds into the JVM (preventing UB).
pub fn catch_ffi_panic<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

fn read_jstring(env: &mut JNIEnv<'_>, text: &JString<'_>) -> Option<String> {
    if text.is_null() {
        return None;
    }
    env.get_string(text).ok().map(Into::into)
}

fn dispatch_session_op(
    op: jint,
    session_id: jlong,
    a: jint,
    b: jint,
    scale: jfloat,
    flag: jboolean,
) -> jlong {
    match op {
        0 => create_registered_session(a, b, scale, flag != JNI_FALSE),
        1 => jlong::from(destroy_registered_session(session_id)),
        2 => dispatch_bool_session(session_id, move |s| {
            s.on_surface_created(a.max(1) as u32, b.max(1) as u32, scale)
        }),
        3 => dispatch_bool_session(session_id, move |s| {
            s.on_surface_resized(a.max(1) as u32, b.max(1) as u32, scale)
        }),
        4 => dispatch_bool_session(session_id, |s| s.on_surface_destroyed()),
        5 => dispatch_bool_session(session_id, move |s| s.step_frame(scale)),
        6 => dispatch_bool_session(session_id, |s| s.poll_needs_frame()),
        7 => dispatch_bool_session(session_id, |s| s.should_show_keyboard()),
        8 => with_registered_session(session_id, |s| i64::from(s.input_kind_code())).unwrap_or(0),
        9 => dispatch_bool_session(session_id, |s| s.finish_composing_text()),
        10 => dispatch_bool_session(session_id, move |s| s.perform_editor_action(a)),
        11 => with_registered_session(session_id, |s| s.focused_node_key()).unwrap_or(0),
        12 => with_registered_session(session_id, |s| s.packed_framebuffer_size()).unwrap_or(0),
        13 => with_registered_session(session_id, |s| {
            s.caret_rect()
                .map_or(0, |r| pack_i32_pair(r.x.round() as i32, r.y.round() as i32))
        })
        .unwrap_or(0),
        14 => with_registered_session(session_id, |s| {
            s.caret_rect().map_or(0, |r| {
                pack_i32_pair(r.width.round() as i32, r.height.round() as i32)
            })
        })
        .unwrap_or(0),
        15 => with_registered_session(session_id, |s| {
            s.editing_state().map_or(0, |st| {
                let start = utf8_to_utf16_offset(&st.text, st.selection.start);
                let end = utf8_to_utf16_offset(&st.text, st.selection.end);
                pack_i32_pair(start, end)
            })
        })
        .unwrap_or(0),
        16 => dispatch_bool_session(session_id, move |s| {
            let scheme = if flag != JNI_FALSE {
                krui_style::ColorScheme::Dark
            } else {
                krui_style::ColorScheme::Light
            };
            s.set_system_color_scheme(scheme)
        }),
        _ => 0,
    }
}

fn pack_i32_pair(hi: i32, lo: i32) -> jlong {
    (i64::from(hi) << 32) | i64::from(lo as u32)
}

fn utf8_to_utf16_offset(text: &str, byte_idx: usize) -> i32 {
    let clamped = byte_idx.min(text.len());
    let mut end = clamped;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    i32::try_from(text[..end].encode_utf16().count()).unwrap_or(i32::MAX)
}

/// Dispatches lifecycle, surface, frame, keyboard query, focus-identity, framebuffer-size,
/// finish-composing, and editor-action ops for `KruiBridge.nativeSessionOp`.
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeSessionOp` matching
// `KruiBridge.nativeSessionOp(IJIIFZ)J`; catches panics and contains zero `unsafe` blocks.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeSessionOp(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    op: jint,
    session_id: jlong,
    a: jint,
    b: jint,
    scale: jfloat,
    flag: jboolean,
) -> jlong {
    catch_ffi_panic(0, || dispatch_session_op(op, session_id, a, b, scale, flag))
}

fn dispatch_bool_session(
    session_id: jlong,
    f: impl FnOnce(&mut crate::session::AndroidSession) -> bool + Send + 'static,
) -> jlong {
    jlong::from(with_registered_session(session_id, f).unwrap_or(false))
}

/// Dispatches touch (`is_insets == 0`) or window-insets (`is_insets != 0`) updates for `KruiBridge`.
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeMotionOrInsets` matching
// `KruiBridge.nativeMotionOrInsets(ZJJIFFFFF)Z`; catches panics and contains zero `unsafe` blocks.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeMotionOrInsets(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    is_insets: jboolean,
    session_id: jlong,
    pointer_id: jlong,
    action: jint,
    f0: jfloat,
    f1: jfloat,
    f2: jfloat,
    f3: jfloat,
    f4: jfloat,
) -> jboolean {
    catch_ffi_panic(JNI_FALSE, || {
        let ok = with_registered_session(session_id, move |s| {
            if is_insets != JNI_FALSE {
                s.on_insets_changed(f0, f1, f2, f3, f4)
            } else {
                s.on_touch(pointer_id as u64, action, f0, f1, f2)
            }
        })
        .unwrap_or(false);
        to_jbool(ok)
    })
}

/// Dispatches UTF-8 `JString` composing (`op = 0`) or commit (`op = 1`).
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeTextOp` matching
// `KruiBridge.nativeTextOp(IJLjava/lang/String;I)Z`; checks null, catches panics, and uses safe `jni::JNIEnv::get_string`.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeTextOp(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    op: jint,
    session_id: jlong,
    text: JString<'_>,
    cursor_pos: jint,
) -> jboolean {
    catch_ffi_panic(JNI_FALSE, || {
        let Some(s_text) = read_jstring(&mut env, &text) else {
            return JNI_FALSE;
        };
        let ok = with_registered_session(session_id, move |s| match op {
            0 => s.set_composing_text(&s_text, cursor_pos),
            1 => s.commit_text(&s_text, cursor_pos),
            2 => s.set_preview_address(&s_text),
            _ => false,
        })
        .unwrap_or(false);
        to_jbool(ok)
    })
}

/// Dispatches UTF-16 `deleteSurroundingText` (`is_selection == 0`) or `setSelection` (`is_selection != 0`).
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeImeRangeOp` matching
// `KruiBridge.nativeImeRangeOp(ZJII)Z`; catches panics and operates strictly on integer handles and primitive args.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeImeRangeOp(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    is_selection: jboolean,
    session_id: jlong,
    a: jint,
    b: jint,
) -> jboolean {
    catch_ffi_panic(JNI_FALSE, || {
        let ok = with_registered_session(session_id, move |s| {
            if is_selection != JNI_FALSE {
                s.set_selection_utf16(a, b)
            } else {
                s.delete_surrounding_text_utf16(a, b)
            }
        })
        .unwrap_or(false);
        to_jbool(ok)
    })
}

/// Copies the latest rendered `ARGB_8888` framebuffer into `out_argb` using safe `JNIEnv::set_int_array_region`.
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeCopyFramebuffer` matching
// `KruiBridge.nativeCopyFramebuffer(J[I)Z`; checks null/bounds, catches panics, and contains zero `unsafe` blocks.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeCopyFramebuffer(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    out_argb: JIntArray<'_>,
) -> jboolean {
    catch_ffi_panic(JNI_FALSE, || {
        if out_argb.is_null() {
            return JNI_FALSE;
        }
        let Ok(dst_len) = env.get_array_length(&out_argb) else {
            return JNI_FALSE;
        };
        let dst_cap = dst_len.max(0) as usize;
        let mut scratch = JNI_INT_SCRATCH.with(|c| std::mem::take(&mut *c.borrow_mut()));
        let result = with_registered_session(session_id, move |s| {
            let ok = s
                .copy_framebuffer_argb_into(&mut scratch, dst_cap)
                .is_some();
            (scratch, ok)
        });
        let copied = match result {
            Some((buf, ok)) => {
                let wrote = ok && env.set_int_array_region(&out_argb, 0, &buf).is_ok();
                JNI_INT_SCRATCH.with(|c| *c.borrow_mut() = buf);
                wrote
            }
            None => false,
        };
        to_jbool(copied)
    })
}

fn dispatch_widget_op(
    op: jint,
    widget_id: jlong,
    a: jint,
    b: jint,
    scale: jfloat,
    flag: jboolean,
) -> jlong {
    let dark = flag != JNI_FALSE;
    match op {
        0 => create_registered_widget_host(a, b, scale, dark),
        1 => jlong::from(destroy_registered_widget_host(widget_id)),
        2 => jlong::from(
            with_registered_widget_host(widget_id, move |w| {
                w.resize(a.max(1) as u32, b.max(1) as u32, scale, dark)
            })
            .unwrap_or(false),
        ),
        3 => jlong::from(
            with_registered_widget_host(widget_id, |w| w.render_snapshot().is_some())
                .unwrap_or(false),
        ),
        4 => jlong::from(
            with_registered_widget_host(widget_id, move |w| w.dispatch_action(a.max(0) as u32))
                .unwrap_or(false),
        ),
        5 => with_registered_widget_host(widget_id, |w| w.packed_snapshot_size()).unwrap_or(0),
        6 => with_registered_widget_host(widget_id, |w| w.hotspot_count() as jlong).unwrap_or(0),
        7 => with_registered_widget_host(widget_id, |w| w.revision() as jlong).unwrap_or(0),
        _ => 0,
    }
}

/// Dispatches home-screen widget host lifecycle, resize, render, and tap-action ops for
/// `KruiBridge.nativeWidgetOp`.
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeWidgetOp` matching
// `KruiBridge.nativeWidgetOp(IJIIFZ)J`; catches panics and contains zero `unsafe` blocks.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeWidgetOp(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    op: jint,
    widget_id: jlong,
    a: jint,
    b: jint,
    scale: jfloat,
    flag: jboolean,
) -> jlong {
    catch_ffi_panic(0, || dispatch_widget_op(op, widget_id, a, b, scale, flag))
}

/// Copies the rendered `ARGB_8888` widget bitmap (`is_hotspots == 0`) or packed hotspot tuples
/// `[actionId, x, y, w, h, ...]` (`is_hotspots != 0`) into `out_ints`.
// SAFETY: Unique Java JNI symbol name `Java_dev_krui_android_KruiBridge_nativeCopyWidgetData` matching
// `KruiBridge.nativeCopyWidgetData(JZ[I)Z`; checks null/bounds, catches panics, zero `unsafe` blocks.
#[expect(unsafe_code, reason = "Required by trait or FFI contract")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_krui_android_KruiBridge_nativeCopyWidgetData(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    widget_id: jlong,
    is_hotspots: jboolean,
    out_ints: JIntArray<'_>,
) -> jboolean {
    catch_ffi_panic(JNI_FALSE, || {
        if out_ints.is_null() {
            return JNI_FALSE;
        }
        let Ok(dst_len) = env.get_array_length(&out_ints) else {
            return JNI_FALSE;
        };
        let dst_cap = dst_len.max(0) as usize;
        let mut scratch = JNI_INT_SCRATCH.with(|c| std::mem::take(&mut *c.borrow_mut()));
        let result = with_registered_widget_host(widget_id, move |w| {
            let ok = if is_hotspots != JNI_FALSE {
                w.copy_packed_hotspots_into(&mut scratch, dst_cap).is_some()
            } else {
                w.copy_snapshot_argb_into(&mut scratch, dst_cap).is_some()
            };
            (scratch, ok)
        });
        let copied = match result {
            Some((buf, ok)) => {
                let wrote = ok && copy_checked_ints(&env, &out_ints, dst_len, &buf);
                JNI_INT_SCRATCH.with(|c| *c.borrow_mut() = buf);
                wrote
            }
            None => false,
        };
        to_jbool(copied)
    })
}

fn copy_checked_ints(
    env: &JNIEnv<'_>,
    out_ints: &JIntArray<'_>,
    dst_len: jint,
    src: &[i32],
) -> bool {
    if (dst_len.max(0) as usize) < src.len() {
        return false;
    }
    env.set_int_array_region(out_ints, 0, src).is_ok()
}
