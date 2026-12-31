use ui::{Async, Emit, Job, Use, View};

pub trait LeafSvc: Send + Sync {
    fn compute_leaf(&self) -> Async<String>;
}

#[derive(View)]
pub struct LeafView {
    svc: Use<dyn LeafSvc>,
    task: Job<Self>,
    done: Emit<String>,
}

impl LeafView {
    fn on_trigger(&mut self) {
        self.task.run(self.svc.compute_leaf(), Self::on_done);
    }

    fn on_done(&mut self, value: String) {
        self.done.emit(value);
    }
}
