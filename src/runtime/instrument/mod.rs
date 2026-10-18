//! Instrument state shared by market updates and account/order transitions.

mod market;
mod orders;

use super::Ledger;
use crate::domain::{
    Action, Book, Config, Decision, Instrument, Inventory, Level, Memory, Order, Pricing, Signals,
    Status, evaluate, invalid,
};

#[derive(Clone, Copy, Default)]
struct Pending {
    intent: i64,
    hold: i64,
    action: Action,
    prior: Status,
    replacement_price: i64,
    replacement_quantity: i64,
}

pub struct Runtime {
    pub instrument: Instrument,
    pub config: Config,
    pub book: Book,
    pub signals: Signals,
    pub memory: Memory,
    pub pricing: Pricing,
    pub inventory: Inventory,
    pub orders: [Order; 2],
    pub estimated: bool,
    pub stages: bool,
    pub signal_ticks: i64,
    pub quote_ticks: i64,
    base: usize,
    quote: usize,
    precision_initialized: bool,
    estimated_bids: Vec<Level>,
    estimated_asks: Vec<Level>,
    observed: [Level; 2],
    pending_last: i64,
    prior: [Level; 2],
    last_event: i64,
    diff_open: bool,
    adverse: f64,
    pending: [Pending; 2],
}

impl Runtime {
    pub fn new(
        i: Instrument,
        c: Config,
        a: &Ledger,
        target: i64,
        max_long: i64,
        max_short: i64,
        estimated: bool,
    ) -> Self {
        c.validate().expect("invalid config");
        i.validate().expect("invalid instrument");
        let base = a.asset(&i.base).expect("missing base asset");
        let quote = a.asset(&i.quote).expect("missing quote asset");
        let levels = if estimated { c.book_levels.max(32) } else { 0 };
        Self {
            instrument: i,
            config: c,
            book: Book::new(5000),
            signals: Signals::default(),
            memory: Memory::new(&c),
            pricing: Pricing::default(),
            inventory: Inventory {
                target,
                max_long,
                max_short,
                ..Inventory::default()
            },
            orders: [Order::default(); 2],
            estimated,
            stages: false,
            signal_ticks: 0,
            quote_ticks: 0,
            base,
            quote,
            precision_initialized: false,
            estimated_bids: vec![Level::default(); levels],
            estimated_asks: vec![Level::default(); levels],
            observed: [Level::default(); 2],
            pending_last: 0,
            prior: [Level::default(); 2],
            last_event: 0,
            diff_open: false,
            adverse: 0.0,
            pending: [Pending::default(); 2],
        }
    }

    pub fn ready(&self, a: &Ledger) -> bool {
        a.ready && self.book.synchronized && self.memory.warm && !self.memory.faulted
    }

    pub fn evaluate(&mut self, a: &Ledger) -> Decision {
        if !self.ready(a) {
            return invalid(&self.orders);
        }
        evaluate(
            &self.instrument,
            &self.config,
            &self.book,
            &self.signals,
            &self.inventory,
            &self.orders,
            &mut self.pricing,
            self.adverse,
            a.fee,
            a.free(self.base),
            a.free(self.quote),
        )
    }

    pub fn invalidate(&mut self) {
        self.diff_open = false;
        self.book.invalidate();
    }

    fn recalculate(&mut self) {
        self.inventory.reserved_buy = self.orders[0].remaining();
        self.inventory.reserved_sell = self.orders[1].remaining();
    }
}
