use ui::{Emit, Prop, Widget};

#[derive(Widget)]
pub struct TwPagination {
    #[ui(two_way = "select_page")]
    page: Prop<u8>,
    summary: Prop<String>,
    select_page: Emit<u8>,
}

impl TwPagination {
    fn prev(&mut self) {
        if *self.page > 1 {
            self.select_page.emit(*self.page - 1);
        }
    }

    fn next(&mut self) {
        if *self.page < 4 {
            self.select_page.emit(*self.page + 1);
        }
    }

    fn p1(&mut self) {
        self.select_page.emit(1);
    }

    fn p2(&mut self) {
        self.select_page.emit(2);
    }

    fn p3(&mut self) {
        self.select_page.emit(3);
    }

    fn p4(&mut self) {
        self.select_page.emit(4);
    }
}
