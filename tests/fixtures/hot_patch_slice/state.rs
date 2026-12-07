use krui::{state_holder, AsyncCommand, AsyncQuery, AsyncWatch, KruiValue, ReadSignal, Signal};
use std::sync::Arc;

#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
pub enum OrderStatus {
    Pending,
    Paid,
}

#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
pub struct OrderRow {
    pub id: u64,
    pub label: String,
    pub status: OrderStatus,
}

pub trait DummyOrderService: Send + Sync + 'static {
    fn seed_rows(&self) -> Vec<OrderRow>;
    fn approve_on_server(&self, id: u64, next: bool);
}

#[state_holder]
pub struct SliceState {
    pub orders: AsyncQuery<Vec<OrderRow>, String>,
    pub submit: AsyncCommand<u64, String>,
    pub feed: AsyncWatch<i32>,
    pub selected_id: Signal<u64>,
    pub last_flag: Signal<bool>,
    pub banner: ReadSignal<String>,
    service: Arc<dyn DummyOrderService>,
}

impl SliceState {
    pub fn new(service: Arc<dyn DummyOrderService>) -> Self {
        let initial_rows = service.seed_rows();
        let banner_sig = Signal::new("Ready Banner".to_string());
        Self {
            orders: AsyncQuery::with_initial(initial_rows),
            submit: AsyncCommand::drop_while_pending(),
            feed: AsyncWatch::constant(55),
            selected_id: Signal::new(0),
            last_flag: Signal::new(false),
            banner: banner_sig.read_only(),
            service,
        }
    }

    pub fn action_a(&self) {
        self.selected_id.set(100);
    }

    pub fn action_b(&self, id: u64, next: bool) {
        self.selected_id.set(id);
        self.last_flag.set(next);
        self.service.approve_on_server(id, next);
    }

    pub fn load(&self) {
        let rows = self.service.seed_rows();
        let orders = self.orders;
        orders.fetch(async move { Ok::<_, String>(rows) });
        self.selected_id.set(1);
    }

    pub fn select(&self, id: u64) {
        self.selected_id.set(id);
    }

    pub fn set_flag(&self, next: bool) {
        self.last_flag.set(next);
    }

    pub fn on_user_approve(&self, id: u64, next: bool) {
        self.selected_id.set(id);
        self.last_flag.set(next);
        self.service.approve_on_server(id, next);
    }
}
