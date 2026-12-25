#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::{
    run_taffy_layout, CssDomMutation, CssEngine, CssNodeId, DeviceConfig, PointerKind,
    StyleSheetOrigin, TaffyLayoutHost,
};
use krui_style::{Color, ColorScheme, Dimension};
use taffy::{AvailableSpace, Cache, Layout, NodeId, RunMode, Size};

struct ResizeTestNode {
    stylo: CssNodeId,
    children: Vec<NodeId>,
    cache: Cache,
    unrounded: Layout,
    final_layout: Layout,
    measured: Size<f32>,
}

struct ResizeTestHost {
    nodes: Vec<ResizeTestNode>,
}

impl ResizeTestHost {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn alloc(&mut self, stylo: CssNodeId, measured: Size<f32>) -> NodeId {
        let id = NodeId::from(self.nodes.len() as u64);
        self.nodes.push(ResizeTestNode {
            stylo,
            children: Vec::new(),
            cache: Cache::new(),
            unrounded: Layout::new(),
            final_layout: Layout::new(),
            measured,
        });
        id
    }

    fn link(&mut self, parent: NodeId, children: &[NodeId]) {
        self.nodes[usize::from(parent)]
            .children
            .extend_from_slice(children);
    }

    fn clear_all_caches(&mut self) {
        for n in &mut self.nodes {
            n.cache.clear();
        }
    }

    fn snapshot_layouts(&self) -> Vec<(f32, f32, f32, f32)> {
        self.nodes
            .iter()
            .map(|n| {
                let l = n.final_layout;
                (l.location.x, l.location.y, l.size.width, l.size.height)
            })
            .collect()
    }
}

impl TaffyLayoutHost for ResizeTestHost {
    fn css_node_for_layout(&self, node: NodeId) -> Option<CssNodeId> {
        self.nodes.get(usize::from(node)).map(|n| n.stylo)
    }
    fn layout_children(&self, node: NodeId) -> &[NodeId] {
        &self.nodes[usize::from(node)].children
    }
    fn layout_cache_mut(&mut self, node: NodeId) -> &mut Cache {
        &mut self.nodes[usize::from(node)].cache
    }
    fn unrounded_layout(&self, node: NodeId) -> &Layout {
        &self.nodes[usize::from(node)].unrounded
    }
    fn set_unrounded_layout(&mut self, node: NodeId, layout: &Layout) {
        self.nodes[usize::from(node)].unrounded = *layout;
    }
    fn set_final_layout(&mut self, node: NodeId, layout: &Layout) {
        self.nodes[usize::from(node)].final_layout = *layout;
    }
    fn measure_leaf(
        &mut self,
        node: NodeId,
        known: Size<Option<f32>>,
        _: Size<AvailableSpace>,
        _: RunMode,
    ) -> Size<f32> {
        let m = self.nodes[usize::from(node)].measured;
        Size {
            width: known.width.unwrap_or(m.width),
            height: known.height.unwrap_or(m.height),
        }
    }
}

fn spawn_cls(eng: &mut CssEngine, tag: &str, cls: &str) -> CssNodeId {
    let id = eng.alloc_element(tag);
    if !cls.is_empty() {
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: id,
            classes: vec![cls.to_owned()],
        });
    }
    id
}

fn build_stylo_nodes() -> (CssEngine, [CssNodeId; 11]) {
    let mut eng = CssEngine::new(DeviceConfig {
        viewport_width: 1280.0,
        viewport_height: 800.0,
        dpr: 1.0,
        color_scheme: ColorScheme::Light,
        pointer: PointerKind::FineHover,
        unstyled: true,
    });
    let ids = [
        spawn_cls(&mut eng, "div", "root"),
        spawn_cls(&mut eng, "div", "wrap"),
        spawn_cls(&mut eng, "div", "fixed"),
        spawn_cls(&mut eng, "span", "leaf"),
        spawn_cls(&mut eng, "div", "pct"),
        spawn_cls(&mut eng, "div", "calc"),
        spawn_cls(&mut eng, "div", "mm"),
        spawn_cls(&mut eng, "div", "ratio"),
        spawn_cls(&mut eng, "section", ""),
        spawn_cls(&mut eng, "div", ""),
        spawn_cls(&mut eng, "span", "abs"),
    ];
    eng.set_root_element(ids[0]);
    for &(p, c) in &[
        (0, 1),
        (1, 2),
        (2, 3),
        (1, 4),
        (1, 5),
        (1, 6),
        (1, 7),
        (0, 8),
        (8, 9),
        (8, 10),
    ] {
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: ids[p],
            child: ids[c],
        });
    }
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        div.root { display: flex; flex-direction: column; width: 100%; padding: 8px; gap: 8px; }
        div.wrap { display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px; width: 100%; }
        div.fixed { display: flex; flex-direction: column; width: 140px; padding: 8px; }
        span.leaf { display: block; }
        div.pct { width: 50%; height: 24px; }
        div.calc { width: calc(50% - 16px); height: 24px; }
        div.mm { width: 25%; min-width: 120px; max-width: 240px; height: 24px; }
        div.ratio { width: 100px; aspect-ratio: 2 / 1; }
        section { display: grid; grid-template-columns: 1fr 120px; position: relative; gap: 8px; }
        span.abs { position: absolute; right: 4px; top: 4px; width: 20px; height: 12px; }
        "#,
    );
    eng.restyle();
    (eng, ids)
}

