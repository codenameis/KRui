#![cfg(test)]
//! End-to-end runtime verification of `.htmlx` + `Widget`/`View` over `krui_native::TestHarness`.

mod support_e2e {
    pub mod item_chip;
    pub mod main_page;
    pub mod stop_bubble;
}

use krui_native::TestHarness;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::Duration;
use support_e2e::main_page::{ControlItem, ItemService, MainPage};
use support_e2e::stop_bubble::StopBubble;
use tokio::sync::oneshot;
use ui::{Async, Provide, Use};

struct GatedService {
    next_id: AtomicU64,
    gates: Mutex<Vec<oneshot::Receiver<Result<ControlItem, String>>>>,
    drop_txs: Mutex<Vec<mpsc::SyncSender<()>>>,
}

impl GatedService {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            gates: Mutex::new(Vec::new()),
            drop_txs: Mutex::new(Vec::new()),
        }
    }

    fn enqueue(
        &self,
    ) -> (
        oneshot::Sender<Result<ControlItem, String>>,
        mpsc::Receiver<()>,
    ) {
        let (tx, rx) = oneshot::channel();
        let (drop_tx, drop_rx) = mpsc::sync_channel(1);
        self.gates.lock().expect("gates").push(rx);
        self.drop_txs.lock().expect("drops").push(drop_tx);
        (tx, drop_rx)
    }
}

struct DropGuard(mpsc::SyncSender<()>);
impl Drop for DropGuard {
    fn drop(&mut self) {
        let _sent = self.0.try_send(());
    }
}

impl ItemService for GatedService {
    fn fetch_next_item(&self) -> Async<Result<ControlItem, String>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let rx = self.gates.lock().expect("gates").remove(0);
        let drop_tx = self.drop_txs.lock().expect("drops").remove(0);
        let guard = DropGuard(drop_tx);
        Async::new(async move {
            let _guard = guard;
            let _ = id;
            match rx.await {
                Ok(res) => res,
                Err(_) => Err("cancelled".into()),
            }
        })
    }
}

struct TestApp {
    svc: Use<dyn ItemService>,
}

impl Provide<dyn ItemService> for TestApp {
    fn provide(&self) -> Use<dyn ItemService> {
        self.svc.clone()
    }
}

#[test]
fn showcase_full_unidirectional_flow_and_keyed_state_preservation() {
    let svc = Arc::new(GatedService::new());
    let app = TestApp {
        svc: Use::from_arc(svc.clone()),
    };
    let mut harness = TestHarness::<MainPage, TestApp>::mount(&app).expect("mount harness");
    harness.layout(800, 600);

    let (console, req_btn) = assert_initial_state(&harness);
    verify_first_job_and_chip_click(&mut harness, &svc, req_btn, console);
    verify_keyed_reorder_preserves_state(&mut harness, &svc, req_btn);
}

fn assert_initial_state(
    harness: &TestHarness<'_, MainPage, TestApp>,
) -> (krui_ui_types::BridgeNodeId, krui_ui_types::BridgeNodeId) {
    assert!(harness.find_nodes_by_class("chip").is_empty());
    let console = harness.find_nodes_by_class("console")[0];
    assert_eq!(harness.node_text(console).as_deref().unwrap_or(""), "");

    let req_btn = harness.find_nodes_by_class("request-btn")[0];
    assert_eq!(
        harness.node_attr(req_btn, "data-c").as_deref(),
        Some("main-page")
    );
    assert!(!harness.node_is_disabled(req_btn));
    (console, req_btn)
}

fn verify_first_job_and_chip_click(
    harness: &mut TestHarness<'_, MainPage, TestApp>,
    svc: &GatedService,
    req_btn: krui_ui_types::BridgeNodeId,
    console: krui_ui_types::BridgeNodeId,
) {
    let (tx1, _drop1) = svc.enqueue();
    harness.click_node(req_btn);
    assert!(harness.node_is_disabled(req_btn));
    assert!(
        harness
            .node_text(console)
            .unwrap_or_default()
            .contains("가져오는 중")
    );

    tx1.send(Ok(ControlItem {
        id: 1,
        title: "사용자 컨트롤 #1".into(),
        message: "1번 컨트롤을 눌러 출력된 메시지입니다.".into(),
    }))
    .expect("send item 1");
    assert!(harness.wait_for_jobs(Duration::from_secs(2)));
    assert!(!harness.node_is_disabled(req_btn));
    let titles = harness.find_nodes_by_class("chip-title");
    assert_eq!(titles.len(), 1);
    assert_eq!(
        harness.node_text(titles[0]).as_deref(),
        Some("사용자 컨트롤 #1")
    );

    harness.click_node(titles[0]);
    let chips = harness.find_nodes_by_class("chip");
    assert!(
        harness
            .node_classes(chips[0])
            .iter()
            .any(|c| c == "is-visited")
    );
    let badges = harness.find_nodes_by_class("chip-badge");
    assert_eq!(badges.len(), 1);
    assert_eq!(harness.node_text(badges[0]).as_deref(), Some("1회 클릭"));
    assert_eq!(
        harness.node_text(console).as_deref(),
        Some("[컨트롤 #1] 1번 컨트롤을 눌러 출력된 메시지입니다.")
    );
}

