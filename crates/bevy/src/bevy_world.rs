//! Direct Bevy `0.15` `bevy_ecs` + `bevy_app` bindings enabled by feature `bevy-ecs`.

use crate::ecs_sync::{
    EcsSyncBridge, EntityHandle, EntityNodeSnapshot, InspectorPatch, ReactiveEcsInspector,
    TransformSnapshot,
};
use bevy_app::{App, Plugin, Update};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::system::Resource;
use bevy_ecs::world::World;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Maximum queued UI -> ECS patches retained per frame before backpressure rejects new entries.
pub const MAX_PENDING_BEVY_PATCHES: usize = 4_096;

/// Bevy ECS component exposing an entity's hierarchy metadata and transform to KRui inspectors.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct KruiInspectable {
    /// Human-readable entity name in editor trees.
    pub name: String,
    /// Optional parent entity handle.
    pub parent_id: Option<EntityHandle>,
    /// Visibility flag.
    pub visible: bool,
    /// Local TRS transform.
    pub transform: TransformSnapshot,
}

impl Default for KruiInspectable {
    fn default() -> Self {
        Self {
            name: "Entity".to_string(),
            parent_id: None,
            visible: true,
            transform: TransformSnapshot::default(),
        }
    }
}

/// [`EcsSyncBridge`] adapter wrapping a mutable borrow of Bevy's [`World`].
pub struct BevyWorldAdapter<'w>(pub &'w mut World);

impl EcsSyncBridge for BevyWorldAdapter<'_> {
    fn snapshot_entities(&self) -> Vec<EntityNodeSnapshot> {
        let mut out = Vec::new();
        for arch in self.0.archetypes().iter() {
            for arch_ent in arch.entities() {
                let e = arch_ent.id();
                if let Some(item) = self.0.get::<KruiInspectable>(e) {
                    out.push(EntityNodeSnapshot {
                        id: EntityHandle(e.to_bits()),
                        parent: item.parent_id,
                        name: item.name.clone(),
                        visible: item.visible,
                        transform: item.transform,
                    });
                }
            }
        }
        out.sort_by_key(|snap| snap.id.0);
        out
    }

    fn apply_patch(&mut self, entity: EntityHandle, patch: InspectorPatch) -> bool {
        let Ok(ent) = Entity::try_from_bits(entity.0) else {
            return false;
        };
        if self.0.get::<KruiInspectable>(ent).is_none() {
            return false;
        }
        if let InspectorPatch::SetTransform(transform) = patch {
            if !transform.is_finite() {
                return false;
            }
        }
        if let InspectorPatch::Reparent(Some(parent)) = patch {
            if !self.validate_reparent_target(entity, parent) {
                return false;
            }
        }
        let Some(mut comp) = self.0.get_mut::<KruiInspectable>(ent) else {
            return false;
        };
        match patch {
            InspectorPatch::SetName(name) => comp.name = name,
            InspectorPatch::SetVisible(visible) => comp.visible = visible,
            InspectorPatch::SetTransform(transform) => comp.transform = transform,
            InspectorPatch::Reparent(parent) => comp.parent_id = parent,
        }
        true
    }
}

impl BevyWorldAdapter<'_> {
    fn validate_reparent_target(&self, entity: EntityHandle, parent: EntityHandle) -> bool {
        if parent == entity {
            return false;
        }
        let max_steps = self.0.entities().len() as usize + 1;
        let mut cursor = Some(parent);
        for _ in 0..max_steps {
            let Some(cur) = cursor else {
                return true;
            };
            if cur == entity {
                return false;
            }
            let Ok(cur_ent) = Entity::try_from_bits(cur.0) else {
                return false;
            };
            let Some(cur_comp) = self.0.get::<KruiInspectable>(cur_ent) else {
                return false;
            };
            cursor = cur_comp.parent_id;
        }
        false
    }
}

/// Bevy `Resource` synchronized once per `Update` tick with external KRui UI inspector threads.
#[derive(Resource, Default, Clone)]
pub struct KruiBevyHudResource {
    /// Pending UI -> ECS patches pushed from KRui controls.
    pending_patches: Arc<Mutex<Vec<(EntityHandle, InspectorPatch)>>>,
    /// Latest ECS entity snapshots readable by KRui editors.
    latest_snapshots: Arc<Mutex<Vec<EntityNodeSnapshot>>>,
    failed_patches: Arc<AtomicU64>,
}

