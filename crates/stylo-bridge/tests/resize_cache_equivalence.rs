#![forbid(unsafe_code)]

use krui_style::ColorScheme;
use krui_stylo_bridge::{
    run_taffy_layout, DeviceConfig, PointerKind, StyleSheetOrigin, StyloDomMutation, StyloNodeId,
    StyloStyleEngine, TaffyLayoutHost,
};
use taffy::{AvailableSpace, Cache, Layout, NodeId, RunMode, Size};

struct ResizeTestNode {
    stylo: StyloNodeId,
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

    fn alloc(&mut self, stylo: StyloNodeId, measured: Size<f32>) -> NodeId {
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
    fn stylo_node_for_layout(&self, node: NodeId) -> Option<StyloNodeId> {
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

fn spawn_cls(eng: &mut StyloStyleEngine, tag: &str, cls: &str) -> StyloNodeId {
    let id = eng.alloc_element(tag);
    if !cls.is_empty() {
        eng.apply_mutation(StyloDomMutation::SetClasses {
            node: id,
            classes: vec![cls.to_owned()],
        });
    }
    id
}

fn build_stylo_nodes() -> (StyloStyleEngine, [StyloNodeId; 11]) {
    let mut eng = StyloStyleEngine::new(DeviceConfig {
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
        eng.apply_mutation(StyloDomMutation::AppendChild {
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

fn build_mixed_resize_fixture() -> (StyloStyleEngine, ResizeTestHost, NodeId) {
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
