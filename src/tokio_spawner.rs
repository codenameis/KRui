//! Tokio-backed [`TaskSpawner`] adapter for non-`wasm32` hosts.

use krui_ui_types::{AbortToken, TaskSpawner};
use std::sync::Arc;

/// Host [`TaskSpawner`] backed by a Tokio runtime handle and an optional UI wake callback.
#[derive(Clone)]
pub struct TokioTaskSpawner {
    handle: tokio::runtime::Handle,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl TokioTaskSpawner {
    /// Creates a spawner bound to an existing Tokio runtime `handle`.
    #[must_use]
    pub fn new(handle: tokio::runtime::Handle) -> Self {
        Self { handle, wake: None }
    }

    /// Creates a spawner reusing KRui's shared Tokio runtime handle.
    pub fn try_default() -> Result<Self, String> {
        krui_signals::try_tokio_handle()
            .map(Self::new)
            .map_err(|err| format!("failed to initialize shared tokio runtime: {err}"))
    }

    /// Attaches a host callback invoked by [`TaskSpawner::wake_ui`].
    #[must_use]
    pub fn with_wake(mut self, wake: impl Fn() + Send + Sync + 'static) -> Self {
        self.wake = Some(Arc::new(wake));
        self
    }
}

impl TaskSpawner for TokioTaskSpawner {
    fn spawn(&self, task: Box<dyn FnOnce() + Send>) {
        drop(self.handle.spawn(async move {
            task();
        }));
    }

    fn spawn_blocking(&self, task: Box<dyn FnOnce() + Send>) -> Result<AbortToken, String> {
        let join_handle = self.handle.spawn_blocking(task);
        let abort_handle = join_handle.abort_handle();
        Ok(AbortToken::new(move || {
            abort_handle.abort();
        }))
    }

    fn wake_ui(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}

#[cfg(all(test, feature = "desktop", not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use krui_assets::FsAssetLoader;
    use krui_core::ViewTree;
    use krui_scene::DrawPrimitive;
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn tokio_spawner_and_fs_loader_load_real_svg_and_png_async() {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nonce = RandomState::new().hash_one(SEQ.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(format!(
            "krui_tokio_assets_{}_{}",
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let _cleanup = TempDirGuard(dir.clone());

        let svg_path = dir.join("badge.svg");
        std::fs::write(
            &svg_path,
            br##"<svg width="24" height="24"><rect width="24" height="24" fill="#ff0000"/></svg>"##,
        )
        .expect("write svg fixture");

        let png_path = dir.join("swatch.png");
        let mut img = image::RgbaImage::new(2, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        img.put_pixel(0, 1, image::Rgba([0, 0, 255, 255]));
        img.put_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .expect("encode png fixture");
        std::fs::write(&png_path, png_bytes).expect("write png fixture");

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = Arc::clone(&wakes);
        let (wake_tx, wake_rx) = mpsc::sync_channel(8);
        let spawner = TokioTaskSpawner::try_default()
            .expect("init shared tokio runtime")
            .with_wake(move || {
                wakes_cb.fetch_add(1, Ordering::Relaxed);
                let _sent = wake_tx.try_send(());
            });

        krui_signals::ReactiveSession::new().enter(|| {
            let mut tree = ViewTree::new();
            tree.add_author_stylesheet("img, svg { display: block; width: 24px; height: 24px; }");
            tree.set_asset_loader(Arc::new(FsAssetLoader::new()));
            tree.set_task_spawner(Arc::new(spawner));

            let root = tree.create_html_element(None, "div");
            let img_node = tree.create_html_element(Some(root), "img");
            let svg_node = tree.create_html_element(Some(root), "svg");
            tree.load_node_image_src_async(img_node, &png_path.to_string_lossy());
            tree.set_node_svg_src(svg_node, &svg_path.to_string_lossy());

            let deadline = Instant::now() + Duration::from_secs(5);
            let mut saw_image = false;
            let mut saw_svg_batch = false;
            while !(saw_image && saw_svg_batch) {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                if wake_rx.recv_timeout(remaining).is_err() {
                    break;
                }
                let _ = krui_signals::poll_async_tasks();
                let (scene, _) = tree.build_paint_scene(200, 200);
                saw_image = scene.primitives.iter().any(|p| {
                    matches!(
                        p,
                        DrawPrimitive::Image { rect, .. } if rect.width > 0.0 && rect.height > 0.0
                    )
                });
                saw_svg_batch = scene.primitives.iter().any(|p| {
                    matches!(
                        p,
                        DrawPrimitive::CanvasBatch { commands, .. } if !commands.is_empty()
                    )
                });
            }

            assert_eq!(tree.node_media_error(img_node), None);
            assert_eq!(tree.node_media_error(svg_node), None);
            assert!(saw_image, "expected decoded <img> DrawPrimitive::Image");
            assert!(
                saw_svg_batch,
                "expected parsed <svg> DrawPrimitive::CanvasBatch"
            );
            assert!(
                wakes.load(Ordering::Relaxed) >= 2,
                "expected wake_ui for both async asset loads"
            );
        });
    }
}
