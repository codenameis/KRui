//! Integration tests for `krui-bevy` viewport control and opt-in real `bevy_ecs` plugin sync.

#![cfg(test)]
#![forbid(unsafe_code)]

#[cfg(feature = "viewport")]
#[test]
fn bevy_viewport_control_syncs_viewport_and_ecs_inspector() {
    use krui_bevy::{
        BevyViewportConfig, BevyViewportControl, EcsSyncBridge, EntityHandle, EntityNodeSnapshot,
        InspectorPatch, TransformSnapshot,
    };
    use krui_core::{CoreApp, ViewTree};
    use krui_renderer::GpuContext;
    use krui_style::{Color, CompiledStyle, Dimension, LayoutStyle, PaintStyle};
    use krui_ui_types::{ExternalTextureId, Timestamp};
    use std::collections::HashMap;

    struct MockEcsWorld {
        entities: HashMap<EntityHandle, EntityNodeSnapshot>,
    }

    impl EcsSyncBridge for MockEcsWorld {
        fn snapshot_entities(&self) -> Vec<EntityNodeSnapshot> {
            let mut out: Vec<_> = self.entities.values().cloned().collect();
            out.sort_by_key(|e| e.id.0);
            out
        }

        fn apply_patch(&mut self, entity: EntityHandle, patch: InspectorPatch) -> bool {
            let Some(node) = self.entities.get_mut(&entity) else {
                return false;
            };
            match patch {
                InspectorPatch::SetName(n) => node.name = n,
                InspectorPatch::SetVisible(v) => node.visible = v,
                InspectorPatch::SetTransform(t) => node.transform = t,
                InspectorPatch::Reparent(p) => node.parent = p,
            }
            true
        }
    }

    let gpu = GpuContext::try_new().expect("wgpu adapter required");
    let mut control = BevyViewportControl::new(
        gpu,
        BevyViewportConfig {
            texture_id: ExternalTextureId(200),
            width: 64,
            height: 64,
            ..BevyViewportConfig::default()
        },
    );
    let mut tree = ViewTree::new();
    let vp_node = tree.create_compiled_node(
        None,
        "div",
        krui_core::ElementAttrs::default(),
        CompiledStyle {
            layout: LayoutStyle {
                width: Dimension::Px(160.0),
                height: Dimension::Px(120.0),
                ..LayoutStyle::default()
            },
            paint: PaintStyle {
                background_color: Color::TRANSPARENT,
                ..PaintStyle::default()
            },
            ..CompiledStyle::default()
        },
        krui_core::ElementRoleFlags::NONE,
    );
    drop(tree.build_paint_scene(160, 120));
    let mut app = CoreApp::from_tree(tree);

    let ent = EntityHandle(42);
    let mut world = MockEcsWorld {
        entities: HashMap::from([(
            ent,
            EntityNodeSnapshot {
                id: ent,
                parent: None,
                name: "Camera3D".into(),
                visible: true,
                transform: TransformSnapshot::default(),
            },
        )]),
    };

    let (_, pulled_first) = control.sync_frame(
        &mut app,
        vp_node,
        1.0,
        Timestamp::from_millis(10),
        &mut world,
    );
    assert!(pulled_first);
    assert_eq!(control.viewport().size(), (160, 120));
    control.inspector().select(Some(ent));
    assert_eq!(
        control.inspector().selected_snapshot().unwrap().name,
        "Camera3D"
    );

    control
        .inspector_mut()
        .queue_patch(ent, InspectorPatch::SetName("MainCamera".into()));
    let (applied, pulled_after) = control.sync_frame(
        &mut app,
        vp_node,
        1.0,
        Timestamp::from_millis(200),
        &mut world,
    );
    assert_eq!(applied, 1);
    assert!(pulled_after);
    assert_eq!(world.entities[&ent].name, "MainCamera");
}

#[cfg(feature = "bevy-ecs")]
#[test]
fn real_bevy_ecs_world_plugin_syncs_entities_bidirectionally() {
    use krui_bevy::{
        EntityHandle, InspectorPatch, KruiBevyHudResource, KruiBevyPlugin, KruiInspectable,
        ReactiveEcsInspector, TransformSnapshot, bevy_world::sync_world_and_inspector,
    };

    let mut app = bevy_app::App::new();
    app.add_plugins(KruiBevyPlugin);
    let cube = app
        .world_mut()
        .spawn(KruiInspectable {
            name: "HeroCube".into(),
            ..Default::default()
        })
        .id();
    app.update();

    let hud_res = app.world().resource::<KruiBevyHudResource>().clone();
    assert_eq!(hud_res.snapshots().len(), 1);
    assert_eq!(hud_res.snapshots()[0].name, "HeroCube");

    let handle = EntityHandle(cube.to_bits());
    hud_res.queue_patch(
        handle,
        InspectorPatch::SetTransform(TransformSnapshot {
            translation: [3.0, 4.0, 5.0],
            ..Default::default()
        }),
    );
    app.update();

    let comp = app.world().get::<KruiInspectable>(cube).unwrap();
    assert_eq!(comp.transform.translation, [3.0, 4.0, 5.0]);

    let mut inspector = ReactiveEcsInspector::new();
    let _ = sync_world_and_inspector(app.world_mut(), &mut inspector);
    assert_eq!(
        inspector.entities.get_untracked()[0].transform.translation,
        [3.0, 4.0, 5.0]
    );
}
