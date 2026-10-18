//! Account-event parsing and application on the market-state owner.

use crate::{
    domain::{Instrument, Status},
    feed::Feed,
    state::decimal,
};
use anyhow::{Context, Result};
use rust_decimal::Decimal;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum AccountEvent {
    Balance {
        asset: usize,
        free: Decimal,
        locked: Decimal,
    },
    Execution {
        runtime: usize,
        buy: bool,
        id: i64,
        filled: i64,
        price: i64,
        time: i64,
        status: Status,
    },
}
// Parsing and allocation happen on the account socket producer, outside the market writer.
pub fn account_events(
    v: &Value,
    assets: &[String],
    instruments: &[Instrument],
) -> Result<Vec<AccountEvent>> {
    let Some(v) = v.get("event") else {
        return Ok(vec![]);
    };
    let mut result = Vec::new();
    match v["e"].as_str() {
        Some("outboundAccountPosition") => {
            for b in v["B"].as_array().context("balance array missing")? {
                if let Some(asset) = assets.iter().position(|s| b["a"] == *s) {
                    result.push(AccountEvent::Balance {
                        asset,
                        free: decimal(&b["f"])?,
                        locked: decimal(&b["l"])?,
                    });
                }
            }
        }
        Some("executionReport") => {
            let runtime = instruments
                .iter()
                .position(|i| v["s"] == i.symbol)
                .context("unknown execution symbol")?;
            let i = &instruments[runtime];
            let id = v["i"].as_i64().context("execution order ID missing")?;
            anyhow::ensure!(id > 0, "invalid order ID");
            result.push(AccountEvent::Execution {
                runtime,
                buy: v["S"] == "BUY",
                id,
                filled: i.quantity_units(decimal(&v["z"])?),
                price: i.price_ticks(decimal(&v["L"])?),
                time: v["T"]
                    .as_i64()
                    .context("execution time missing")?
                    .checked_mul(1_000_000)
                    .context("time overflow")?,
                status: Status::parse(v["X"].as_str().context("execution status missing")?)?,
            });
        }
        _ => anyhow::bail!("unsupported account event; reconciliation lost"),
    }
    Ok(result)
}

pub(super) fn drain(
    f: &mut Feed,
    rx: &mut mpsc::Receiver<AccountEvent>,
    fault: &AtomicBool,
) -> Result<()> {
    if fault.load(Ordering::Acquire) {
        f.ledger.ready = false;
        for r in &mut f.runtimes {
            r.invalidate();
        }
        anyhow::bail!("account stream lost reconciliation");
    }
    while let Ok(e) = rx.try_recv() {
        match e {
            AccountEvent::Balance {
                asset,
                free,
                locked,
            } => {
                f.ledger.set_balance(asset, free, locked);
                for r in &mut f.runtimes {
                    r.balance_changed(&mut f.ledger, Some(asset));
                }
            }
            AccountEvent::Execution {
                runtime,
                buy,
                id,
                filled,
                price,
                time,
                status,
            } => f.runtimes[runtime].execution(buy, id, filled, price, time, status, &mut f.ledger),
        }
    }
    Ok(())
}
