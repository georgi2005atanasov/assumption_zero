//! Benchmark instrumentation and canonical state hashing.

mod allocation;
mod benchmark;
mod clock;
mod hash;
pub(crate) mod memory;
pub(crate) use clock::cpu;

pub use allocation::{CountingAllocator, allocated, track_allocations};
pub use benchmark::{Benchmark, Frame, Latency};
pub use clock::ticks;
pub use hash::{OFFSET, final_state, mix};

pub(crate) mod scheduling;
