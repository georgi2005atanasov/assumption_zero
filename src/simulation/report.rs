//! Decimal formatting, final-state reporting, and resource measurements.

use crate::{domain::Order, feed::Feed, metrics::Latency};
use anyhow::Result;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::str::FromStr;

pub(super) fn decimal(s: &str) -> Result<Decimal> {
    Ok(Decimal::from_str(s)?)
}

pub(super) fn money(d: Decimal) -> String {
    d.normalize().to_string()
}

pub(super) fn state(f: &Feed) -> Value {
    json!({
        "balances": f.ledger.assets.iter().enumerate().map(|(i, a)| json!({
            "asset": a,
            "free": money(f.ledger.raw_free(i)),
            "locked": money(f.ledger.locked(i)),
            "reserved": money(f.ledger.reserved(i))
        })).collect::<Vec<_>>(),
        "pending": f.ledger.pending_count(),
        "instruments": f.runtimes.iter().map(|r| {
            let order = |o: Order| [
                o.id, o.price, o.quantity, o.filled, o.status as i64, i64::from(o.active)
            ];
            json!({
                "symbol": r.instrument.symbol,
                "inventory": r.inventory.current,
                "bid": order(r.orders[0]),
                "ask": order(r.orders[1]),
                "ready": r.ready(&f.ledger),
                "book": r.book.synchronized,
                "warm": r.memory.warm,
                "faulted": r.memory.faulted
            })
        }).collect::<Vec<_>>()
    })
}

pub(super) fn cpu() -> i64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) },
        0
    );
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

pub(super) fn rss() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            l.strip_prefix("VmRSS:")
                .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * 1024
}

pub(super) fn summary(v: Vec<i64>) -> Value {
    let l = Latency::from(v);
    json!({"count": l.count,"p50": l.p50,"p99": l.p99,"p999": l.p999,"maximum": l.maximum})
}
