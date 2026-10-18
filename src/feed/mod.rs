//! SBE validation and dispatch into the market-processing runtime.

mod processor;
mod sbe;

pub use processor::{Feed, text_message};
pub use sbe::{Layout, validate};
