//! Exchange filters and exact price/quantity conversions.

use rust_decimal::{Decimal, prelude::ToPrimitive};

#[derive(Clone, Debug)]
pub struct Instrument {
    pub id: i64,
    pub symbol: String,
    pub base: String,
    pub quote: String,
    pub tick: Decimal,
    pub step: Decimal,
    pub min_qty: Decimal,
    pub max_qty: Decimal,
    pub min_notional: Decimal,
    pub min_price: Decimal,
    pub max_price: Decimal,
}

impl Instrument {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.tick > Decimal::ZERO
                && self.step > Decimal::ZERO
                && self.min_qty >= Decimal::ZERO
                && self.max_qty >= self.min_qty
                && self.min_notional >= Decimal::ZERO
                && self.min_price >= Decimal::ZERO
                && self.max_price >= self.min_price,
            "invalid instrument filters"
        );
        Ok(())
    }
    // .NET decimal-to-long truncates toward zero and throws on overflow.
    pub fn price_ticks(&self, p: Decimal) -> i64 {
        (p / self.tick)
            .trunc()
            .to_i64()
            .expect("price conversion overflow")
    }

    pub fn quantity_units(&self, q: Decimal) -> i64 {
        (q / self.step)
            .trunc()
            .to_i64()
            .expect("quantity conversion overflow")
    }

    pub fn price(&self, p: i64) -> Decimal {
        Decimal::from(p) * self.tick
    }

    pub fn quantity(&self, q: i64) -> Decimal {
        Decimal::from(q) * self.step
    }
}

pub fn power10(exponent: i8) -> anyhow::Result<Decimal> {
    anyhow::ensure!(
        (-28..=28).contains(&exponent),
        "unsupported SBE exponent {exponent}"
    );
    let mut x = Decimal::ONE;
    for _ in 0..exponent.unsigned_abs() {
        if exponent < 0 {
            x /= Decimal::TEN;
        } else {
            x *= Decimal::TEN;
        }
    }
    Ok(x)
}
