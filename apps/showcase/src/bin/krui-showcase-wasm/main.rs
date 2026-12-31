//! WebAssembly (`web-dom`) entrypoint mounting the `.htmlx` `MainPage` showcase onto `#krui-root`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

use krui_showcase::ShowcaseApp;
use krui_showcase::ui::pages::main_page::MainPage;

fn main() -> Result<(), &'static str> {
    #[cfg(target_arch = "wasm32")]
    {
        krui::launch_with_title::<MainPage, _>("KRui Showcase", ShowcaseApp::new());
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        drop((std::marker::PhantomData::<MainPage>, ShowcaseApp::new()));
        Err("krui-showcase-wasm must be compiled for wasm32-unknown-unknown")
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use krui::web::{MockDomBackend, WebDomTree, WebDomTreeBridge};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;
    use std::sync::Arc;
    use ui::{ManualAsyncBridge, RuntimeHandle, UiTurnDriver};

    #[test]
    fn wasm_showcase_binary_mounts_and_unmounts_cleanly_on_web_dom() {
        let app = ShowcaseApp::new();
        let bridge = Arc::new(ManualAsyncBridge::new());
        let runtime = RuntimeHandle::new(bridge);
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let mut driver = UiTurnDriver::<MainPage, ShowcaseApp>::new(runtime);
        let mut dom_bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut dom_bridge, &app);

        let root_count = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend")
                .roots()
                .len()
        });
        assert!(root_count > 0, "expected MainPage root in WebDomTree");
        let mounted_slots = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend")
                .managed_stylesheets()
                .keys()
                .copied()
                .collect::<Vec<_>>()
        });
        assert_eq!(
            mounted_slots,
            vec![krui::controls::SLOT_COMMON_THEME],
            "initial mount must activate only the common theme slot"
        );

        let mut dom_bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.unmount_with_bridge(&mut dom_bridge);
        let (listeners_after, managed_after) = tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            (
                mock.active_listener_count(),
                mock.managed_stylesheets().len(),
            )
        });
        assert_eq!(listeners_after, 0, "unmount must detach all web listeners");
        assert_eq!(
            managed_after, 0,
            "unmount must remove all managed theme stylesheets"
        );
    }
}
