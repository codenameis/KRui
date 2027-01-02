use crate::tailwind::data_table_row::TwDataTableRow;
use ui::{Emit, Prop, Widget};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRow {
    pub id: u64,
    pub name: String,
    pub role: String,
    pub status: String,
    pub latency: String,
}

#[derive(Widget)]
pub struct TwDataTable {
    rows: Prop<Vec<TableRow>>,
    sort_desc: Prop<bool>,
    sort_toggle: Emit<()>,
    row_action: Emit<u64>,
}

impl TwDataTable {
    fn on_sort(&mut self) {
        self.sort_toggle.emit(());
    }

    fn on_row_inspect(&mut self, id: u64) {
        self.row_action.emit(id);
    }
}