impl KruiBevyHudResource {
    /// Attempts to queue a mutation into Bevy's next `Update` sync step, returning `false`
    /// when the queue is at [`MAX_PENDING_BEVY_PATCHES`] or the mutex is unavailable.
    pub fn try_queue_patch(&self, entity: EntityHandle, patch: InspectorPatch) -> bool {
        let Ok(mut guard) = self.pending_patches.lock() else {
            self.failed_patches.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        if guard.len() >= MAX_PENDING_BEVY_PATCHES {
            self.failed_patches.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        guard.push((entity, patch));
        true
    }

    /// Queues a mutation from UI controls into Bevy's next `Update` sync step.
    pub fn queue_patch(&self, entity: EntityHandle, patch: InspectorPatch) {
        let _ = self.try_queue_patch(entity, patch);
    }

    /// Returns the current number of queued UI -> ECS patches waiting for the next `Update` tick.
    #[must_use]
    pub fn pending_patch_count(&self) -> usize {
        self.pending_patches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Returns the cumulative count of rejected or failed UI -> ECS patches.
    #[must_use]
    pub fn failed_patch_count(&self) -> u64 {
        self.failed_patches.load(Ordering::Relaxed)
    }

    /// Attempts to read the latest mirrored ECS snapshots, returning `Err` if the mutex was poisoned.
    pub fn try_snapshots(&self) -> Result<Vec<EntityNodeSnapshot>, &'static str> {
        self.latest_snapshots
            .lock()
            .map(|g| g.clone())
            .map_err(|_| "Bevy HUD snapshot mutex poisoned")
    }

    /// Reads the latest mirrored ECS snapshots, recovering inner data if the mutex was poisoned.
    pub fn snapshots(&self) -> Vec<EntityNodeSnapshot> {
        self.latest_snapshots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Flushes into a [`ReactiveEcsInspector`] if running on the UI reactive thread.
    pub fn copy_into_inspector(&self, inspector: &ReactiveEcsInspector) {
        let Ok(fresh) = self.try_snapshots() else {
            return;
        };
        if inspector.entities.get_untracked() != fresh {
            krui_signals::batch(|| {
                inspector.entities.set(fresh);
                inspector
                    .revision
                    .set(inspector.revision.get_untracked().wrapping_add(1));
            });
        }
    }
}

/// Bevy [`Plugin`] adding [`KruiBevyHudResource`] and an `Update` ECS snapshot/patch sync system.
#[derive(Default)]
pub struct KruiBevyPlugin;

impl Plugin for KruiBevyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<KruiBevyHudResource>()
            .add_systems(Update, sync_krui_inspectable_world);
    }
}

fn sync_krui_inspectable_world(world: &mut World) {
    let Some(hud) = world.get_resource::<KruiBevyHudResource>().cloned() else {
        return;
    };
    let drained = match hud.pending_patches.lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(poisoned) => {
            hud.failed_patches.fetch_add(1, Ordering::Relaxed);
            let mut queue = poisoned.into_inner();
            let items = std::mem::take(&mut *queue);
            drop(queue);
            hud.pending_patches.clear_poison();
            items
        }
    };
    let mut adapter = BevyWorldAdapter(world);
    let mut failed = 0_u64;
    for (entity, patch) in drained {
        if !adapter.apply_patch(entity, patch) {
            failed = failed.saturating_add(1);
        }
    }
    if failed > 0 {
        hud.failed_patches.fetch_add(failed, Ordering::Relaxed);
    }
    let snaps = adapter.snapshot_entities();
    let mut dst = hud
        .latest_snapshots
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *dst = snaps;
    drop(dst);
    hud.latest_snapshots.clear_poison();
}

