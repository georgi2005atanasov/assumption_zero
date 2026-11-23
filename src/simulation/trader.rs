//! Order intents, execution reports, settlement, and deterministic tracing.

use super::{
    protocol::{Command, Event},
    report::decimal,
};
use crate::{
    domain::{Action, Status},
    feed::Feed,
    metrics::ticks,
};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Pending {
    intent: i64,
    action: Action,
    price: i64,
    quantity: i64,
}

pub(super) struct Trader {
    pub(super) measure: bool,
    command_times: HashMap<i64, i64>,
    pub(super) response_times: Vec<i64>,
    pub(super) response_starts: Vec<i64>,
    pub(super) accepted: i64,
    pub(super) fills: i64,
    pub(super) rejected: i64,
    pub(super) cancelled: i64,
    cancels: HashMap<i64, Command>,
    pending: HashMap<(usize, bool), Pending>,
    pub(super) next: i64,
    pub(super) sequence: i64,
    previous: Option<String>,
    pub(super) outbox: Vec<Command>,
    pub(super) time: Vec<i64>,
    pub(super) trace: Sha256,
    pub(super) decisions: usize,
    pub(super) ready: usize,
}

impl Trader {
    pub(super) fn new(n: usize) -> Self {
        Self {
            measure: false,
            command_times: HashMap::new(),
            response_times: vec![],
            response_starts: vec![],
            accepted: 0,
            fills: 0,
            rejected: 0,
            cancelled: 0,
            cancels: HashMap::new(),
            pending: HashMap::new(),
            next: 0,
            sequence: 0,
            previous: None,
            outbox: vec![],
            time: vec![0; n],
            trace: Sha256::new(),
            decisions: 0,
            ready: 0,
        }
    }

    pub(super) fn work(&self) -> [i64; 8] {
        [
            self.next,
            self.sequence,
            self.accepted,
            self.fills,
            self.rejected,
            self.cancelled,
            self.decisions as i64,
            self.ready as i64,
        ]
    }
    fn trace(&mut self, s: String) {
        self.trace.update(s.as_bytes());
        self.trace.update(b"\n");
    }

    #[allow(clippy::too_many_arguments)]
    fn submit(
        &mut self,
        i: usize,
        buy: bool,
        action: &str,
        order: i64,
        price: i64,
        quantity: i64,
        intent: i64,
    ) {
        self.next += 1;
        let id = self.next;
        self.trace(format!(
            "C|{id}|{intent}|{i}|{}|{action}|{order}|{price}|{quantity}",
            u8::from(buy)
        ));
        let c = Command {
            id,
            intent,
            instrument: i,
            buy,
            action: action.into(),
            order_id: order,
            price,
            quantity,
            event_time: self.time[i],
        };
        if action == "cancel" {
            self.cancels.insert(id, c.clone());
        }
        if self.measure {
            self.command_times.insert(id, ticks());
        }
        self.outbox.push(c);
    }

    pub(super) fn decide(&mut self, i: usize, f: &mut Feed) {
        self.decisions += 1;
        if f.runtimes[i].ready(&f.ledger) {
            self.ready += 1;
        }
        for buy in [true, false] {
            let r = &mut f.runtimes[i];
            let d = r.evaluate(&f.ledger);
            let action = if buy { d.bid_action } else { d.ask_action };
            if self.pending.contains_key(&(i, buy))
                || !matches!(action, Action::Place | Action::Replace | Action::Cancel)
            {
                continue;
            }
            let Some(intent) = r.accept_intent(buy, d, &mut f.ledger) else {
                continue;
            };
            let order = r.orders[usize::from(!buy)];
            let (price, quantity) = if buy {
                (d.bid, d.bid_qty)
            } else {
                (d.ask, d.ask_qty)
            };
            self.pending.insert(
                (i, buy),
                Pending {
                    intent,
                    action,
                    price,
                    quantity,
                },
            );
            self.submit(
                i,
                buy,
                if action == Action::Place {
                    "place"
                } else {
                    "cancel"
                },
                order.id,
                price,
                quantity,
                intent,
            );
        }
    }

