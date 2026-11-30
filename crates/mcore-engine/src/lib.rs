//! Built-in DSP engine for immutable MCORE execution snapshots.
//!
//! This stage intentionally has no PipeWire or JACK adapter. The engine can be
//! exercised by a deterministic headless backend while keeping the eventual
//! audio callback free from file access, locks, parser work, and allocation.

#![forbid(unsafe_code)]

mod graph;
mod headless;
mod physics_runtime;
mod pulse;
mod sine;

pub use headless::{HeadlessBackend, HeadlessError, HeadlessReport};
pub use sine::{
    EngineConfigError, PreparedReset, ProcessError, ProcessReport, SineEngine, SnapshotSwapError,
};
