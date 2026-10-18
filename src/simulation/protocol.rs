//! Controlled-exchange JSON wire contracts.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Spec {
    pub(super) id: i64,
    pub(super) symbol: String,
    pub(super) tick: String,
    pub(super) step: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Manifest {
    pub(super) version: i32,
    pub(super) mode: String,
    pub(super) frames: usize,
    pub(super) warmup: usize,
    pub(super) fee: String,
    pub(super) instruments: Vec<Spec>,
    pub(super) assets: Vec<String>,
    pub(super) initial_free: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Command {
    pub(super) id: i64,
    pub(super) intent: i64,
    pub(super) instrument: usize,
    pub(super) buy: bool,
    pub(super) action: String,
    pub(super) order_id: i64,
    pub(super) price: i64,
    pub(super) quantity: i64,
    pub(super) event_time: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Balance {
    pub(super) asset: usize,
    pub(super) free: String,
    pub(super) locked: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Event {
    pub(super) sequence: i64,
    pub(super) command_id: i64,
    pub(super) intent: i64,
    pub(super) instrument: usize,
    pub(super) buy: bool,
    pub(super) order_id: i64,
    pub(super) kind: String,
    pub(super) status: u8,
    pub(super) filled: i64,
    pub(super) price: i64,
    pub(super) reason: String,
    pub(super) balances: Vec<Balance>,
    pub(super) server_ticks: i64,
}

#[derive(Default, Deserialize)]
pub(super) struct Packet {
    pub(super) kind: String,
    #[serde(default)]
    pub(super) events: Option<Vec<Event>>,
    pub(super) manifest: Option<Manifest>,
}
