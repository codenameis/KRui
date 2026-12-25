use ui::View;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebRow {
    pub id: u64,
    pub title: String,
}

#[derive(View)]
pub struct WebCounter {
    count: u32,
    text: String,
    items: Vec<WebRow>,
    outer_clicks: u32,
    inner_clicks: u32,
}

impl WebCounter {
    fn on_add(&mut self) {
        self.count += 1;
        let id = u64::from(self.count);
        self.items.push(WebRow {
            id,
            title: format!("항목 #{id}"),
        });
    }

    fn on_input(&mut self, value: String) {
        self.text = value;
    }

    fn on_outer(&mut self) {
        self.outer_clicks += 1;
    }

    fn on_inner(&mut self) {
        self.inner_clicks += 1;
    }
}
