//! Real-world stress benchmark workloads for `krui-bench --suite stress`.

use krui::{
    krui, Callback, CanvasContext2D, CanvasDraw, Color, Computed, EngineSession, NodeId, Signal,
    Size,
};
use std::cell::RefCell;
use std::rc::Rc;

const GALLERY_CARD_COUNT: usize = 500;
const VIRTUAL_TOTAL_ROWS: usize = 10_000;
const VIRTUAL_WINDOW_ROWS: usize = 60;
const VIRTUAL_ROW_H_PX: f32 = 36.0;
const EXCEL_ROWS: usize = 1_000;
const EXCEL_COLS: usize = 20;

#[derive(Clone, PartialEq)]
struct GalleryCard {
    id: u32,
    title: String,
    subtitle: String,
    badge: String,
}

#[derive(Clone, PartialEq)]
pub(crate) struct VirtualRow {
    id: u32,
    label: String,
    detail: String,
    tag: String,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct GridViewportState {
    pub scroll_row: usize,
    pub active_row: usize,
    pub active_col: usize,
    pub edit_seq: u32,
}

fn make_gallery_cards() -> Vec<GalleryCard> {
    (0..GALLERY_CARD_COUNT)
        .map(|i| GalleryCard {
            id: i as u32 + 1,
            title: format!("Item #{i:04}"),
            subtitle: format!("한국어 레이아웃 항목 {i}"),
            badge: format!("B{}", i % 10),
        })
        .collect()
}

fn make_virtual_rows(start: usize) -> Vec<VirtualRow> {
    (0..VIRTUAL_WINDOW_ROWS)
        .map(|offset| {
            let idx = (start + offset) % VIRTUAL_TOTAL_ROWS;
            VirtualRow {
                id: idx as u32 + 1,
                label: format!("Row #{idx:05}"),
                detail: format!("가상 스크롤 데이터 행 {idx} / 10000"),
                tag: if idx.is_multiple_of(3) {
                    "OK".to_string()
                } else {
                    "RUN".to_string()
                },
            }
        })
        .collect()
}

pub(crate) struct Sparse2500Handle {
    pub active: Signal<bool>,
    pub hits: Signal<u32>,
    pub input_text: Signal<String>,
    pub btn_center: (f32, f32),
    pub input_id: Option<NodeId>,
}

pub(crate) fn mount_sparse_2500(session: &mut EngineSession, dt: f32) -> Sparse2500Handle {
    let active = Signal::new(false);
    let hits = Signal::new(0_u32);
    let input_text = Signal::new(String::new());
    let cards = Signal::new(make_gallery_cards());
    let btn_class = Computed::new(move || {
        if active.get() {
            "action-btn active"
        } else {
            "action-btn"
        }
        .to_string()
    });
    let status = Computed::new(move || format!("Hits: {}", hits.get()));
    let pill_state = Computed::new(move || if active.get() { "on" } else { "off" }.to_string());
    let on_toggle = Callback::new(move |()| {
        active.update(|v| *v = !*v);
        hits.update(|c| *c += 1);
    });
    mount_gallery_dom(
        session,
        GalleryDomBindings {
            cards,
            btn_class,
            status,
            pill_state,
            input_text,
            on_toggle,
        },
    );
    let _ = session.step_frame_with_gpu_wait(dt);
    let btn_center = session
        .tree
        .find_by_id("toggle-btn")
        .and_then(|id| session.tree.node_layout(id))
        .map(|r| (r.x + r.width * 0.5, r.y + r.height * 0.5))
        .unwrap_or((120.0, 36.0));
    let input_id = session.tree.find_by_id("ime-input");
    Sparse2500Handle {
        active,
        hits,
        input_text,
        btn_center,
        input_id,
    }
}

struct GalleryDomBindings {
    cards: Signal<Vec<GalleryCard>>,
    btn_class: Computed<String>,
    status: Computed<String>,
    pill_state: Computed<String>,
    input_text: Signal<String>,
    on_toggle: Callback<()>,
}

fn mount_gallery_dom(session: &mut EngineSession, b: GalleryDomBindings) {
    let GalleryDomBindings {
        cards,
        btn_class,
        status,
        pill_state,
        input_text,
        on_toggle,
    } = b;
    session.tree.mount_with(|| {
        krui!(
            r#"
            <style>
                .shell { display: flex; flex-direction: column; width: 100%; height: 100%; background: #0f172a; color: #e2e8f0; }
                .bar { display: flex; flex-direction: row; align-items: center; gap: 12px; padding: 12px; background: #1e293b; }
                .action-btn { padding: 8px 14px; background: #38bdf8; color: #082f49; border-radius: 6px; }
                .action-btn.active { background: #4ade80; color: #052e16; }
                .action-btn:hover { background: #7dd3fc; }
                .pill { padding: 4px 10px; background: #334155; border-radius: 999px; }
                .gallery { display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px; padding: 12px; overflow-y: scroll; flex: 1; }
                .gcard { display: flex; flex-direction: column; width: 140px; padding: 8px; gap: 4px; background: #1e293b; border-radius: 8px; }
                .gtitle { font-size: 13px; color: #f8fafc; }
                .gsub { font-size: 11px; color: #94a3b8; }
                .gbadge { font-size: 10px; color: #38bdf8; }
            </style>
            <div class="shell">
                <div class="bar">
                    <button id="toggle-btn" class={btn_class} onclick={on_toggle}>{status}</button>
                    <span id="pill-badge" class="pill" data-active={pill_state}>Mode</span>
                    <input id="ime-input" type="text" style="width: 240px; height: 32px; background: #0f172a; color: #f8fafc;" bind:value={input_text} />
                </div>
                <ul class="gallery">
                    <for each={card in cards} key={card.id}>
                        <li class="gcard">
                            <span class="gtitle">{card.title}</span>
                            <span class="gsub">{card.subtitle}</span>
                            <span class="gbadge">{card.badge}</span>
                            <button class="action-btn">Go</button>
                        </li>
                    </for>
                </ul>
            </div>
            "#
        )
    });
}

pub(crate) fn step_sparse_2500(session: &mut EngineSession, h: &Sparse2500Handle, step: usize) {
    match step % 3 {
        0 => {
            let offset = if (step / 3).is_multiple_of(2) {
                0.0
            } else {
                420.0
            };
            let _ = session
                .tree
                .dispatch_pointer_move(h.btn_center.0 + offset, h.btn_center.1);
        }
        1 => {
            h.active.update(|v| *v = !*v);
            h.hits.update(|c| *c += 1);
        }
        _ => {
            if let Some(id) = h.input_id {
                let _ = session.tree.set_focus_to_node(id);
                let phase = (step / 3) % 4;
                match phase {
                    0 => {
                        let _ = session.tree.dispatch_ime_preedit("ㅎ");
                    }
                    1 => {
                        let _ = session.tree.dispatch_ime_preedit("하");
                    }
                    2 => {
                        let _ = session.tree.dispatch_ime_preedit("한");
                    }
                    _ => {
                        let _ = session.tree.dispatch_text_input("한");
                        if h.input_text.get().len() > 24 {
                            h.input_text.set(String::new());
                        }
                    }
                }
            }
        }
    }
}

pub(crate) struct VirtualListHandle {
    pub rows: Signal<Vec<VirtualRow>>,
    pub scroll_id: Option<NodeId>,
    pub window_start: usize,
    pub local_scroll_y: f32,
}

pub(crate) fn mount_virtual_list(session: &mut EngineSession, dt: f32) -> VirtualListHandle {
    let rows = Signal::new(make_virtual_rows(0));
    session.tree.mount_with(|| {
        krui!(
            r#"
            <style>
                .vshell { width: 100%; height: 100%; background: #0f172a; color: #f8fafc; }
                .vscroll { display: flex; flex-direction: column; width: 100%; height: 100%; overflow-y: scroll; }
                .vrow { display: flex; flex-direction: row; align-items: center; height: 36px; padding: 0 12px; gap: 12px; background: #1e293b; }
                .vlabel { width: 120px; font-size: 13px; color: #f8fafc; }
                .vdetail { flex: 1; font-size: 12px; color: #94a3b8; }
                .vtag { font-size: 11px; color: #38bdf8; }
            </style>
            <div class="vshell">
                <ul id="vlist-scroll" class="vscroll">
                    <for each={row in rows} key={row.id}>
                        <li class="vrow">
                            <span class="vlabel">{row.label}</span>
                            <span class="vdetail">{row.detail}</span>
                            <span class="vtag">{row.tag}</span>
                        </li>
                    </for>
                </ul>
            </div>
            "#
        )
    });
    let _ = session.step_frame_with_gpu_wait(dt);
    let scroll_id = session.tree.find_by_id("vlist-scroll");
    VirtualListHandle {
        rows,
        scroll_id,
        window_start: 0,
        local_scroll_y: 0.0,
    }
}

pub(crate) fn step_virtual_list(
    session: &mut EngineSession,
    h: &mut VirtualListHandle,
    sub_row_only: bool,
) {
    let Some(id) = h.scroll_id else {
        return;
    };
    h.local_scroll_y += 4.0;
    if !sub_row_only && h.local_scroll_y >= VIRTUAL_ROW_H_PX * 12.0 {
        h.window_start = (h.window_start + 12) % VIRTUAL_TOTAL_ROWS;
        h.local_scroll_y -= VIRTUAL_ROW_H_PX * 12.0;
        h.rows.set(make_virtual_rows(h.window_start));
    } else if h.local_scroll_y > 1200.0 {
        h.local_scroll_y = 4.0;
    }
    let _ = session.tree.set_scroll_offsets(id, 0.0, h.local_scroll_y);
}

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

pub(crate) fn mount_excel_grid(session: &mut EngineSession, dt: f32) -> ExcelGridHandle {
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
    session.tree.mount_with(|| {
        krui!(
            r#"
            <style>
                .xshell { display: flex; flex-direction: column; width: 100%; height: 100%; background: #0f172a; color: #f8fafc; }
                .xbar { display: flex; flex-direction: row; align-items: center; gap: 8px; padding: 8px 12px; background: #1e293b; }
                .xheaders { display: flex; flex-direction: row; height: 24px; background: #1e293b; }
                .xhdr { flex: 1; font-size: 11px; color: #94a3b8; }
            </style>
            <div class="xshell">
                <div class="xbar">
                    <span>fx</span>
                    <input style="width: 360px; height: 26px; background: #0f172a; color: #f8fafc;" bind:value={formula} />
                </div>
                <div class="xheaders">
                    <span class="xhdr">A</span><span class="xhdr">B</span><span class="xhdr">C</span><span class="xhdr">D</span><span class="xhdr">E</span>
                    <span class="xhdr">F</span><span class="xhdr">G</span><span class="xhdr">H</span><span class="xhdr">I</span><span class="xhdr">J</span>
                    <span class="xhdr">K</span><span class="xhdr">L</span><span class="xhdr">M</span><span class="xhdr">N</span><span class="xhdr">O</span>
                    <span class="xhdr">P</span><span class="xhdr">Q</span><span class="xhdr">R</span><span class="xhdr">S</span><span class="xhdr">T</span>
                </div>
                <canvas id="grid-canvas" style="width: 1280px; height: 720px; background: #0f172a;" draw={draw_grid} />
            </div>
            "#
        )
    });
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
