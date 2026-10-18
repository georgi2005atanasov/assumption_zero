//! REST loading of instruments, account balances, orders, and depth snapshots.

use super::connection::{millis, required, sign};
use crate::{
    domain::{Instrument, Order, Status},
    feed::Feed,
    state::{decimal, levels, symbols},
};
use anyhow::{Context, Result};
use ed25519_dalek::{SigningKey, pkcs8::DecodePrivateKey};
use rust_decimal::Decimal;
use serde_json::Value;

pub(super) struct Bootstrap {
    pub(super) key: String,
    pub(super) signer: SigningKey,
    pub(super) http: reqwest::Client,
    pub(super) base: String,
}

impl Bootstrap {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            key: required("BINANCE_API_KEY")?,
            signer: SigningKey::from_pkcs8_pem(&std::fs::read_to_string(required(
                "BINANCE_ED25519_PRIVATE_KEY_PATH",
            )?)?)?,
            http: reqwest::Client::new(),
            base: std::env::var("BINANCE_HTTP_URL")
                .unwrap_or_else(|_| "https://testnet.binance.vision".into()),
        })
    }

    async fn get(&self, path: &str, signed: bool) -> Result<Value> {
        let mut req = self.http.get(format!("{}{path}", self.base));
        if signed {
            let time = millis().to_string();
            let payload = format!("timestamp={time}");
            req = req.header("X-MBX-APIKEY", &self.key).query(&[
                ("timestamp", time),
                ("signature", sign(&self.signer, &payload)),
            ]);
        }
        Ok(req.send().await?.error_for_status()?.json().await?)
    }

    pub(super) async fn instruments(&self) -> Result<Vec<Instrument>> {
        let root = self.get("/api/v3/exchangeInfo", false).await?;
        let wanted = symbols();
        let mut result = Vec::new();
        for v in root["symbols"].as_array().context("symbols missing")? {
            let symbol = v["symbol"].as_str().context("symbol missing")?;
            if !wanted.iter().any(|s| s == symbol) || v["status"] != "TRADING" {
                continue;
            }
            let mut i = Instrument {
                id: result.len() as i64,
                symbol: symbol.into(),
                base: v["baseAsset"].as_str().context("base missing")?.into(),
                quote: v["quoteAsset"].as_str().context("quote missing")?.into(),
                tick: Decimal::ZERO,
                step: Decimal::ZERO,
                min_qty: Decimal::ZERO,
                max_qty: Decimal::ZERO,
                min_notional: Decimal::ZERO,
                min_price: Decimal::ZERO,
                max_price: Decimal::MAX,
            };
            for f in v["filters"].as_array().context("filters missing")? {
                match f["filterType"].as_str().unwrap_or("") {
                    "PRICE_FILTER" => {
                        i.tick = decimal(&f["tickSize"])?;
                        i.min_price = decimal(&f["minPrice"])?;
                        i.max_price = decimal(&f["maxPrice"])?;
                        if i.max_price == Decimal::ZERO {
                            i.max_price = Decimal::MAX;
                        }
                    }
                    "LOT_SIZE" => {
                        i.step = decimal(&f["stepSize"])?;
                        i.min_qty = decimal(&f["minQty"])?;
                        i.max_qty = decimal(&f["maxQty"])?;
                    }
                    "NOTIONAL" | "MIN_NOTIONAL" => i.min_notional = decimal(&f["minNotional"])?,
                    _ => (),
                }
            }
            if i.tick <= Decimal::ZERO || i.step <= Decimal::ZERO || i.max_qty <= Decimal::ZERO {
                continue;
            }
            i.validate()?;
            result.push(i);
        }
        anyhow::ensure!(!result.is_empty(), "no configured testnet instruments");
        Ok(result)
    }

    pub(super) async fn account(&self, f: &mut Feed, first: bool) -> Result<()> {
        let v = self.get("/api/v3/account", true).await?;
        f.ledger.begin(decimal(&v["commissionRates"]["maker"])?);
        for r in &mut f.runtimes {
            r.begin_reconciliation();
        }
        for b in v["balances"].as_array().context("balances missing")? {
            if let Some(id) = f
                .ledger
                .asset(b["asset"].as_str().context("asset missing")?)
            {
                f.ledger
                    .set_balance(id, decimal(&b["free"])?, decimal(&b["locked"])?);
            }
        }
        for r in &mut f.runtimes {
            r.balance_changed(&mut f.ledger, None);
            if first {
                let q = r.inventory.current;
                r.configure_inventory(
                    q,
                    q.checked_add(r.config.base_quantity * 10)
                        .context("inventory overflow")?,
                    0,
                );
            }
        }
        let orders = self.get("/api/v3/openOrders", true).await?;
        for v in orders.as_array().context("orders missing")? {
            let Some(r) = f
                .runtimes
                .iter_mut()
                .find(|r| v["symbol"] == r.instrument.symbol)
            else {
                continue;
            };
            let s = match v["side"].as_str() {
                Some("BUY") => 0,
                Some("SELL") => 1,
                _ => anyhow::bail!("unknown order side"),
            };
            anyhow::ensure!(!r.orders[s].active, "multiple open orders on one side");
            let status = Status::parse(v["status"].as_str().context("order status missing")?)?;
            anyhow::ensure!(
                matches!(
                    status,
                    Status::New | Status::PartiallyFilled | Status::PendingCancel
                ),
                "unexpected open order status"
            );
            let o = Order {
                id: v["orderId"].as_i64().context("order ID missing")?,
                price: r.instrument.price_ticks(decimal(&v["price"])?),
                quantity: r.instrument.quantity_units(decimal(&v["origQty"])?),
                filled: r.instrument.quantity_units(decimal(&v["executedQty"])?),
                status,
                active: true,
            };
            anyhow::ensure!(
                o.id > 0
                    && o.price > 0
                    && o.quantity > 0
                    && o.filled >= 0
                    && o.filled <= o.quantity,
                "invalid open order"
            );
            let mut orders = r.orders;
            orders[s] = o;
            r.set_orders(orders);
        }
        f.ledger.ready = true;
        Ok(())
    }

    pub(super) async fn books(&self, f: &mut Feed) -> Result<()> {
        for r in &mut f.runtimes {
            let v = self
                .get(
                    &format!("/api/v3/depth?symbol={}&limit=100", r.instrument.symbol),
                    false,
                )
                .await?;
            let b = levels(&r.instrument, &v["bids"], false)?;
            let a = levels(&r.instrument, &v["asks"], false)?;
            anyhow::ensure!(
                r.load(
                    &b,
                    &a,
                    v["lastUpdateId"].as_i64().context("book update missing")?
                ),
                "incomplete depth snapshot"
            );
        }
        Ok(())
    }
}
