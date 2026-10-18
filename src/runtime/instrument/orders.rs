//! Account reconciliation, execution reports, and order-intent transitions.

use super::{Pending, Runtime};
use crate::{
    domain::{Action, Decision, Order, Status},
    runtime::Ledger,
};

impl Runtime {
    pub fn balance_changed(&mut self, a: &mut Ledger, changed: Option<usize>) {
        self.inventory.current = self.instrument.quantity_units(a.total(self.base));
        for side in 0..2 {
            let asset = if side == 0 { self.quote } else { self.base };
            if changed == Some(asset)
                && self.pending[side].intent > 0
                && self.orders[side].id > 0
                && self.pending[side].action == Action::Place
            {
                self.clear_intent(side, a);
            }
        }
    }

    pub fn configure_inventory(&mut self, target: i64, long: i64, short: i64) {
        assert!(long >= target && short >= 0 && target >= -short);
        self.inventory.target = target;
        self.inventory.max_long = long;
        self.inventory.max_short = short;
    }

    pub fn set_orders(&mut self, o: [Order; 2]) {
        self.orders = o;
        self.recalculate();
    }

    pub fn begin_reconciliation(&mut self) {
        self.pending = [Pending::default(); 2];
        self.orders = [Order::default(); 2];
        self.recalculate();
    }

    #[allow(clippy::too_many_arguments)] // Keep the execution-event contract aligned with C#.
    pub fn execution(
        &mut self,
        buy: bool,
        id: i64,
        filled: i64,
        price: i64,
        time: i64,
        status: Status,
        a: &mut Ledger,
    ) {
        let s = usize::from(!buy);
        let order = self.orders[s];
        if order.id != id || filled < order.filled || filled > order.quantity {
            self.invalidate();
            return;
        }
        let delta = filled - order.filled;
        self.orders[s].filled = filled;
        self.orders[s].status = status;
        self.orders[s].active = status.active();
        if !self.orders[s].active {
            if self.pending[s].hold > 0 {
                a.release(self.pending[s].hold);
            }
            self.pending[s].hold = 0;
            let p = self.pending[s].action;
            if p == Action::Cancel || p == Action::Replace && status != Status::Cancelled {
                self.clear_intent(s, a);
            }
        }
        if !self.orders[s].active
            && status == Status::Cancelled
            && self.pending[s].action == Action::Replace
        {
            self.orders[s] = Order {
                price: self.pending[s].replacement_price,
                quantity: self.pending[s].replacement_quantity,
                status: Status::PendingNew,
                active: true,
                ..Order::default()
            };
            self.pending[s].action = Action::Place;
        }
        if delta > 0 {
            self.inventory.current += if buy { delta } else { -delta };
            self.memory.add_fill(time, price, buy);
        }
        self.recalculate();
    }

    pub fn accept_intent(&mut self, buy: bool, d: Decision, a: &mut Ledger) -> Option<i64> {
        let s = usize::from(!buy);
        if self.pending[s].action != Action::None || self.evaluate(a) != d {
            return None;
        }
        let action = if buy { d.bid_action } else { d.ask_action };
        if !matches!(action, Action::Place | Action::Replace | Action::Cancel)
            || action != Action::Cancel && !self.ready(a)
        {
            return None;
        }
        self.pending[s].prior = self.orders[s].status;
        self.pending[s].action = action;
        if action == Action::Cancel {
            let Some(hold) = a.reserve(
                &self.instrument,
                buy,
                self.orders[s].price,
                self.orders[s].remaining(),
                false,
            ) else {
                self.pending[s].action = Action::None;
                return None;
            };
            self.pending[s].hold = hold;
            self.orders[s].status = Status::PendingCancel;
            return Some(hold);
        }
        let p = if buy { d.bid } else { d.ask };
        let q = if buy { d.bid_qty } else { d.ask_qty };
        let Some(id) = a.reserve(&self.instrument, buy, p, q, true) else {
            self.pending[s].action = Action::None;
            return None;
        };
        self.pending[s].intent = id;
        if action == Action::Replace {
            let Some(hold) = a.reserve(
                &self.instrument,
                buy,
                self.orders[s].price,
                self.orders[s].remaining(),
                false,
            ) else {
                self.clear_intent(s, a);
                return None;
            };
            self.pending[s].hold = hold;
        }
        if action == Action::Place {
            self.orders[s] = Order {
                price: p,
                quantity: q,
                status: Status::PendingNew,
                active: true,
                ..Order::default()
            };
        } else {
            self.orders[s].status = Status::PendingCancel;
            self.pending[s].replacement_price = p;
            self.pending[s].replacement_quantity = q;
        }
        self.recalculate();
        Some(id)
    }

    pub fn reject_intent(&mut self, buy: bool, id: i64, a: &mut Ledger) {
        let s = usize::from(!buy);
        let p = self.pending[s];
        let expected = if p.action == Action::Cancel {
            p.hold
        } else {
            p.intent
        };
        if p.action == Action::None || expected != id {
            return;
        }
        if p.action == Action::Place {
            self.orders[s] = Order::default();
        } else {
            self.orders[s].status = p.prior;
        }
        self.clear_intent(s, a);
        if p.hold > 0 {
            a.release(p.hold);
        }
        self.pending[s].hold = 0;
        self.recalculate();
    }

    pub fn acknowledge(&mut self, buy: bool, intent: i64, id: i64) -> bool {
        let s = usize::from(!buy);
        let p = self.pending[s];
        let o = &mut self.orders[s];
        if id <= 0
            || p.intent != intent
            || p.action != Action::Place
            || !o.active
            || o.status != Status::PendingNew
            || o.id != 0
        {
            return false;
        }
        o.id = id;
        true
    }

    pub fn confirm_intent(&mut self, buy: bool, id: i64, a: &mut Ledger) -> anyhow::Result<()> {
        let s = usize::from(!buy);
        anyhow::ensure!(
            self.pending[s].intent == id,
            "acknowledgement intent mismatch"
        );
        self.clear_intent(s, a);
        Ok(())
    }

    fn clear_intent(&mut self, s: usize, a: &mut Ledger) {
        if self.pending[s].intent > 0 {
            a.release(self.pending[s].intent);
        }
        self.pending[s].intent = 0;
        self.pending[s].action = Action::None;
    }
}
