//! Real-world stress benchmark workloads for `krui-bench --suite stress`.

mod excel_grid;
pub(crate) use excel_grid::{mount_excel_grid, step_excel_grid};

use krui_core::{CoreApp, ElementRoleFlags, ViewTree};
use krui_signals::{Callback, Computed, Signal};
use krui_ui_types::NodeId;
use krui_winit::EngineSession;

const GALLERY_CARD_COUNT: usize = 500;
const VIRTUAL_TOTAL_ROWS: usize = 10_000;
const VIRTUAL_WINDOW_ROWS: usize = 60;
const VIRTUAL_ROW_H_PX: f32 = 36.0;
const EXCEL_ROWS: usize = 1_000;
const EXCEL_COLS: usize = 20;

#[derive(Clone, Default, PartialEq)]
struct GalleryCard {
    id: u32,
    title: String,
    subtitle: String,
    badge: String,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct VirtualRow {
    id: u32,
    label: String,
    detail: String,
    tag: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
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

pub(crate) fn mount_sparse_2500(session: &mut EngineSession<CoreApp>, dt: f32) -> Sparse2500Handle {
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
        .app()
        .tree()
        .find_by_id("toggle-btn")
        .and_then(|id| session.app().tree().node_layout(id))
        .map(|r| (r.x + r.width * 0.5, r.y + r.height * 0.5))
        .unwrap_or((120.0, 36.0));
    let input_id = session.app().tree().find_by_id("ime-input");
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

fn mount_gallery_dom(session: &mut EngineSession<CoreApp>, b: GalleryDomBindings) {
    let GalleryDomBindings {
        cards,
        btn_class,
        status,
        pill_state,
        input_text,
        on_toggle,
    } = b;
    let tree = session.app_mut().tree_mut();
    tree.add_author_stylesheet(
        r#"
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
        "#,
    );
    let shell = tree.create_html_element(None, "div");
    tree.set_element_classes(shell, &["shell"]);
    let bar = tree.create_html_element(Some(shell), "div");
    tree.set_element_classes(bar, &["bar"]);
    let btn = tree.create_element_node(
        Some(bar),
        "button",
        Some("toggle-btn".into()),
        None,
        ElementRoleFlags::BUTTON,
    );
    tree.set_element_classes(btn, &["action-btn"]);
    tree.set_on_click(btn, on_toggle);
    tree.bind_dynamic_text(btn, move || status.get());
    tree.bind_dynamic_attr(btn, "class", move || Some(btn_class.get()));
    let pill = tree.create_element_node(
        Some(bar),
        "span",
        Some("pill-badge".into()),
        None,
        ElementRoleFlags::NONE,
    );
    tree.set_element_classes(pill, &["pill"]);
    tree.set_static_text(pill, "Mode");
    tree.bind_dynamic_attr(pill, "data-active", move || Some(pill_state.get()));
    let inp = tree.create_element_node(
        Some(bar),
        "input",
        Some("ime-input".into()),
        None,
        ElementRoleFlags::INPUT,
    );
    tree.set_inline_style(
        inp,
        "width: 240px; height: 32px; background: #0f172a; color: #f8fafc;",
    );
    tree.set_on_input(inp, move |v: String| input_text.set(v));
    mount_gallery_cards(tree, shell, cards);
}

fn mount_gallery_cards(tree: &mut ViewTree, shell: NodeId, cards: Signal<Vec<GalleryCard>>) {
    let gallery = tree.create_html_element(Some(shell), "ul");
    tree.set_element_classes(gallery, &["gallery"]);
    tree.mount_for(
        Some(gallery),
        move || cards.get(),
        |c: &GalleryCard| c.id,
        |t, parent, item| {
            let li = t.create_html_element(parent, "li");
            t.set_element_classes(li, &["gcard"]);
            let title = t.create_html_element(Some(li), "span");
            t.set_element_classes(title, &["gtitle"]);
            t.bind_dynamic_text(title, move || item.get().title);
            let sub = t.create_html_element(Some(li), "span");
            t.set_element_classes(sub, &["gsub"]);
            t.bind_dynamic_text(sub, move || item.get().subtitle);
            let badge = t.create_html_element(Some(li), "span");
            t.set_element_classes(badge, &["gbadge"]);
            t.bind_dynamic_text(badge, move || item.get().badge);
            let go = t.create_html_element(Some(li), "button");
            t.set_element_classes(go, &["action-btn"]);
            t.set_static_text(go, "Go");
            vec![li]
        },
        None,
    );
}

pub(crate) fn step_sparse_2500(
    session: &mut EngineSession<CoreApp>,
    h: &Sparse2500Handle,
    step: usize,
) {
    match step % 3 {
        0 => {
            let offset = if (step / 3).is_multiple_of(2) {
                0.0
            } else {
                420.0
            };
            let _ = session
                .app_mut()
                .tree_mut()
                .dispatch_pointer_move(h.btn_center.0 + offset, h.btn_center.1);
        }
        1 => {
            h.active.update(|v| *v = !*v);
            h.hits.update(|c| *c += 1);
        }
        _ => {
            if let Some(id) = h.input_id {
                let _ = session.app_mut().tree_mut().set_focus_to_node(id);
                let phase = (step / 3) % 4;
                match phase {
                    0 => {
                        let _ = session.app_mut().tree_mut().dispatch_ime_preedit("ㅎ");
                    }
                    1 => {
                        let _ = session.app_mut().tree_mut().dispatch_ime_preedit("하");
                    }
                    2 => {
                        let _ = session.app_mut().tree_mut().dispatch_ime_preedit("한");
                    }
                    _ => {
                        let _ = session.app_mut().tree_mut().dispatch_text_input("한");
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

pub(crate) fn mount_virtual_list(
    session: &mut EngineSession<CoreApp>,
    dt: f32,
) -> VirtualListHandle {
    let rows = Signal::new(make_virtual_rows(0));
    let tree = session.app_mut().tree_mut();
    tree.add_author_stylesheet(
        r#"
        .vshell { width: 100%; height: 100%; background: #0f172a; color: #f8fafc; }
        .vscroll { display: flex; flex-direction: column; width: 100%; height: 100%; overflow-y: scroll; }
        .vrow { display: flex; flex-direction: row; align-items: center; height: 36px; padding: 0 12px; gap: 12px; background: #1e293b; }
        .vlabel { width: 120px; font-size: 13px; color: #f8fafc; }
        .vdetail { flex: 1; font-size: 12px; color: #94a3b8; }
        .vtag { font-size: 11px; color: #38bdf8; }
        "#,
    );
    let vshell = tree.create_html_element(None, "div");
    tree.set_element_classes(vshell, &["vshell"]);
    let vscroll = tree.create_element_node(
        Some(vshell),
        "ul",
        Some("vlist-scroll".into()),
        None,
        ElementRoleFlags::NONE,
    );
    tree.set_element_classes(vscroll, &["vscroll"]);
    tree.mount_for(
        Some(vscroll),
        move || rows.get(),
        |r: &VirtualRow| r.id,
        |t, parent, row| {
            let li = t.create_html_element(parent, "li");
            t.set_element_classes(li, &["vrow"]);
            let label = t.create_html_element(Some(li), "span");
            t.set_element_classes(label, &["vlabel"]);
            t.bind_dynamic_text(label, move || row.get().label);
            let detail = t.create_html_element(Some(li), "span");
            t.set_element_classes(detail, &["vdetail"]);
            t.bind_dynamic_text(detail, move || row.get().detail);
            let tag = t.create_html_element(Some(li), "span");
            t.set_element_classes(tag, &["vtag"]);
            t.bind_dynamic_text(tag, move || row.get().tag);
            vec![li]
        },
        None,
    );
    let _ = session.step_frame_with_gpu_wait(dt);
    let scroll_id = session.app().tree().find_by_id("vlist-scroll");
    VirtualListHandle {
        rows,
        scroll_id,
        window_start: 0,
        local_scroll_y: 0.0,
    }
}

pub(crate) fn step_virtual_list(
    session: &mut EngineSession<CoreApp>,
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
    let _ = session
        .app_mut()
        .tree_mut()
        .set_scroll_offsets(id, 0.0, h.local_scroll_y);
}
