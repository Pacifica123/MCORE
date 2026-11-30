//! Offline rendering for immutable MCORE execution snapshots.
//!
//! This crate deliberately reuses [`mcore_engine::SineEngine`]. It does not
//! maintain a second, simplified synthesis path for file export. WAV bytes are
//! streamed to a temporary file in the destination directory and published
//! only after the whole render succeeds.

#![forbid(unsafe_code)]

mod analysis;
mod assertions;
pub use assertions::{Assertion, parse_assertions};
mod wav;
pub use analysis::{AudioAnalysis, analyze_snapshot};

pub use wav::{
    RenderReport, WavEncoding, WavRenderError, WavRenderOptions, render_snapshot_to_wav,
    render_snapshot_to_wav_controlled,
};
