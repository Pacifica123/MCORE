//! Realtime output boundary for MCORE.
//!
//! The crate owns transport and Linux output adapters. Project loading,
//! parsing, scheduling, and detailed diagnostics stay outside the audio
//! callback. A backend receives an already prepared [`RealtimeRenderer`].

#![forbid(unsafe_code)]

#[cfg(feature = "jack-backend")]
mod jack_backend;
mod pipewire_backend;
mod reload;
mod renderer;

pub use mcore_capture::{CaptureConfig, CaptureProcessor, CapturedBus};
pub use reload::{
    AppliedReload, PreparedReload, ReloadBoundary, ReloadConfigError, ReloadPublisher,
    ReloadReceiver, reload_channel,
};
pub use renderer::{
    PlaybackMode, RealtimeRenderer, RenderBlockReport, RenderState, RendererConfigError,
    TransportControl,
};

#[cfg(feature = "jack-backend")]
use jack_backend::JackBackend;
use mcore_engine::ProcessError;
use pipewire_backend::PipeWireBackend;
use std::error::Error;
use std::fmt;
use std::io;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_BLOCK_FRAMES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendKind {
    Auto,
    PipeWire,
    Jack,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => write!(formatter, "auto"),
            Self::PipeWire => write!(formatter, "pipewire"),
            Self::Jack => write!(formatter, "jack"),
        }
    }
}

