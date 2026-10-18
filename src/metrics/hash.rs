//! Deterministic hashes of discrete decisions and trading state.

use crate::runtime::{Ledger, Runtime};

pub const OFFSET: u64 = 14695981039346656037;
pub fn mix(hash: &mut u64, x: i64) {
    *hash = (*hash ^ x as u64).wrapping_mul(1099511628211);
}
// Canonical discrete state hash, in configured instrument order. Floating intermediates
// are excluded; exact quote output and book/inventory/order state remain mandatory.
pub fn final_state(rs: &[Runtime], a: &Ledger) -> String {
    let mut h = OFFSET;
    mix(&mut h, rs.len() as i64);
    mix(&mut h, a.ready as i64);
    for r in rs {
        for x in [
            r.instrument.id,
            r.book.last_id,
            r.book.synchronized as i64,
            r.memory.warm as i64,
            r.memory.faulted as i64,
            r.inventory.current,
            r.inventory.target,
            r.inventory.max_long,
            r.inventory.max_short,
            r.inventory.reserved_buy,
            r.inventory.reserved_sell,
        ] {
            mix(&mut h, x);
        }
        for side in [&r.book.bids, &r.book.asks] {
            mix(&mut h, side.len() as i64);
            for l in side {
                mix(&mut h, l.price_ticks);
                mix(&mut h, l.quantity);
            }
        }
        for o in r.orders {
            for x in [
                o.id,
                o.price,
                o.quantity,
                o.filled,
                o.status as i64,
                o.active as i64,
            ] {
                mix(&mut h, x);
            }
        }
    }
    format!("{h:016x}")
}