fn build_mixed_resize_fixture() -> (CssEngine, ResizeTestHost, NodeId) {
    let (eng, ids) = build_stylo_nodes();
    let mut host = ResizeTestHost::new();
    let nodes = [
        host.alloc(ids[0], Size::ZERO),
        host.alloc(ids[1], Size::ZERO),
        host.alloc(ids[2], Size::ZERO),
        host.alloc(
            ids[3],
            Size {
                width: 80.0,
                height: 18.0,
            },
        ),
        host.alloc(ids[4], Size::ZERO),
        host.alloc(ids[5], Size::ZERO),
        host.alloc(ids[6], Size::ZERO),
        host.alloc(ids[7], Size::ZERO),
        host.alloc(ids[8], Size::ZERO),
        host.alloc(
            ids[9],
            Size {
                width: 60.0,
                height: 20.0,
            },
        ),
        host.alloc(ids[10], Size::ZERO),
    ];
    host.link(nodes[0], &[nodes[1], nodes[8]]);
    host.link(
        nodes[1],
        &[nodes[2], nodes[4], nodes[5], nodes[6], nodes[7]],
    );
    host.link(nodes[2], &[nodes[3]]);
    host.link(nodes[8], &[nodes[9], nodes[10]]);
    (eng, host, nodes[0])
}

#[test]
fn cached_resize_layouts_are_bit_identical_to_cold_layouts() {
    let (engine, mut cached_host, root_c) = build_mixed_resize_fixture();
    for width in [480.0_f32, 640.0, 880.0, 916.0, 1280.0, 640.0] {
        let avail = Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::Definite(800.0),
        };
        run_taffy_layout(&engine, &mut cached_host, root_c, avail, true);
        let warm = cached_host.snapshot_layouts();

        let (cold_eng, mut cold_host, root_cold) = build_mixed_resize_fixture();
        cold_host.clear_all_caches();
        run_taffy_layout(&cold_eng, &mut cold_host, root_cold, avail, true);
        let cold = cold_host.snapshot_layouts();

        assert_eq!(warm, cold, "cached vs cold mismatch at width={width}");
    }
}

fn assert_dim_px(actual: Option<Dimension>, expected: f32) {
    assert!(
        matches!(actual, Some(Dimension::Px(px)) if (px - expected).abs() < 0.01),
        "expected {expected}px, got {actual:?}"
    );
}

#[test]
fn set_viewport_only_dirties_matching_axis_dependent_nodes() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let _ = eng.add_stylesheet(
        StyleSheetOrigin::Author,
        ".vw-box { width: 10vw; } .vh-box { height: 20vh; } .plain { width: 100px; }",
    );
    let root = spawn_cls(&mut eng, "div", "plain");
    let vw_node = spawn_cls(&mut eng, "div", "vw-box");
    let vh_node = spawn_cls(&mut eng, "div", "vh-box");
    let plain_child = spawn_cls(&mut eng, "div", "plain");
    for child in [vw_node, vh_node, plain_child] {
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: root,
            child,
        });
    }
    eng.set_root_element(root);
    drop(eng.restyle());

    assert!(eng.set_viewport(1280.0, 900.0, 1.0));
    let h_report = eng.restyle();
    assert!(h_report.nodes.contains_key(&vh_node));
    assert!(!h_report.nodes.contains_key(&vw_node));
    assert!(!h_report.nodes.contains_key(&plain_child));
    assert_dim_px(eng.layout_style(vh_node).map(|s| s.height), 180.0);

    assert!(eng.set_viewport(1000.0, 900.0, 1.0));
    let w_report = eng.restyle();
    assert!(w_report.nodes.contains_key(&vw_node));
    assert!(!w_report.nodes.contains_key(&vh_node));
    assert!(!w_report.nodes.contains_key(&plain_child));
    assert_dim_px(eng.layout_style(vw_node).map(|s| s.width), 100.0);
}

#[test]
fn set_container_size_skips_restyle_until_container_query_flips() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let _ = eng.add_stylesheet(
        StyleSheetOrigin::Author,
        ".box { container-type: inline-size; } .inner { color: #000000; } \
         @container (min-width: 200px) { .inner { color: #112233; } }",
    );
    let box_node = spawn_cls(&mut eng, "div", "box");
    let inner_node = spawn_cls(&mut eng, "span", "inner");
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: box_node,
        child: inner_node,
    });
    eng.set_root_element(box_node);
    drop(eng.restyle());

    assert!(!eng.set_container_size(box_node, Some(150.0), None));
    assert!(!eng.set_container_size(box_node, Some(190.0), None));
    assert!(eng.set_container_size(box_node, Some(220.0), None));
    let flip_report = eng.restyle();
    assert!(flip_report.nodes.contains_key(&inner_node));
    assert_eq!(
        eng.paint_style(inner_node).map(|p| p.text_color),
        Some(Color {
            r: 0x11,
            g: 0x22,
            b: 0x33,
            a: 255,
        })
    );
    assert!(!eng.set_container_size(box_node, Some(260.0), None));
}