fn verify_keyed_reorder_preserves_state(
    harness: &mut TestHarness<'_, MainPage, TestApp>,
    svc: &GatedService,
    req_btn: krui_ui_types::BridgeNodeId,
) {
    let (tx2, _drop2) = svc.enqueue();
    harness.click_node(req_btn);
    tx2.send(Ok(ControlItem {
        id: 2,
        title: "사용자 컨트롤 #2".into(),
        message: "2번 메시지".into(),
    }))
    .expect("send item 2");
    assert!(harness.wait_for_jobs(Duration::from_secs(2)));
    assert_eq!(harness.find_nodes_by_class("chip").len(), 2);

    let reorder_btn = harness.find_nodes_by_class("reorder-btn")[0];
    harness.click_node(reorder_btn);
    let reordered_titles = harness.find_nodes_by_class("chip-title");
    assert_eq!(reordered_titles.len(), 2);
    assert_eq!(
        harness.node_text(reordered_titles[0]).as_deref(),
        Some("사용자 컨트롤 #2")
    );
    assert_eq!(
        harness.node_text(reordered_titles[1]).as_deref(),
        Some("사용자 컨트롤 #1")
    );
    let reordered_chips = harness.find_nodes_by_class("chip");
    assert_eq!(reordered_chips.len(), 2);
    assert!(
        !harness
            .node_classes(reordered_chips[0])
            .iter()
            .any(|c| c == "is-visited"),
        "unclicked item #2 must not inherit visited class after reorder"
    );
    assert!(
        harness
            .node_classes(reordered_chips[1])
            .iter()
            .any(|c| c == "is-visited"),
        "clicked item #1 must retain visited class after reorder"
    );
    let badges = harness.find_nodes_by_class("chip-badge");
    assert_eq!(badges.len(), 1);
    assert_eq!(harness.node_text(badges[0]).as_deref(), Some("1회 클릭"));
}

#[test]
fn job_drop_cancels_inflight_task() {
    let svc = Arc::new(GatedService::new());
    let app = TestApp {
        svc: Use::from_arc(svc.clone()),
    };
    let (_tx, drop_rx) = svc.enqueue();
    {
        let mut harness = TestHarness::<MainPage, TestApp>::mount(&app).expect("mount harness");
        let req_btn = harness.find_nodes_by_class("request-btn")[0];
        harness.click_node(req_btn);
        assert!(harness.node_is_disabled(req_btn));
        harness.unmount();
    }
    assert!(
        drop_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "unmounting must cancel active Job future"
    );
}

#[test]
fn click_stop_blocks_ancestor_bubbling() {
    let ctx = ();
    let mut harness = TestHarness::<StopBubble, ()>::mount(&ctx).expect("mount stop bubble");
    let stop_btn = harness.find_nodes_by_class("inner-stop")[0];
    let bubble_btn = harness.find_nodes_by_class("inner-bubble")[0];
    let counts = harness.find_nodes_by_class("counts")[0];

    harness.click_node(stop_btn);
    assert_eq!(harness.node_text(counts).as_deref(), Some("0:1"));

    harness.click_node(bubble_btn);
    assert_eq!(harness.node_text(counts).as_deref(), Some("1:2"));
}

#[test]
fn showcase_main_page_renders_sans_serif_text_without_notdef_glyphs() {
    use krui_renderer::{RendererBackend, TinySkiaRenderer};
    use krui_scene::{DrawPrimitive, GpuResourceLimits};
    use krui_style::FontFamilyStack;

    let svc = Arc::new(GatedService::new());
    let app = TestApp {
        svc: Use::from_arc(svc),
    };
    let mut harness = TestHarness::<MainPage, TestApp>::mount(&app).expect("mount harness");
    let scene = harness.build_paint_scene(800, 600);
    let req_btn = harness.find_nodes_by_class("request-btn")[0];
    let btn_style = harness
        .tree()
        .node_computed_style(req_btn)
        .expect("request button computed style");
    assert_eq!(
        btn_style.text.font_family,
        FontFamilyStack::FluentUI,
        "showcase button must inherit sans-serif FluentUI stack, got {:?}",
        btn_style.text.font_family
    );
    let mut glyph_total = 0_usize;
    let mut notdef_total = 0_usize;
    for prim in &scene.primitives {
        if let DrawPrimitive::TextGlyphs { glyphs, .. } = prim {
            glyph_total += glyphs.len();
            notdef_total += glyphs.iter().filter(|g| g.is_notdef).count();
        }
    }
    assert!(glyph_total > 0, "expected showcase button glyphs");
    assert_eq!(notdef_total, 0, "showcase must render zero .notdef glyphs");

    let mut renderer = TinySkiaRenderer::new(800, 600, GpuResourceLimits::default());
    let _ = renderer.render_scene(&scene);
    let fb = renderer.framebuffer_rgba().expect("framebuffer");
    let btn_rect = harness
        .tree()
        .node_layout(req_btn)
        .expect("request button layout");
    let (bx, by, bw, bh) = (
        btn_rect.x.round().max(0.0) as u32,
        btn_rect.y.round().max(0.0) as u32,
        btn_rect.width.round().max(1.0) as u32,
        btn_rect.height.round().max(1.0) as u32,
    );
    let mut bright_ink_px = 0_usize;
    for py in by..(by + bh).min(600) {
        for px in bx..(bx + bw).min(800) {
            let idx = ((py * 800 + px) * 4) as usize;
            if fb[idx] > 200 && fb[idx + 1] > 200 && fb[idx + 2] > 200 {
                bright_ink_px += 1;
            }
        }
    }
    assert!(
        bright_ink_px > 40,
        "expected visible white text ink inside showcase button, got {bright_ink_px} px"
    );
}
