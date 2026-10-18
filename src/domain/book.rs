//! Bounded order book and depth-sequence validation.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Level {
    pub price_ticks: i64,
    pub quantity: i64,
}

#[derive(Debug)]
pub struct Book {
    pub bids: Vec<Level>,
    pub asks: Vec<Level>,
    pub last_id: i64,
    pub synchronized: bool,
    capacity: usize,
}

impl Book {
    pub fn new(capacity: usize) -> Self {
        Self {
            bids: Vec::with_capacity(capacity),
            asks: Vec::with_capacity(capacity),
            last_id: 0,
            synchronized: false,
            capacity,
        }
    }

    pub fn invalidate(&mut self) {
        self.synchronized = false;
    }

    pub fn load(&mut self, bids: &[Level], asks: &[Level], id: i64) -> bool {
        self.bids.clear();
        self.asks.clear();
        self.synchronized = false;
        if id <= 0 || bids.len() > self.capacity || asks.len() > self.capacity {
            return false;
        }
        for l in bids {
            if !self.apply(*l, true) {
                return false;
            }
        }
        for l in asks {
            if !self.apply(*l, false) {
                return false;
            }
        }
        self.last_id = id;
        self.synchronized = !self.bids.is_empty()
            && !self.asks.is_empty()
            && self.bids[0].price_ticks < self.asks[0].price_ticks;
        self.synchronized
    }

    pub fn can_apply(&self, first: i64, last: i64) -> bool {
        self.synchronized
            && first > 0
            && last >= first
            && (last <= self.last_id
                || first <= self.last_id.wrapping_add(1) && last >= self.last_id.wrapping_add(1))
    }

    pub fn complete(&mut self, last: i64, levels: usize) -> bool {
        self.last_id = last;
        self.synchronized = self.bids.len() >= levels
            && self.asks.len() >= levels
            && self.bids[0].price_ticks < self.asks[0].price_ticks;
        self.synchronized
    }

    pub fn apply(&mut self, l: Level, bid: bool) -> bool {
        if l.price_ticks <= 0 || l.quantity < 0 {
            return false;
        }
        let side = if bid { &mut self.bids } else { &mut self.asks };
        let i = side.partition_point(|old| {
            if bid {
                old.price_ticks > l.price_ticks
            } else {
                old.price_ticks < l.price_ticks
            }
        });
        if i < side.len() && side[i].price_ticks == l.price_ticks {
            if l.quantity == 0 {
                if side.len() == self.capacity {
                    return false;
                }
                side.remove(i);
            } else {
                side[i] = l;
            }
        } else if l.quantity != 0 && i < self.capacity {
            if side.len() == self.capacity {
                side.pop();
            }
            side.insert(i, l);
        }
        true
    }
}
