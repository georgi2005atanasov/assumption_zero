//! Precision initialization, depth synchronization, and market-event evaluation.

use super::Runtime;
use crate::{
    domain::{Decision, Level, invalid, power10},
    metrics::ticks,
    runtime::Ledger,
};
use rust_decimal::Decimal;

impl Runtime {
    pub fn load(&mut self, bids: &[Level], asks: &[Level], id: i64) -> bool {
        self.memory.reset();
        self.last_event = 0;
        self.book.load(bids, asks, id)
            && self.book.bids.len() >= self.config.book_levels
            && self.book.asks.len() >= self.config.book_levels
    }

    pub fn set_precision(&mut self, p: i8, q: i8, a: &mut Ledger) -> anyhow::Result<()> {
        if !self.estimated || self.precision_initialized {
            return Ok(());
        }
        self.instrument.tick = power10(p)?;
        self.instrument.step = power10(q)?;
        self.instrument.min_qty = self.instrument.step;
        self.instrument.validate()?;
        self.inventory.target = self.instrument.quantity_units(Decimal::from(100));
        self.inventory.max_long = self
            .inventory
            .target
            .checked_add(self.config.base_quantity * 10)
            .expect("inventory overflow");
        self.inventory.max_short = 0;
        self.balance_changed(a, None);
        self.precision_initialized = true;
        Ok(())
    }

    pub fn seed(&mut self, bid: Level, ask: Level, id: i64) -> bool {
        if !self.estimated
            || self.book.synchronized
            || id <= 0
            || bid.price_ticks <= self.estimated_bids.len() as i64
            || ask.price_ticks <= bid.price_ticks
            || bid.quantity <= 0
            || ask.quantity <= 0
        {
            return false;
        }
        for j in 0..self.estimated_bids.len() {
            self.estimated_bids[j] = Level {
                price_ticks: bid.price_ticks - j as i64,
                quantity: bid.quantity,
            };
            self.estimated_asks[j] = Level {
                price_ticks: ask.price_ticks + j as i64,
                quantity: ask.quantity,
            };
        }
        self.observed = [bid, ask];
        self.memory.reset();
        self.last_event = 0;
        self.book
            .load(&self.estimated_bids, &self.estimated_asks, id)
            && self.book.bids.len() >= self.config.book_levels
            && self.book.asks.len() >= self.config.book_levels
    }

    pub fn observe(&mut self, bid: bool, l: Level, id: i64) -> bool {
        if !self.estimated || self.book.synchronized || l.price_ticks <= 0 || l.quantity <= 0 {
            return false;
        }
        if bid {
            if l.price_ticks >= self.observed[0].price_ticks {
                self.observed[0] = l;
            }
        } else if self.observed[1].price_ticks == 0 || l.price_ticks <= self.observed[1].price_ticks
        {
            self.observed[1] = l;
        }
        self.seed(self.observed[0], self.observed[1], id)
    }

    pub fn begin_depth(&mut self, first: i64, last: i64) -> bool {
        self.diff_open = false;
        let valid = if self.estimated {
            self.book.synchronized && first > 0 && last >= first
        } else {
            self.book.can_apply(first, last)
        };
        if !valid {
            self.book.invalidate();
            return false;
        }
        if last <= self.book.last_id {
            return false;
        }
        self.prior = [self.book.bids[0], self.book.asks[0]];
        self.pending_last = last;
        self.diff_open = true;
        true
    }

    pub fn apply(&mut self, l: Level, bid: bool) -> bool {
        if !self.diff_open || !self.book.apply(l, bid) {
            self.invalidate();
            false
        } else {
            true
        }
    }

    pub fn end_depth(&mut self, event: i64, a: &Ledger) -> Decision {
        let start = if self.stages { ticks() } else { 0 };
        if !self.diff_open
            || !self
                .book
                .complete(self.pending_last, self.config.book_levels)
        {
            self.signal_ticks = 0;
            self.quote_ticks = 0;
            self.invalidate();
            return invalid(&self.orders);
        }
        self.diff_open = false;
        let time = self.last_event.max(event);
        self.last_event = time;
        let b = self.book.bids[0];
        let s = self.book.asks[0];
        let pb = self.prior[0];
        let ps = self.prior[1];
        let bo = if b.price_ticks > pb.price_ticks {
            b.quantity
        } else if b.price_ticks < pb.price_ticks {
            -pb.quantity
        } else {
            b.quantity - pb.quantity
        };
        let ao = if s.price_ticks < ps.price_ticks {
            -s.quantity
        } else if s.price_ticks > ps.price_ticks {
            ps.quantity
        } else {
            ps.quantity - s.quantity
        };
        self.memory.add_ofi(bo as f64 + ao as f64);
        self.adverse = self
            .memory
            .update_book(time, &self.book, &self.config, &mut self.signals);
        let qstart = if self.stages { ticks() } else { 0 };
        let d = self.evaluate(a);
        if self.stages {
            self.signal_ticks = qstart - start;
            self.quote_ticks = ticks() - qstart;
        }
        d
    }

    pub fn trade(&mut self, event: i64, q: f64, buy: bool, a: &Ledger) -> Decision {
        let start = if self.stages { ticks() } else { 0 };
        let t = self.last_event.max(event);
        self.last_event = t;
        self.memory.add_trade(t, q, buy, &self.config);
        self.memory.trade_flow(t, &self.config, &mut self.signals);
        let qs = if self.stages { ticks() } else { 0 };
        let d = self.evaluate(a);
        if self.stages {
            self.signal_ticks = qs - start;
            self.quote_ticks = ticks() - qs;
        }
        d
    }
}
