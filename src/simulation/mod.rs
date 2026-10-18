//! Local controlled exchange client. Trading state has one owner; socket tasks only queue data.

mod protocol;
mod report;
mod session;
mod trader;
mod transport;

pub use session::run;

#[cfg(test)]
mod tests;
