use ui::View;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NestedRow {
    pub id: u64,
    pub label: String,
}

#[derive(View)]
pub struct NestedBranch {
    show_box: bool,
    rows: Vec<NestedRow>,
}

impl NestedBranch {
    fn on_toggle(&mut self) {
        self.show_box = !self.show_box;
    }

    fn on_seed(&mut self) {
        self.rows = vec![
            NestedRow {
                id: 1,
                label: "첫째".to_string(),
            },
            NestedRow {
                id: 2,
                label: "둘째".to_string(),
            },
        ];
    }

    fn on_reverse(&mut self) {
        self.rows.reverse();
    }
}
