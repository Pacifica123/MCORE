//! Offline rendering for immutable MCORE execution snapshots.
//!
//! This crate deliberately reuses [`mcore_engine::SineEngine`]. It does not
//! maintain a second, simplified synthesis path for file export. WAV bytes are
//! streamed to a temporary file in the destination directory and published
//! only after the whole render succeeds.

#![forbid(unsafe_code)]

mod wav;

pub use wav::{
    RenderReport, WavEncoding, WavRenderError, WavRenderOptions, render_snapshot_to_wav,
};
