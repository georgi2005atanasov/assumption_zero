//! Market-data processing, quote decisions, and local execution adapters.
//!
//! `feed` validates and dispatches market messages; `runtime` owns mutable trading
//! state; `domain` contains books, signals, and pricing. `live` and `simulation`
//! provide external adapters, while `metrics` records benchmark observations.
//! Public module exports keep callers independent of the internal file layout.

pub mod domain;
pub mod feed;
pub mod live;
pub mod metrics;
pub mod runtime;
pub mod simulation;
pub mod state;
