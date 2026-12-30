//! Steady-state hot-path heap allocation gate using `dhat::Alloc`.
//!
//! Run with:
//! `cargo run -p krui-bench --features dhat-heap --bin dhat_hot_path --release`

#![forbid(unsafe_code)]

use krui_core::{CoreApp, ElementRoleFlags};
use krui_host_api::{FrameCommit, HostedApp};
use krui_signals::{Signal, reset_reactive_runtime};
use krui_ui_types::{Size, Timestamp};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

const VIEWPORT_W: u32 = 800;
const VIEWPORT_H: u32 = 600;
const WARMUP_FRAMES: u64 = 16;
const MEASURED_FRAMES: u64 = 64;
const FRAME_STEP_NS: u64 = 16_666_667;

fn build_steady_app() -> (CoreApp, Signal<f32>) {
    reset_reactive_runtime();
    let mut app = CoreApp::new();
    let tx = Signal::new(0.0_f32);
    app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { display: flex; flex-direction: column; width: 800px; height: 600px; gap: 8px; }
             .card { width: 240px; height: 48px; background-color: rgb(32, 48, 80); border-radius: 6px; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        for i in 0..24 {
            let card =
                tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
            tree.set_element_classes(card, &["card"]);
            if i == 0 {
                let tx_sig = tx;
                tree.bind_paint_opacity(card, Signal::new(0.9_f32));
                tree.bind_paint_eval(
                    card,
                    move || tx_sig.get(),
                    |p, v| p.transform.translate_x = v,
                );
            }
        }
    });
    app.resize(Size::new(VIEWPORT_W as f32, VIEWPORT_H as f32), 1.0);
    (app, tx)
}

fn main() {
    let (mut app, tx) = build_steady_app();
    let mut commit =
        FrameCommit::with_capacity(VIEWPORT_W, VIEWPORT_H, krui_style::Color::TRANSPARENT, 256);
    let mut ts_ns: u64 = 0;

    // Warm up layout, style cascade, and retained/commit scene buffers outside profiler scope.
    for frame_idx in 0..WARMUP_FRAMES {
        ts_ns = ts_ns.saturating_add(FRAME_STEP_NS);
        tx.set((frame_idx % 8) as f32 * 4.0);
        drop(app.poll(Timestamp(ts_ns)));
        app.commit(Timestamp(ts_ns), &mut commit);
    }

    let profiler = dhat::Profiler::builder().testing().build();
    let before = dhat::HeapStats::get();

    for frame_idx in 0..MEASURED_FRAMES {
        ts_ns = ts_ns.saturating_add(FRAME_STEP_NS);
        tx.set((frame_idx % 8) as f32 * 4.0);
        drop(app.poll(Timestamp(ts_ns)));
        app.commit(Timestamp(ts_ns), &mut commit);
    }

    let after = dhat::HeapStats::get();
    drop(profiler);

    let delta_blocks = after.total_blocks.saturating_sub(before.total_blocks);
    let delta_bytes = after.total_bytes.saturating_sub(before.total_bytes);
    println!(
        "dhat_hot_path: frames={MEASURED_FRAMES} delta_blocks={delta_blocks} delta_bytes={delta_bytes} blocks_per_frame={:.2} bytes_per_frame={:.2}",
        delta_blocks as f64 / MEASURED_FRAMES as f64,
        delta_bytes as f64 / MEASURED_FRAMES as f64,
    );
}
