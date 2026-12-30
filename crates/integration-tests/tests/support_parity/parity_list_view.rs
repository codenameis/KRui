use super::parity_list_row::ParityListRow;
use ui::View;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowItem {
    pub id: u64,
    pub label: String,
}

#[derive(View)]
pub struct ParityListView {
    pub rows: Vec<RowItem>,
    pub removed_text: String,
    pub blur_text: String,
    pub last_cmd: String,
}

impl ParityListView {
    fn on_seed_1000(&mut self) {
        self.rows = (1..=1000_u64)
            .map(|id| RowItem {
                id,
                label: format!("row-{id}"),
            })
            .collect();
        self.last_cmd = "seed".into();
    }

    fn on_remove(&mut self, id: u64) {
        if !self.removed_text.is_empty() {
            self.removed_text.push(',');
        }
        self.removed_text.push_str(&id.to_string());
        self.rows.retain(|r| r.id != id);
    }

    fn on_blur(&mut self, id: u64) {
        if !self.blur_text.is_empty() {
            self.blur_text.push(',');
        }
        self.blur_text.push_str(&id.to_string());
    }

    fn on_append(&mut self) {
        let next = self.rows.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        self.rows.push(RowItem {
            id: next,
            label: format!("row-{next}"),
        });
        self.last_cmd = "append".into();
    }

    fn on_mutate_stride(&mut self) {
        for (idx, row) in self.rows.iter_mut().enumerate() {
            if idx % 10 == 0 {
                row.label = format!("mut-{}", row.id);
            }
        }
        self.last_cmd = "mutate".into();
    }

    fn on_reverse(&mut self) {
        self.rows.reverse();
        self.last_cmd = "reverse".into();
    }
}
