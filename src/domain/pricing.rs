//! Quote pricing, size limits, and order-action selection.

use super::{Action, Book, Config, Decision, Instrument, Inventory, Order, Signals, Status};
use rust_decimal::{Decimal, prelude::ToPrimitive};

#[derive(Clone, Copy, Debug, Default)]
pub struct Pricing {
    pub direction: f64,
    pub fair: f64,
    pub skew: f64,
    pub reservation: f64,
    pub half_spread: f64,
}

pub fn invalid(orders: &[Order; 2]) -> Decision {
    let cancel = |o: Order| {
        if o.active && o.status != Status::PendingCancel {
            Action::Cancel
        } else {
            Action::None
        }
    };
    Decision {
        bid_action: cancel(orders[0]),
        ask_action: cancel(orders[1]),
        ..Decision::default()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    i: &Instrument,
    c: &Config,
    b: &Book,
    s: &Signals,
    v: &Inventory,
    o: &[Order; 2],
    p: &mut Pricing,
    adverse: f64,
    fee: Decimal,
    free_base: Decimal,
    free_quote: Decimal,
) -> Decision {
    if !b.synchronized
        || b.bids.len() < c.book_levels
        || b.asks.len() < c.book_levels
        || v.max_long < v.current
        || fee < Decimal::ZERO
    {
        return invalid(o);
    }
    let weights =
        c.micro_weight + c.mli_weight + c.ofi_weight + c.trade_flow_weight + c.momentum_weight;
    let direction = ((c.micro_weight * s.micro_signal
        + c.mli_weight * s.multi_level_imbalance
        + c.ofi_weight * s.order_flow_imbalance
        + c.trade_flow_weight * s.trade_flow_imbalance
        + c.momentum_weight * s.momentum_signal)
        / weights)
        .clamp(-1.0, 1.0);
    let mid = (b.bids[0].price_ticks as f64 + b.asks[0].price_ticks as f64) * 0.5;
    let deviation = v.current - v.target;
    let lower = -v.max_short;
    let range = if deviation >= 0 {
        v.max_long as f64 - v.target as f64
    } else {
        v.target as f64 - lower as f64
    };
    let z = if range > 0.0 {
        (deviation as f64 / range).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let volatility = (s.volatility_ticks / c.volatility_scale_ticks).clamp(0.0, 1.0);
    let thin = (1.0 - s.liquidity_ratio).clamp(0.0, 1.0);
    let risk = c.volatility_spread_weight_ticks * volatility
        + c.liquidity_spread_weight_ticks * thin
        + c.adverse_spread_weight_ticks * adverse.clamp(0.0, 1.0);
    let half = (c.base_half_spread_ticks + risk + c.inventory_spread_weight_ticks * z.abs())
        .max(fee.to_f64().unwrap() * mid + c.min_edge_ticks as f64);
    let fair = mid + c.max_fair_shift_ticks * direction;
    let skew = c.max_inventory_skew_ticks * z;
    let reservation = fair - skew;
    let bid = ((reservation - half).floor() as i64).min(b.asks[0].price_ticks - 1);
    let ask = ((reservation + half).ceil() as i64).max(b.bids[0].price_ticks + 1);
    if bid <= 0 || ask <= bid || !half.is_finite() {
        return invalid(o);
    }
    let factor = c
        .min_risk_size_factor
        .max(1.0 / (1.0 + risk / c.base_half_spread_ticks));
    let mut buy = (c.base_quantity as f64 * factor * (1.0 - z)).floor() as i64;
    let mut sell = (c.base_quantity as f64 * factor * (1.0 + z)).floor() as i64;
    let own_buy = o[0].remaining();
    let own_sell = o[1].remaining();
    let bc = (v.max_long - v.current - (v.reserved_buy - own_buy).max(0)).max(0);
    let sc = (v.current - lower - (v.reserved_sell - own_sell).max(0)).max(0);
    let bf = free_quote + i.price(o[0].price) * i.quantity(own_buy);
    let sf = free_base + i.quantity(own_sell);
    let max = i.quantity_units(i.max_qty);
    buy = buy
        .min(bc)
        .min(i.quantity_units(i.max_qty.min(bf / i.price(bid))))
        .min(max)
        .max(0);
    sell = sell
        .min(sc)
        .min(i.quantity_units(i.max_qty.min(sf)))
        .min(max)
        .max(0);
    let valid = |price: i64, qty: i64| {
        qty > 0
            && i.price(price) >= i.min_price
            && i.price(price) <= i.max_price
            && i.quantity(qty) >= i.min_qty
            && i.quantity(qty) <= i.max_qty
            && i.price(price) * i.quantity(qty) >= i.min_notional
    };
    if !valid(bid, buy) {
        buy = 0;
    }
    if !valid(ask, sell) {
        sell = 0;
    }
    *p = Pricing {
        direction,
        fair,
        skew,
        reservation,
        half_spread: half,
    };
    let action = |order: Order, price: i64, qty: i64| {
        if order.active && matches!(order.status, Status::PendingNew | Status::PendingCancel) {
            Action::None
        } else if qty == 0 {
            if order.active {
                Action::Cancel
            } else {
                Action::None
            }
        } else if !order.active {
            Action::Place
        } else if (price - order.price).abs() >= c.minimum_replace_move_ticks
            || qty != order.remaining()
        {
            Action::Replace
        } else {
            Action::Keep
        }
    };
    let bp = if buy > 0 { bid } else { 0 };
    let ap = if sell > 0 { ask } else { 0 };
    Decision {
        bid: bp,
        bid_qty: buy,
        bid_action: action(o[0], bp, buy),
        ask: ap,
        ask_qty: sell,
        ask_action: action(o[1], ap, sell),
    }
}
