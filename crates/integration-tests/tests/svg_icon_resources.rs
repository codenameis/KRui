#![forbid(unsafe_code)]

use krui::{krui, AssetLoader, CanvasCommand, DrawPrimitive, HttpAssetLoader, Signal, ViewTree};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn spawn_single_svg_http_server(payload: &'static [u8]) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test http server");
    let addr = listener.local_addr().expect("local addr");
    let url = format!("http://{addr}/remote_icon.svg");
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(payload);
            let _ = stream.flush();
        }
    });
    (url, handle)
}

fn collect_svg_batches(tree: &mut ViewTree) -> Vec<Vec<CanvasCommand>> {
    let (scene, _) = tree.build_paint_scene(200, 200);
    scene
        .primitives
        .into_iter()
        .filter_map(|p| match p {
            DrawPrimitive::CanvasBatch { commands, .. } if !commands.is_empty() => {
                Some(commands.to_vec())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn svg_src_loads_data_uri_and_http_asset_with_disk_cache() {
    const SVG_PAYLOAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/></svg>"##;
    let (url, srv_handle) = spawn_single_svg_http_server(SVG_PAYLOAD);
    let cache_dir = std::env::temp_dir().join(format!("krui_svg_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache_dir);
    let loader = Arc::new(HttpAssetLoader::with_disk_cache(Some(cache_dir)));

    let mut tree = ViewTree::new();
    tree.set_asset_loader(Arc::clone(&loader) as Arc<dyn AssetLoader>);
    let dyn_sig = Signal::new(
        "data:image/svg+xml;utf8,%3Csvg%20viewBox%3D%220%200%2024%2024%22%3E%3Crect%20x%3D%222%22%20y%3D%222%22%20width%3D%2220%22%20height%3D%2220%22/%3E%3C/svg%3E".to_string(),
    );
    let frag = krui! { r#"
        <div>
            <svg id="local-icon" width="24" height="24" src="../../apps/showcase/views/icons/svg/home.svg" />
            <svg id="dyn-icon" width="24" height="24" src={dyn_sig} />
        </div>
    "# };
    tree.mount(frag);

    let initial = collect_svg_batches(&mut tree);
    assert_eq!(initial.len(), 2, "local SVG + data: URI mount on Frame 1");
    assert!(initial[1]
        .iter()
        .any(|c| matches!(c, CanvasCommand::FillRect { .. })));

    struct ChannelWaker(std::sync::mpsc::SyncSender<()>);
    impl krui::UiWaker for ChannelWaker {
        fn wake(&self) {
            let _ = self.0.try_send(());
        }
    }

    let (wake_tx, wake_rx) = std::sync::mpsc::sync_channel::<()>(16);
    krui::set_ui_waker(Some(Arc::new(ChannelWaker(wake_tx))));
    dyn_sig.set(url.clone());
    let mut fetched = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let _ = krui::poll_async_tasks();
        if collect_svg_batches(&mut tree).get(1).is_some_and(|cmds| {
            cmds.iter()
                .any(|c| matches!(c, CanvasCommand::StrokePath { .. }))
        }) {
            fetched = true;
            break;
        }
        let _ = wake_rx.recv_timeout(Duration::from_millis(50));
    }
    krui::set_ui_waker(None);
    let _ = srv_handle.join();
    assert!(
        fetched,
        "expected StrokePath fetched from local HTTP server"
    );
    assert_eq!(loader.cached_bytes(&url).as_deref(), Some(SVG_PAYLOAD));
}
