//! Account balances and bounded shared-fund reservations.

use crate::domain::Instrument;
use rust_decimal::Decimal;

#[derive(Clone, Copy, Default)]
struct Intent {
    id: i64,
    asset: usize,
    amount: Decimal,
}

pub struct Ledger {
    pub assets: Vec<String>,
    pub ready: bool,
    pub fee: Decimal,
    free: Vec<Decimal>,
    locked: Vec<Decimal>,
    reserved: Vec<Decimal>,
    intents: Vec<Intent>,
    next: i64,
}

impl Ledger {
    pub fn new(assets: Vec<String>) -> Self {
        let n = assets.len();
        Self {
            assets,
            ready: false,
            fee: Decimal::ZERO,
            free: vec![Decimal::ZERO; n],
            locked: vec![Decimal::ZERO; n],
            reserved: vec![Decimal::ZERO; n],
            intents: vec![Intent::default(); 4096],
            next: 0,
        }
    }

    pub fn asset(&self, a: &str) -> Option<usize> {
        self.assets.iter().position(|s| s == a)
    }

    pub fn begin(&mut self, fee: Decimal) {
        assert!(fee >= Decimal::ZERO);
        self.ready = false;
        self.fee = fee;
        self.free.fill(Decimal::ZERO);
        self.locked.fill(Decimal::ZERO);
        self.reserved.fill(Decimal::ZERO);
        self.intents.fill(Intent::default());
    }

    pub fn set_balance(&mut self, a: usize, free: Decimal, locked: Decimal) {
        if a >= self.assets.len() || free < Decimal::ZERO || locked < Decimal::ZERO {
            self.ready = false;
            return;
        }
        self.free[a] = free;
        self.locked[a] = locked;
    }

    pub fn raw_free(&self, a: usize) -> Decimal {
        self.free[a]
    }

    pub fn locked(&self, a: usize) -> Decimal {
        self.locked[a]
    }

    pub fn reserved(&self, a: usize) -> Decimal {
        self.reserved[a]
    }

    pub fn pending_count(&self) -> usize {
        self.intents.iter().filter(|i| i.id != 0).count()
    }

    pub fn free(&self, a: usize) -> Decimal {
        (self.free[a] - self.reserved[a]).max(Decimal::ZERO)
    }

    pub fn total(&self, a: usize) -> Decimal {
        self.free[a] + self.locked[a]
    }

    pub fn reserve(
        &mut self,
        i: &Instrument,
        buy: bool,
        p: i64,
        q: i64,
        require_available: bool,
    ) -> Option<i64> {
        if !self.ready || q <= 0 || p <= 0 {
            return None;
        }
        let a = self.asset(if buy { &i.quote } else { &i.base })?;
        let amount = i.quantity(q)
            * if buy {
                i.price(p) * (Decimal::ONE + self.fee)
            } else {
                Decimal::ONE
            };
        if require_available && amount > self.free(a) {
            return None;
        }
        if let Some(slot) = self.intents.iter_mut().find(|x| x.id == 0) {
            self.next += 1;
            *slot = Intent {
                id: self.next,
                asset: a,
                amount,
            };
            self.reserved[a] += amount;
            Some(self.next)
        } else {
            self.ready = false;
            None
        }
    }

    pub fn release(&mut self, id: i64) -> bool {
        if let Some(slot) = self.intents.iter_mut().find(|x| x.id == id) {
            self.reserved[slot.asset] -= slot.amount;
            *slot = Intent::default();
            true
        } else {
            false
        }
    }
}
