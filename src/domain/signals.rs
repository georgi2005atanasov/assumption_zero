//! Preallocated rolling histories and market signal calculations.

use super::{Book, Config};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Signals {
    pub micro_signal: f64,
    pub multi_level_imbalance: f64,
    pub order_flow_imbalance: f64,
    pub trade_flow_imbalance: f64,
    pub momentum_signal: f64,
    pub volatility_ticks: f64,
    pub liquidity_units: i64,
    pub liquidity_ratio: f64,
}

#[derive(Clone, Copy, Default)]
struct Timed {
    time: i64,
    value: f64,
}

struct History {
    data: Vec<Timed>,
    head: usize,
    count: usize,
}

impl History {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![Timed::default(); capacity],
            head: 0,
            count: 0,
        }
    }

    fn reset(&mut self) {
        self.head = 0;
        self.count = 0;
    }

    fn get(&self, i: usize) -> Timed {
        self.data[(self.head + i) % self.data.len()]
    }

    fn expire(&mut self, cutoff: i64, predecessor: bool) {
        while if predecessor {
            self.count > 1 && self.get(1).time <= cutoff
        } else {
            self.count > 0 && self.get(0).time < cutoff
        } {
            self.head = (self.head + 1) % self.data.len();
            self.count -= 1;
        }
    }

    fn append(&mut self, time: i64, value: f64) -> bool {
        if self.count == self.data.len() {
            return false;
        }
        let index = (self.head + self.count) % self.data.len();
        self.data[index] = Timed { time, value };
        self.count += 1;
        true
    }
}

#[derive(Clone, Copy, Default)]
struct Markout {
    due: i64,
    price: i64,
    side: i32,
}

pub struct Memory {
    mids: History,
    trades: History,
    liquidity: History,
    losses: History,
    markouts: Vec<Markout>,
    ofi: Vec<f64>,
    ofi_head: usize,
    ofi_count: usize,
    ofi_sum: f64,
    ofi_abs: f64,
    first_mid: Option<i64>,
    pub faulted: bool,
    pub warm: bool,
}

fn ratio(n: f64, d: f64) -> f64 {
    if d > 0.0 { n / d } else { 0.0 }
}

impl Memory {
    pub fn new(c: &Config) -> Self {
        Self {
            mids: History::new(4096),
            trades: History::new(8192),
            liquidity: History::new(4096),
            losses: History::new(1024),
            markouts: Vec::with_capacity(1024),
            ofi: vec![0.0; c.ofi_window],
            ofi_head: 0,
            ofi_count: 0,
            ofi_sum: 0.0,
            ofi_abs: 0.0,
            first_mid: None,
            faulted: false,
            warm: false,
        }
    }

    pub fn reset(&mut self) {
        self.mids.reset();
        self.trades.reset();
        self.liquidity.reset();
        self.losses.reset();
        self.markouts.clear();
        self.ofi_head = 0;
        self.ofi_count = 0;
        self.ofi_sum = 0.0;
        self.ofi_abs = 0.0;
        self.first_mid = None;
        self.faulted = false;
        self.warm = false;
    }

    pub fn add_trade(&mut self, t: i64, q: f64, buy: bool, c: &Config) {
        if q <= 0.0 || !q.is_finite() {
            self.faulted = true;
            return;
        }
        self.trades.expire(t - c.trade_flow_window_ns, false);
        if !self.trades.append(t, if buy { q } else { -q }) {
            self.faulted = true;
        }
    }

    pub fn trade_flow(&mut self, t: i64, c: &Config, s: &mut Signals) {
        self.trades.expire(t - c.trade_flow_window_ns, false);
        let (mut buy, mut sell) = (0.0, 0.0);
        for i in 0..self.trades.count {
            let v = self.trades.get(i).value;
            if v > 0.0 {
                buy += v;
            } else {
                sell -= v;
            }
        }
        s.trade_flow_imbalance = ratio(buy - sell, buy + sell);
    }

    pub fn add_ofi(&mut self, v: f64) {
        if self.ofi_count == self.ofi.len() {
            let old = self.ofi[self.ofi_head];
            self.ofi_sum -= old;
            self.ofi_abs -= old.abs();
            self.ofi[self.ofi_head] = v;
            self.ofi_head = (self.ofi_head + 1) % self.ofi.len();
        } else {
            let i = (self.ofi_head + self.ofi_count) % self.ofi.len();
            self.ofi[i] = v;
            self.ofi_count += 1;
        }
        self.ofi_sum += v;
        self.ofi_abs += v.abs();
    }