impl FromStr for BackendKind {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "auto" => Ok(Self::Auto),
            "pipewire" => Ok(Self::PipeWire),
            "jack" => Ok(Self::Jack),
            other => Err(format!(
                "unknown audio backend {other:?}; expected auto, pipewire, or jack"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputRequest {
    pub backend: BackendKind,
    pub sample_rate: Option<u32>,
    pub block_frames: Option<usize>,
}

impl OutputRequest {
    pub fn new(
        backend: BackendKind,
        sample_rate: Option<u32>,
        block_frames: Option<usize>,
    ) -> Result<Self, AudioError> {
        if sample_rate == Some(0) {
            return Err(AudioError::InvalidConfiguration(
                "sample rate must be positive".to_owned(),
            ));
        }
        if block_frames == Some(0) {
            return Err(AudioError::InvalidConfiguration(
                "block size must be positive".to_owned(),
            ));
        }
        Ok(Self {
            backend,
            sample_rate,
            block_frames,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputDescriptor {
    pub backend: BackendKind,
    pub implementation: &'static str,
    pub sample_rate: u32,
    pub block_frames: usize,
}

pub trait OutputBackend {
    fn descriptor(&self) -> OutputDescriptor;

    fn play(
        self: Box<Self>,
        renderer: RealtimeRenderer,
        stop: StopToken,
    ) -> Result<PlaybackReport, AudioError>;
}

pub fn open_output(request: OutputRequest) -> Result<Box<dyn OutputBackend>, AudioError> {
    match request.backend {
        BackendKind::PipeWire => PipeWireBackend::open(request)
            .map(|backend| Box::new(backend) as Box<dyn OutputBackend>),
        BackendKind::Jack => open_jack(request),
        BackendKind::Auto => match PipeWireBackend::open(request) {
            Ok(backend) => Ok(Box::new(backend)),
            Err(pipewire_error) => match open_jack(request) {
                Ok(backend) => Ok(backend),
                Err(jack_error) => Err(AudioError::AutoSelectionFailed {
                    pipewire: pipewire_error.to_string(),
                    jack: jack_error.to_string(),
                }),
            },
        },
    }
}

#[cfg(feature = "jack-backend")]
fn open_jack(request: OutputRequest) -> Result<Box<dyn OutputBackend>, AudioError> {
    JackBackend::open(request).map(|backend| Box::new(backend) as Box<dyn OutputBackend>)
}

#[cfg(not(feature = "jack-backend"))]
fn open_jack(_: OutputRequest) -> Result<Box<dyn OutputBackend>, AudioError> {
    Err(AudioError::BackendUnavailable {
        backend: BackendKind::Jack,
        reason: "this build omits JACK; rebuild mcore-cli with --features jack-backend".to_owned(),
    })
}

#[derive(Clone, Default)]
pub struct StopToken {
    requested: Arc<AtomicBool>,
}

impl StopToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_stop(&self) {
        self.requested.store(true, Ordering::Release);
    }

    pub fn is_stop_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RealtimeCounterSnapshot {
    pub blocks: u64,
    pub output_frames: u64,
    pub engine_frames: u64,
    pub underruns: u64,
    pub process_errors: u64,
    pub started_notes: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub captured_frames: u64,
    pub looped_capture_frames: u64,
    pub completed_capture_loops: u64,
    pub plugin_processed_nodes: u64,
    pub plugin_bypassed_nodes: u64,
    pub plugin_failed_nodes: u64,
    pub completed_loops: u64,
    pub applied_reloads: u64,
    pub boundary_fallbacks: u64,
}

#[derive(Debug, Default)]
pub(crate) struct RealtimeCounters {
    blocks: AtomicU64,
    output_frames: AtomicU64,
    engine_frames: AtomicU64,
    underruns: AtomicU64,
    process_errors: AtomicU64,
    started_notes: AtomicU64,
    stolen_voices: AtomicU64,
    feedback_clamps: AtomicU64,
    captured_frames: AtomicU64,
    looped_capture_frames: AtomicU64,
    completed_capture_loops: AtomicU64,
    plugin_processed_nodes: AtomicU64,
    plugin_bypassed_nodes: AtomicU64,
    plugin_failed_nodes: AtomicU64,
    completed_loops: AtomicU64,
    applied_reloads: AtomicU64,
    boundary_fallbacks: AtomicU64,
}

impl RealtimeCounters {
    pub(crate) fn record_block(&self, report: RenderBlockReport) {
        self.blocks.fetch_add(1, Ordering::Relaxed);
        self.output_frames
            .fetch_add(report.output_frames as u64, Ordering::Relaxed);
        self.engine_frames
            .fetch_add(report.engine_frames as u64, Ordering::Relaxed);
        self.started_notes
            .fetch_add(report.started_notes, Ordering::Relaxed);
        self.stolen_voices
            .fetch_add(report.stolen_voices, Ordering::Relaxed);
        self.feedback_clamps
            .fetch_add(report.feedback_clamps, Ordering::Relaxed);
        self.captured_frames
            .fetch_add(report.captured_frames, Ordering::Relaxed);
        self.looped_capture_frames
            .fetch_add(report.looped_capture_frames, Ordering::Relaxed);
        self.completed_capture_loops
            .fetch_add(report.completed_capture_loops, Ordering::Relaxed);
        self.plugin_processed_nodes
            .fetch_add(report.plugin_processed_nodes, Ordering::Relaxed);
        self.plugin_bypassed_nodes
            .fetch_add(report.plugin_bypassed_nodes, Ordering::Relaxed);
        self.plugin_failed_nodes
            .fetch_add(report.plugin_failed_nodes, Ordering::Relaxed);
        self.completed_loops
            .fetch_add(report.completed_loops, Ordering::Relaxed);
        self.applied_reloads
            .fetch_add(report.applied_reloads, Ordering::Relaxed);
        self.boundary_fallbacks
            .fetch_add(report.boundary_fallbacks, Ordering::Relaxed);
    }

    pub(crate) fn record_underrun(&self) {
        self.underruns.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(feature = "jack-backend")]
    pub(crate) fn block_count(&self) -> u64 {
        self.blocks.load(Ordering::Relaxed)
    }

    #[cfg(feature = "jack-backend")]
    pub(crate) fn record_process_error(&self) {
        self.process_errors.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self) -> RealtimeCounterSnapshot {
        RealtimeCounterSnapshot {
            blocks: self.blocks.load(Ordering::Relaxed),
            output_frames: self.output_frames.load(Ordering::Relaxed),
            engine_frames: self.engine_frames.load(Ordering::Relaxed),
            underruns: self.underruns.load(Ordering::Relaxed),
            process_errors: self.process_errors.load(Ordering::Relaxed),
            started_notes: self.started_notes.load(Ordering::Relaxed),
            stolen_voices: self.stolen_voices.load(Ordering::Relaxed),
            feedback_clamps: self.feedback_clamps.load(Ordering::Relaxed),
            captured_frames: self.captured_frames.load(Ordering::Relaxed),
            looped_capture_frames: self.looped_capture_frames.load(Ordering::Relaxed),
            completed_capture_loops: self.completed_capture_loops.load(Ordering::Relaxed),
            plugin_processed_nodes: self.plugin_processed_nodes.load(Ordering::Relaxed),
            plugin_bypassed_nodes: self.plugin_bypassed_nodes.load(Ordering::Relaxed),
            plugin_failed_nodes: self.plugin_failed_nodes.load(Ordering::Relaxed),
            completed_loops: self.completed_loops.load(Ordering::Relaxed),
            applied_reloads: self.applied_reloads.load(Ordering::Relaxed),
            boundary_fallbacks: self.boundary_fallbacks.load(Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackReport {
    pub output: OutputDescriptor,
    pub counters: RealtimeCounterSnapshot,
    pub stopped: bool,
    pub captured: Option<CapturedBus>,
}

#[derive(Debug)]
pub enum AudioError {
    InvalidConfiguration(String),
    BackendUnavailable {
        backend: BackendKind,
        reason: String,
    },
    AutoSelectionFailed {
        pipewire: String,
        jack: String,
    },
    GeometryMismatch {
        backend: BackendKind,
        parameter: &'static str,
        requested: u64,
        actual: u64,
    },
    UnsupportedOutputChannels {
        backend: BackendKind,
        channels: usize,
    },
    Io {
        action: &'static str,
        source: io::Error,
    },
    BackendFailed {
        backend: BackendKind,
        reason: String,
    },
    Process(ProcessError),
}

impl fmt::Display for AudioError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration(reason) => write!(formatter, "{reason}"),
            Self::BackendUnavailable { backend, reason } => {
                write!(formatter, "{backend} backend is unavailable: {reason}")
            }
            Self::AutoSelectionFailed { pipewire, jack } => write!(
                formatter,
                "no realtime output backend is available; PipeWire: {pipewire}; JACK: {jack}"
            ),
            Self::GeometryMismatch {
                backend,
                parameter,
                requested,
                actual,
            } => write!(
                formatter,
                "{backend} {parameter} mismatch: requested {requested}, server provides {actual}"
            ),
            Self::UnsupportedOutputChannels { backend, channels } => write!(
                formatter,
                "{backend} backend does not support the selected {channels}-channel spatial decoder"
            ),
            Self::Io { action, source } => write!(formatter, "{action}: {source}"),
            Self::BackendFailed { backend, reason } => {
                write!(formatter, "{backend} backend failed: {reason}")
            }
            Self::Process(error) => error.fmt(formatter),
        }
    }
}

impl Error for AudioError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Process(error) => Some(error),
            Self::InvalidConfiguration(_)
            | Self::BackendUnavailable { .. }
            | Self::AutoSelectionFailed { .. }
            | Self::GeometryMismatch { .. }
            | Self::UnsupportedOutputChannels { .. }
            | Self::BackendFailed { .. } => None,
        }
    }
}

impl From<ProcessError> for AudioError {
    fn from(error: ProcessError) -> Self {
        Self::Process(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{BackendKind, OutputRequest};
    use std::str::FromStr;

    #[test]
    fn backend_names_are_strict() {
        assert_eq!(BackendKind::from_str("pipewire"), Ok(BackendKind::PipeWire));
        assert_eq!(BackendKind::from_str("jack"), Ok(BackendKind::Jack));
        assert!(BackendKind::from_str("alsa").is_err());
    }

    #[test]
    fn request_rejects_zero_geometry() {
        assert!(OutputRequest::new(BackendKind::Auto, Some(0), None).is_err());
        assert!(OutputRequest::new(BackendKind::Auto, None, Some(0)).is_err());
    }
}