    pub(super) fn apply(&mut self, e: Event, f: &mut Feed, finishing: bool) -> Result<()> {
        let mut canonical = e.clone();
        canonical.server_ticks = 0;
        let fingerprint = serde_json::to_string(&canonical)?;
        if e.sequence == self.sequence && self.previous.as_ref() == Some(&fingerprint) {
            return Ok(());
        }
        ensure!(
            e.sequence == self.sequence + 1 && e.instrument < f.runtimes.len(),
            "execution sequence/instrument mismatch"
        );
        let key = (e.instrument, e.buy);
        let p = self.pending.get(&key).copied();
        let r = &mut f.runtimes[e.instrument];
        if e.kind == "reject" {
            let current = r.orders[usize::from(!e.buy)];
            let terminal_cancel = self.cancels.remove(&e.command_id).is_some_and(|c| {
                c.intent == e.intent
                    && c.order_id == e.order_id
                    && (!current.active || current.id != e.order_id)
            });
            if !terminal_cancel {
                ensure!(
                    p.is_some_and(|p| p.intent == e.intent),
                    "unmatched rejection"
                );
                r.reject_intent(e.buy, e.intent, &mut f.ledger);
                self.pending.remove(&key);
            }
        } else {
            if e.kind == "ack" {
                ensure!(
                    p.is_some_and(|p| p.intent == e.intent)
                        && r.acknowledge(e.buy, e.intent, e.order_id),
                    "unmatched acknowledgement"
                );
                r.confirm_intent(e.buy, e.intent, &mut f.ledger)?;
                self.pending.remove(&key);
            }
            ensure!(
                e.kind == "ack" || e.kind == "execution",
                "unknown execution kind"
            );
            if e.status == 5 {
                self.cancels.remove(&e.command_id);
            }
            let before = r.orders[usize::from(!e.buy)];
            ensure!(
                before.id == e.order_id && e.filled >= before.filled && e.filled <= before.quantity,
                "invalid execution quantities/order ID"
            );
            let status = match e.status {
                0 => Status::PendingNew,
                1 => Status::PendingCancel,
                2 => Status::New,
                3 => Status::PartiallyFilled,
                4 => Status::Filled,
                5 => Status::Cancelled,
                6 => Status::Rejected,
                7 => Status::Expired,
                _ => bail!("invalid status"),
            };
            r.execution(
                e.buy,
                e.order_id,
                e.filled,
                e.price,
                self.time[e.instrument],
                status,
                &mut f.ledger,
            );
            if status == Status::Cancelled && p.is_some_and(|p| p.action == Action::Replace) {
                let p = p.unwrap();
                if finishing {
                    r.reject_intent(e.buy, p.intent, &mut f.ledger);
                    self.pending.remove(&key);
                } else {
                    self.pending.insert(
                        key,
                        Pending {
                            action: Action::Place,
                            ..p
                        },
                    );
                    self.submit(
                        e.instrument,
                        e.buy,
                        "place",
                        0,
                        p.price,
                        p.quantity,
                        p.intent,
                    );
                }
            } else if matches!(status, Status::Cancelled | Status::Filled | Status::Expired) {
                self.pending.remove(&key);
            }
        }
        for b in &e.balances {
            ensure!(b.asset < f.ledger.assets.len(), "unknown balance asset");
            f.ledger
                .set_balance(b.asset, decimal(&b.free)?, decimal(&b.locked)?);
            // None updates inventory without acknowledging unrelated pending submissions.
            for r in &mut f.runtimes {
                r.balance_changed(&mut f.ledger, None);
            }
        }
        ensure!(f.ledger.ready, "account reconciliation failed");
        if let Some(created) = self.command_times.remove(&e.command_id)
            && self.measure
        {
            self.response_starts.push(created);
            self.response_times.push(ticks() - created);
        }
        if e.kind == "ack" {
            self.accepted += 1;
        }
        if e.kind == "reject" {
            self.rejected += 1;
        }
        if e.kind == "execution" && matches!(e.status, 3 | 4) {
            self.fills += 1;
        }
        if e.kind == "execution" && e.status == 5 {
            self.cancelled += 1;
        }
        self.sequence = e.sequence;
        self.previous = Some(fingerprint);
        self.trace(format!(
            "E|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            e.sequence,
            e.command_id,
            e.intent,
            e.instrument,
            u8::from(e.buy),
            e.order_id,
            e.kind,
            e.status,
            e.filled,
            e.price,
            e.reason
        ));
        for b in e.balances {
            self.trace(format!("B|{}|{}|{}", b.asset, b.free, b.locked));
        }
        Ok(())
    }

    pub(super) fn settled(&self, f: &Feed) -> Result<()> {
        ensure!(
            f.ledger.pending_count() == 0
                && self.pending.is_empty()
                && self.cancels.is_empty()
                && f.runtimes
                    .iter()
                    .all(|r| r.orders.iter().all(|o| !o.active)),
            "unsettled client state"
        );
        Ok(())
    }
}
