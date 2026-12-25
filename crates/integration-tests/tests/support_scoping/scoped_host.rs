use crate::support_scoping::scoped_chip::ScopedChip;
use ui::{Async, Job, Use, View};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScopedRow {
    pub id: u64,
    pub label: String,
}

pub trait CancelProbeService: Send + Sync {
    fn run_probe(&self) -> Async<Result<String, String>>;
}

#[derive(View)]
pub struct ScopedHost {
    probe: Use<dyn CancelProbeService>,
    task: Job<Self>,
    rows: Vec<ScopedRow>,
    chip_label: String,
    extra_class: String,
    done_text: String,
}

impl ScopedHost {
    fn on_populate(&mut self) {
        self.rows = (1..=5)
            .map(|id| ScopedRow {
                id,
                label: format!("row-{id}"),
            })
            .collect();
    }

    fn on_clear(&mut self) {
        self.rows.clear();
    }

    fn on_update_child(&mut self) {
        self.chip_label = "변경".into();
        self.extra_class = "ext-b".into();
    }

    fn on_start_probe(&mut self) {
        self.task.run(self.probe.run_probe(), Self::on_probe_done);
    }

    fn on_probe_done(&mut self, res: Result<String, String>) {
        self.done_text = res.unwrap_or_else(|e| e);
    }
}
