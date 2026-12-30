//! Regression tests for settled and zero-duration compositor animations under partial damage.

use krui_core::{CoreApp, ElementAttrs, ElementRoleFlags, ViewTree};
use krui_kms::{DrmFrameCommit, DrmPixelFormat, DrmPresentSink, KioskAppHost, KioskHostConfig};
use krui_scene::{AnimCurve, AnimTarget, CompositorAnimSpec, LayerId};
use krui_signals::Signal;
use krui_style::{
    Color, CompiledStyle, Dimension, InsetEdges, LayoutStyle, PaintStyle, PositionMode,
};
use krui_ui_types::{DamageRect, Timestamp};
use std::sync::{Arc, Mutex};

struct RecordingFbSink {
    width: u32,
    height: u32,
    fb_rgb565: Arc<Mutex<Vec<u16>>>,
    commits: Arc<Mutex<Vec<DrmFrameCommit>>>,
}

impl DrmPresentSink for RecordingFbSink {
    fn commit_damage(
        &mut self,
        rect: DamageRect,
        format: DrmPixelFormat,
        encoded_rect_bytes: &[u8],
    ) -> Result<(), String> {
        self.commits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(DrmFrameCommit {
                rect,
                format,
                payload_bytes: encoded_rect_bytes.len(),
            });
        let mut fb = self.fb_rgb565.lock().unwrap_or_else(|e| e.into_inner());
        let rw = rect.width as usize;
        for row in 0..rect.height as usize {
            let y = rect.y as usize + row;
            if y >= self.height as usize {
                break;
            }
            for col in 0..rw {
                let x = rect.x as usize + col;
                if x >= self.width as usize {
                    break;
                }
                let src = (row * rw + col) * 2;
                if src + 1 < encoded_rect_bytes.len() {
                    fb[y * self.width as usize + x] =
                        u16::from_le_bytes([encoded_rect_bytes[src], encoded_rect_bytes[src + 1]]);
                }
            }
        }
        Ok(())
    }
}

fn abs_box(x: f32, y: f32, w: f32, h: f32, color: Color) -> CompiledStyle {
    CompiledStyle {
        layout: LayoutStyle {
            position: PositionMode::Absolute,
            inset: InsetEdges {
                left: Dimension::Px(x),
                top: Dimension::Px(y),
                ..InsetEdges::AUTO
            },
            width: Dimension::Px(w),
            height: Dimension::Px(h),
            ..LayoutStyle::default()
        },
        paint: PaintStyle {
            background_color: color,
            ..PaintStyle::default()
        },
        ..CompiledStyle::default()
    }
}

fn is_red_rgb565(px: u16) -> bool {
    let r = (px >> 11) & 0x1f;
    let g = (px >> 5) & 0x3f;
    let b = px & 0x1f;
    r > 20 && g < 10 && b < 10
}

#[test]
fn zero_duration_and_settled_compositor_anims_never_snap_back_on_partial_damage() {
    let (w, h) = (320u32, 160u32);
    let fb = Arc::new(Mutex::new(vec![0u16; (w * h) as usize]));
    let commits = Arc::new(Mutex::new(Vec::new()));
    let sink = RecordingFbSink {
        width: w,
        height: h,
        fb_rgb565: Arc::clone(&fb),
        commits: Arc::clone(&commits),
    };
    let mut tree = ViewTree::new();
    let root = tree.create_compiled_node(
        None,
        "div",
        ElementAttrs::default(),
        abs_box(0.0, 0.0, w as f32, h as f32, Color::BLACK),
        ElementRoleFlags::NONE,
    );
    let mover = tree.create_compiled_node(
        Some(root),
        "div",
        ElementAttrs::default(),
        abs_box(10.0, 10.0, 40.0, 30.0, Color::rgb(255, 0, 0)),
        ElementRoleFlags::NONE,
    );
    let sibling = tree.create_compiled_node(
        Some(root),
        "div",
        ElementAttrs::default(),
        abs_box(240.0, 100.0, 40.0, 30.0, Color::rgb(0, 0, 255)),
        ElementRoleFlags::NONE,
    );
    let sib_op = Signal::new(1.0_f32);
    tree.bind_paint_opacity(sibling, sib_op);
    // Zero-duration animation starts already settled at x += 100 (screen x = 110..150).
    tree.start_compositor_anim(CompositorAnimSpec {
        layer_id: LayerId(mover.index),
        target: AnimTarget::TranslateX,
        start_at: Timestamp(0),
        duration_us: 0,
        from: 0.0,
        to: 100.0,
        curve: AnimCurve::Linear,
    });

    let cfg = KioskHostConfig {
        width: w,
        height: h,
        ..KioskHostConfig::default()
    };
    let mut host = KioskAppHost::new(CoreApp::from_tree(tree), sink, cfg).unwrap();

    let f1 = host.render_and_submit();
    assert!(f1.commit_count > 0);
    let _ = host.wait_flushed(f1.flush_seq);
    {
        let buf = fb.lock().unwrap();
        assert!(
            is_red_rgb565(buf[25 * w as usize + 130]),
            "zero-duration anim must render at target x=130 on frame 1"
        );
        assert!(
            !is_red_rgb565(buf[25 * w as usize + 30]),
            "zero-duration anim must not render at base x=30 on frame 1"
        );
    }

    // Mutate an unrelated sibling so frame 2 executes a partial-damage frame.
    sib_op.set(0.4);
    let f2 = host.render_and_submit();
    assert!(f2.commit_count > 0);
    let _ = host.wait_flushed(f2.flush_seq);
    {
        let buf = fb.lock().unwrap();
        assert!(
            is_red_rgb565(buf[25 * w as usize + 130]),
            "settled compositor anim must stay at target x=130 after unrelated sibling damage"
        );
        assert!(
            !is_red_rgb565(buf[25 * w as usize + 30]),
            "settled compositor anim must not snap back to base x=30"
        );
    }
}