    pub fn add_fill(&mut self, t: i64, p: i64, buy: bool) {
        if self.markouts.len() == 1024 {
            self.faulted = true;
            return;
        }
        self.markouts.push(Markout {
            due: t.checked_add(250_000_000).expect("markout overflow"),
            price: p,
            side: if buy { 1 } else { -1 },
        });
    }

    pub fn update_book(&mut self, t: i64, b: &Book, c: &Config, s: &mut Signals) -> f64 {
        let mid = (b.bids[0].price_ticks as f64 + b.asks[0].price_ticks as f64) * 0.5;
        self.first_mid.get_or_insert(t);
        self.mids
            .expire(t - c.momentum_window_ns.max(c.volatility_window_ns), true);
        if !self.mids.append(t, mid) {
            self.faulted = true;
        }
        let bb = b.bids[0].quantity as f64;
        let ba = b.asks[0].quantity as f64;
        s.micro_signal = ratio(bb - ba, bb + ba);
        let (mut wb, mut wa) = (0.0, 0.0);
        for i in 0..c.book_levels {
            wb += b.bids[i].quantity as f64 / (i + 1) as f64;
            wa += b.asks[i].quantity as f64 / (i + 1) as f64;
        }
        s.multi_level_imbalance = ratio(wb - wa, wb + wa);
        s.order_flow_imbalance = ratio(self.ofi_sum, self.ofi_abs);
        s.liquidity_units = wb.min(wa) as i64;
        self.liquidity.expire(t - c.liquidity_window_ns, false);
        if !self.liquidity.append(t, wb.min(wa)) {
            self.faulted = true;
        }
        let mut sum = 0.0;
        for i in 0..self.liquidity.count {
            sum += self.liquidity.get(i).value;
        }
        let mean = if self.liquidity.count == 0 {
            0.0
        } else {
            sum / self.liquidity.count as f64
        };
        s.liquidity_ratio = if mean > 0.0 {
            (wb.min(wa) / mean).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.trade_flow(t, c, s);
        let mut older = mid;
        for i in 0..self.mids.count {
            let sample = self.mids.get(i);
            if sample.time > t - c.momentum_window_ns {
                break;
            }
            older = sample.value;
        }
        s.momentum_signal = ((mid - older) / c.momentum_scale_ticks).clamp(-1.0, 1.0);
        let (mut sum, mut sq, mut n) = (0.0, 0.0, 0);
        for i in 0..self.mids.count {
            let sample = self.mids.get(i);
            if sample.time < t - c.volatility_window_ns {
                continue;
            }
            let d = sample.value - mid;
            sum += d;
            sq += d * d;
            n += 1;
        }
        s.volatility_ticks = if n > 0 {
            (sq / n as f64 - (sum / n as f64) * (sum / n as f64))
                .max(0.0)
                .sqrt()
        } else {
            0.0
        };
        self.losses.expire(t - c.trade_flow_window_ns, false);
        let mut i = 0;
        while i < self.markouts.len() {
            let m = self.markouts[i];
            if m.due > t {
                i += 1;
                continue;
            }
            let found = (0..self.mids.count)
                .map(|j| self.mids.get(j))
                .find(|s| s.time >= m.due);
            let Some(sample) = found else {
                self.faulted = true;
                break;
            };
            let mark = m.side as f64 * (sample.value - m.price as f64);
            if !self.losses.append(t, (-mark).max(0.0)) {
                self.faulted = true;
            }
            self.markouts.swap_remove(i);
        }
        let mut loss = 0.0;
        for i in 0..self.losses.count {
            loss += self.losses.get(i).value;
        }
        self.warm = t - self.first_mid.unwrap() >= c.momentum_window_ns
            && self.ofi_count == self.ofi.len()
            && self.liquidity.count > 0;
        if self.losses.count == 0 {
            0.0
        } else {
            (loss / self.losses.count as f64 / c.adverse_scale_ticks).clamp(0.0, 1.0)
        }
    }
}
