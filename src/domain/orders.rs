//! Order lifecycle, quote decisions, and inventory limits.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    #[default]
    None,
    Place,
    Keep,
    Replace,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    #[default]
    PendingNew,
    PendingCancel,
    New,
    PartiallyFilled,
    Filled,
    Cancelled,
    Rejected,
    Expired,
}

impl Status {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        Ok(match s {
            "NEW" => Self::New,
            "PARTIALLY_FILLED" => Self::PartiallyFilled,
            "FILLED" => Self::Filled,
            "CANCELED" => Self::Cancelled,
            "REJECTED" => Self::Rejected,
            "EXPIRED" => Self::Expired,
            "PENDING_CANCEL" => Self::PendingCancel,
            _ => anyhow::bail!("unknown order status {s}"),
        })
    }

    pub fn active(self) -> bool {
        matches!(
            self,
            Self::PendingNew | Self::PendingCancel | Self::New | Self::PartiallyFilled
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Order {
    pub id: i64,
    pub price: i64,
    pub quantity: i64,
    pub filled: i64,
    pub status: Status,
    pub active: bool,
}

impl Order {
    pub fn remaining(self) -> i64 {
        if self.active {
            (self.quantity - self.filled).max(0)
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub bid: i64,
    pub bid_qty: i64,
    pub bid_action: Action,
    pub ask: i64,
    pub ask_qty: i64,
    pub ask_action: Action,
}

impl Decision {
    pub fn values(self, id: i64) -> [i64; 7] {
        [
            id,
            self.bid,
            self.bid_qty,
            self.bid_action as i64,
            self.ask,
            self.ask_qty,
            self.ask_action as i64,
        ]
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Inventory {
    pub current: i64,
    pub target: i64,
    pub reserved_buy: i64,
    pub reserved_sell: i64,
    pub max_long: i64,
    pub max_short: i64,
}
