use ui::{Async, Job, Prop, Use, View};

pub trait PreviewSvc: Send + Sync {
    fn load_preview(&self, target_id: u64) -> Async<String>;
}

#[derive(View)]
pub struct PreviewView {
    svc: Use<dyn PreviewSvc>,
    target_id: Prop<u64>,
    loader: Job<Self>,
    preview_text: String,
}

impl PreviewView {
    fn on_load(&mut self) {
        self.loader
            .run(self.svc.load_preview(*self.target_id), Self::on_loaded);
    }

    fn on_loaded(&mut self, text: String) {
        self.preview_text = text;
    }
}
