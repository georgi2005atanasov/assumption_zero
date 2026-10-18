//! Live Binance adapters and PostgreSQL market-data recording.

mod account;
mod bootstrap;
mod capture;
mod connection;
mod endpoints;
mod postgres;
mod session;

pub use account::{AccountEvent, account_events};
pub use capture::capture;
pub use connection::{Socket, connect, required, sign, stream_url};
pub use postgres::{DEFAULT_PG_CONNECTION, pg_config};
pub use session::normal;

#[cfg(test)]
mod tests;
