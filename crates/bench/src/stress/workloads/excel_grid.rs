//! Excel-style 1,000×20 virtual canvas grid stress workload for `krui-bench`.

use super::{GridViewportState, EXCEL_COLS, EXCEL_ROWS};
use krui_core::{CoreApp, ElementRoleFlags};
use krui_signals::Signal;
use krui_style::Color;
use krui_ui_types::{CanvasContext2D, CanvasDraw, Size};
use krui_winit::EngineSession;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) struct ExcelGridHandle {
    pub state: Signal<GridViewportState>,
    pub cells: Rc<RefCell<Vec<String>>>,
}

fn make_excel_draw_cb(
    state: Signal<GridViewportState>,
    draw_cells: Rc<RefCell<Vec<String>>>,
) -> CanvasDraw {
    CanvasDraw::new(move |ctx: &mut CanvasContext2D, sz: Size| {
        let st = state.get();
        let store = draw_cells.borrow();
        let col_w = (sz.width / EXCEL_COLS as f32).max(40.0);
        let row_h = 26.0_f32;
        let vis_rows = ((sz.height / row_h).ceil() as usize).min(26);
        for vr in 0..vis_rows {
            let r = (st.scroll_row + vr) % EXCEL_ROWS;
            let y = vr as f32 * row_h;
            for c in 0..EXCEL_COLS {
                let x = c as f32 * col_w;
                let bg = if r == st.active_row && c == st.active_col {
                    Color::rgb(30, 64, 175)
                } else if r.is_multiple_of(2) {
                    Color::rgb(15, 23, 42)
                } else {
                    Color::rgb(24, 34, 54)
                };
                ctx.fill_rect(x + 0.5, y + 0.5, col_w - 1.0, row_h - 1.0, bg);
                if let Some(txt) = store.get(r * EXCEL_COLS + c) {
                    ctx.draw_text(
                        txt.as_str(),
                        x + 4.0,
                        y + 6.0,
                        12.0,
                        Color::rgb(226, 232, 240),
                    );
                }
            }
        }
    })
}

pub(crate) fn mount_excel_grid(session: &mut EngineSession<CoreApp>, dt: f32) -> ExcelGridHandle {
    let mut initial_cells = Vec::with_capacity(EXCEL_ROWS * EXCEL_COLS);
    for r in 0..EXCEL_ROWS {
        for c in 0..EXCEL_COLS {
            initial_cells.push(format!("{}", (r * EXCEL_COLS + c) % 997));
        }
    }
    let cells = Rc::new(RefCell::new(initial_cells));
    let state = Signal::new(GridViewportState {
        scroll_row: 0,
        active_row: 2,
        active_col: 3,
        edit_seq: 0,
    });
    let formula = Signal::new("=SUM(A1:T10)".to_string());
    let draw_grid = make_excel_draw_cb(state, Rc::clone(&cells));
    let tree = session.app_mut().tree_mut();
    tree.add_author_stylesheet(
        r#"
        .xshell { display: flex; flex-direction: column; width: 100%; height: 100%; background: #0f172a; color: #f8fafc; }
        .xbar { display: flex; flex-direction: row; align-items: center; gap: 8px; padding: 8px 12px; background: #1e293b; }
        .xheaders { display: flex; flex-direction: row; height: 24px; background: #1e293b; }
        .xhdr { flex: 1; font-size: 11px; color: #94a3b8; }
        "#,
    );
    let xshell = tree.create_html_element(None, "div");
    tree.set_element_classes(xshell, &["xshell"]);
    let xbar = tree.create_html_element(Some(xshell), "div");
    tree.set_element_classes(xbar, &["xbar"]);
    let fx = tree.create_html_element(Some(xbar), "span");
    tree.set_static_text(fx, "fx");
    let inp = tree.create_html_element(Some(xbar), "input");
    tree.set_inline_style(
        inp,
        "width: 360px; height: 26px; background: #0f172a; color: #f8fafc;",
    );
    tree.set_on_input(inp, move |v: String| formula.set(v));
    let xhdrs = tree.create_html_element(Some(xshell), "div");
    tree.set_element_classes(xhdrs, &["xheaders"]);
    for col in 'A'..='T' {
        let sp = tree.create_html_element(Some(xhdrs), "span");
        tree.set_element_classes(sp, &["xhdr"]);
        tree.set_static_text(sp, &col.to_string());
    }
    let canvas = tree.create_element_node(
        Some(xshell),
        "canvas",
        Some("grid-canvas".into()),
        None,
        ElementRoleFlags::CANVAS,
    );
    tree.set_inline_style(canvas, "width: 1280px; height: 720px; background: #0f172a;");
    tree.set_canvas_draw(canvas, draw_grid);
    let _ = session.step_frame_with_gpu_wait(dt);
    ExcelGridHandle { state, cells }
}

pub(crate) fn step_excel_grid(h: &ExcelGridHandle, step: usize) {
    h.state.update(|st| {
        st.scroll_row = (st.scroll_row + 1) % (EXCEL_ROWS - 30);
        st.active_row = (st.scroll_row + (step % 15)) % EXCEL_ROWS;
        st.active_col = step % EXCEL_COLS;
        st.edit_seq = st.edit_seq.wrapping_add(1);
        if let Some(cell) = h
            .cells
            .borrow_mut()
            .get_mut(st.active_row * EXCEL_COLS + st.active_col)
        {
            *cell = format!("{}", st.edit_seq);
        }
    });
}