/// Exposes direct single-call sync between a Bevy [`World`] and [`ReactiveEcsInspector`].
pub fn sync_world_and_inspector(world: &mut World, inspector: &mut ReactiveEcsInspector) -> usize {
    let mut adapter = BevyWorldAdapter(world);
    let applied = inspector.flush_to_ecs(&mut adapter);
    let _ = inspector.pull_from_ecs(&adapter);
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::ResMut;

    #[test]
    fn hud_resource_implements_res_mut_system_param() {
        fn enqueue_visibility_patch(hud: ResMut<'_, KruiBevyHudResource>) {
            hud.queue_patch(EntityHandle(7), InspectorPatch::SetVisible(false));
        }

        let mut app = App::new();
        app.init_resource::<KruiBevyHudResource>()
            .add_systems(Update, enqueue_visibility_patch);
        app.update();

        let hud = app.world().resource::<KruiBevyHudResource>();
        let patches = hud.pending_patches.lock().expect("pending_patches lock");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].0, EntityHandle(7));
        assert_eq!(patches[0].1, InspectorPatch::SetVisible(false));
    }

    #[test]
    fn queue_patch_enforces_cap_and_counts_failed_patches() {
        let mut app = App::new();
        app.add_plugins(KruiBevyPlugin);
        let hud = app.world().resource::<KruiBevyHudResource>().clone();
        for i in 0..MAX_PENDING_BEVY_PATCHES {
            assert!(hud.try_queue_patch(EntityHandle(i as u64), InspectorPatch::SetVisible(false)));
        }
        assert!(!hud.try_queue_patch(EntityHandle(999_999), InspectorPatch::SetVisible(true)));
        assert_eq!(hud.failed_patch_count(), 1);
        app.update();
        assert!(
            hud.failed_patch_count() > 1,
            "invalid entity handles must increment failed_patch_count"
        );
        assert_eq!(hud.pending_patch_count(), 0);
    }

    #[test]
    fn poisoned_snapshot_lock_reports_err_and_preserves_inspector_entities() {
        let hud = KruiBevyHudResource::default();
        let seed = vec![EntityNodeSnapshot {
            id: EntityHandle(42),
            name: "Player".into(),
            parent: None,
            visible: true,
            transform: TransformSnapshot::default(),
        }];
        let inspector = ReactiveEcsInspector::new();
        inspector.entities.set(seed.clone());
        let snaps_arc = Arc::clone(&hud.latest_snapshots);
        assert!(
            std::thread::spawn(move || {
                let _guard = snaps_arc.lock().expect("lock before panic");
                panic!("intentional poison for regression test");
            })
            .join()
            .is_err()
        );
        assert!(hud.try_snapshots().is_err());
        hud.copy_into_inspector(&inspector);
        assert_eq!(
            inspector.entities.get_untracked(),
            seed,
            "copy_into_inspector must not wipe live inspector entities on poisoned mutex"
        );
    }

    #[test]
    fn bevy_adapter_rejects_nan_transform_and_parent_cycles_and_inspector_caps_patches() {
        let mut world = World::new();
        let a = world.spawn(KruiInspectable::default()).id();
        let b = world
            .spawn(KruiInspectable {
                parent_id: Some(EntityHandle(a.to_bits())),
                ..Default::default()
            })
            .id();
        let mut adapter = BevyWorldAdapter(&mut world);
        let ha = EntityHandle(a.to_bits());
        let hb = EntityHandle(b.to_bits());
        assert!(!adapter.apply_patch(
            ha,
            InspectorPatch::SetTransform(TransformSnapshot {
                translation: [f32::NAN, 0.0, 0.0],
                ..Default::default()
            })
        ));
        assert!(!adapter.apply_patch(ha, InspectorPatch::Reparent(Some(ha))));
        assert!(!adapter.apply_patch(ha, InspectorPatch::Reparent(Some(hb))));
        assert!(adapter.apply_patch(hb, InspectorPatch::Reparent(None)));

        let mut inspector = ReactiveEcsInspector::new();
        for i in 0..crate::ecs_sync::MAX_INSPECTOR_PENDING_PATCHES {
            assert!(
                inspector.try_queue_patch(EntityHandle(i as u64), InspectorPatch::SetVisible(true))
            );
        }
        assert!(!inspector.try_queue_patch(ha, InspectorPatch::SetVisible(false)));
    }
}
