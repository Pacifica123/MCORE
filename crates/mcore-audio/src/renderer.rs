use crate::reload::{ReloadBlockState, ReloadReceiver};
use mcore_capture::{CaptureProcessor, CapturedBus};
use mcore_engine::{PreparedReset, ProcessError, SineEngine};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// Bounded single-writer transport telemetry. Frame is the rendered cursor,
/// not the hardware DAC cursor. The UI never accesses the renderer itself.
pub struct TransportControl {
    paused: AtomicBool,
    frame: AtomicI64,
    blocks: AtomicU64,
    peak: AtomicU32,
    bus_peaks: [AtomicU32; mcore_scheduler::MAX_MIXER_BUSES],
    plugin_processed: AtomicU64,
    plugin_bypassed: AtomicU64,
    plugin_failed: AtomicU64,
}
impl Default for TransportControl {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            frame: AtomicI64::new(0),
            blocks: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            bus_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            plugin_processed: AtomicU64::new(0),
            plugin_bypassed: AtomicU64::new(0),
            plugin_failed: AtomicU64::new(0),
        }
    }
}
impl TransportControl {
    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }
    pub fn frame(&self) -> i64 {
        self.frame.load(Ordering::Acquire)
    }
    pub fn blocks(&self) -> u64 {
        self.blocks.load(Ordering::Acquire)
    }
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak.load(Ordering::Relaxed))
    }
    pub fn bus_peak(&self, index: usize) -> Option<f32> {
        self.bus_peaks
            .get(index)
            .map(|p| f32::from_bits(p.load(Ordering::Relaxed)))
    }
    pub fn plugin_counts(&self) -> (u64, u64, u64) {
        (
            self.plugin_processed.load(Ordering::Relaxed),
            self.plugin_bypassed.load(Ordering::Relaxed),
            self.plugin_failed.load(Ordering::Relaxed),
        )
    }
    fn record_plugins(&self, processed: u64, bypassed: u64, failed: u64) {
        self.plugin_processed
            .fetch_add(processed, Ordering::Relaxed);
        self.plugin_bypassed.fetch_add(bypassed, Ordering::Relaxed);
        self.plugin_failed.fetch_add(failed, Ordering::Relaxed);
    }
    fn record(&self, frame: i64, peak: f32, buses: &[f32]) {
        for (cell, value) in self.bus_peaks.iter().zip(buses) {
            cell.store(value.to_bits(), Ordering::Relaxed);
        }
        self.peak.store(peak.to_bits(), Ordering::Relaxed);
        self.frame.store(frame, Ordering::Release);
        self.blocks.fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackMode {
    Once,
    Loop,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RenderState {
    #[default]
    Playing,
    Finished,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RenderBlockReport {
    pub output_frames: usize,
    pub engine_frames: usize,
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
    pub last_reload_generation: u64,
    pub last_reload_frame: i64,
    pub state: RenderState,
}

pub struct RealtimeRenderer {
    engine: SineEngine,
    mode: PlaybackMode,
    end_frame: i64,
    finished: bool,
    reload: Option<ReloadReceiver>,
    capture: Option<CaptureProcessor>,
    control: Option<Arc<TransportControl>>,
    loop_point: Option<PreparedReset>,
}

impl RealtimeRenderer {
    pub fn new(engine: SineEngine, mode: PlaybackMode) -> Result<Self, RendererConfigError> {
        Self::from_parts(engine, mode, None, None)
    }

    pub fn with_reload(
        engine: SineEngine,
        mode: PlaybackMode,
        reload: ReloadReceiver,
    ) -> Result<Self, RendererConfigError> {
        Self::from_parts(engine, mode, Some(reload), None)
    }

    pub fn with_capture(
        engine: SineEngine,
        mode: PlaybackMode,
        capture: CaptureProcessor,
    ) -> Result<Self, RendererConfigError> {
        Self::from_parts(engine, mode, None, Some(capture))
    }

    fn from_parts(
        engine: SineEngine,
        mode: PlaybackMode,
        reload: Option<ReloadReceiver>,
        capture: Option<CaptureProcessor>,
    ) -> Result<Self, RendererConfigError> {
        if engine.requires_offline_physics() {
            return Err(RendererConfigError::PhysicsOfflineOnly);
        }
        let end_frame = engine
            .snapshot()
            .end_frame()
            .ok_or(RendererConfigError::EmptySnapshot)?;
        if end_frame <= 0 {
            return Err(RendererConfigError::EndsBeforeTransportEpoch);
        }
        Ok(Self {
            engine,
            mode,
            end_frame,
            finished: false,
            reload,
            capture,
            control: None,
            loop_point: None,
        })
    }

    /// A finite range with explicit reset semantics. Only available without hot-reload;
    /// callers prepare a replacement renderer off-thread for new revisions.
    pub fn controlled(
        mut engine: SineEngine,
        snapshot: Arc<mcore_scheduler::ExecutionSnapshot>,
        start: i64,
        end: i64,
        loop_start: Option<i64>,
        control: Arc<TransportControl>,
    ) -> Result<Self, String> {
        if start < 0
            || end <= start
            || snapshot.end_frame().is_none_or(|n| end > n)
            || loop_start.is_some_and(|p| p < 0 || p > start)
        {
            return Err("invalid playback interval".into());
        }
        let point = PreparedReset::new(snapshot.clone(), start, engine.maximum_voices())?;
        if !engine.reset_prepared(&point) {
            return Err("snapshot mismatch".into());
        }
        let loop_point = loop_start
            .map(|p| PreparedReset::new(snapshot, p, engine.maximum_voices()))
            .transpose()?;
        engine.enable_bus_meters();
        let mut renderer = Self::new(
            engine,
            if loop_point.is_some() {
                PlaybackMode::Loop
            } else {
                PlaybackMode::Once
            },
        )
        .map_err(|e| e.to_string())?;
        renderer.end_frame = end;
        renderer.loop_point = loop_point;
        renderer.control = Some(control);
        Ok(renderer)
    }
    /// Capture allocation is performed by the caller before playback starts.
    pub fn attach_capture(&mut self, capture: CaptureProcessor) {
        self.capture = Some(capture);
    }
    fn reset_loop(&mut self) {
        if let Some(point) = &self.loop_point {
            let ok = self.engine.reset_prepared(point);
            debug_assert!(ok);
        } else {
            self.engine.reset();
        }
    }
    fn paused(&self) -> bool {
        self.control.as_ref().is_some_and(|c| c.paused()) && !self.finished
    }
    fn telemetry(&self, peak: f32) {
        if let Some(c) = &self.control {
            c.record(self.frame(), peak, self.engine.bus_peaks());
        }
    }
    pub const fn mode(&self) -> PlaybackMode {
        self.mode
    }

    pub const fn state(&self) -> RenderState {
        if self.finished {
            RenderState::Finished
        } else {
            RenderState::Playing
        }
    }

    pub fn frame(&self) -> i64 {
        self.engine.frame()
    }

    pub fn output_channels(&self) -> usize {
        self.engine.output_channels()
    }

    pub fn output_channel_labels(&self) -> &'static [&'static str] {
        self.engine.output_channel_labels()
    }

    pub fn take_completed_capture(&mut self) -> Option<CapturedBus> {
        self.capture
            .as_mut()
            .and_then(CaptureProcessor::take_completed)
    }

    pub fn process_stereo(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<RenderBlockReport, ProcessError> {
        if left.len() != right.len() {
            return Err(ProcessError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }

        left.fill(0.0);
        right.fill(0.0);
        if self.control.is_some() {
            self.engine.clear_bus_meters();
        }
        if self.paused() {
            self.telemetry(0.0);
            return Ok(RenderBlockReport {
                output_frames: left.len(),
                ..Default::default()
            });
        }
        let mut offset = 0usize;
        let mut started_notes = 0u64;
        let mut stolen_voices = 0u64;
        let mut feedback_clamps = 0u64;
        let mut captured_frames = 0u64;
        let mut looped_capture_frames = 0u64;
        let mut completed_capture_loops = 0u64;
        let mut plugin_processed_nodes = 0u64;
        let mut plugin_bypassed_nodes = 0u64;
        let mut plugin_failed_nodes = 0u64;
        let mut completed_loops = 0u64;
        let mut reload_state = ReloadBlockState::default();

        if let Some(reload) = &mut self.reload {
            reload.begin_block(&self.engine);
        }

        while offset < left.len() {
            let applied = self.apply_reload_if_due()?;
            if applied.applied > 0 {
                reload_state.applied += applied.applied;
                reload_state.boundary_fallbacks += applied.boundary_fallbacks;
                reload_state.last_generation = applied.last_generation;
                reload_state.last_frame = applied.last_frame;
            }
            if self.finished {
                break;
            }

            if self.engine.frame() >= self.end_frame {
                match self.mode {
                    PlaybackMode::Once => {
                        self.finished = true;
                        break;
                    }
                    PlaybackMode::Loop => {
                        self.reset_loop();
                        if let Some(reload) = &mut self.reload {
                            reload.transport_reset(&self.engine);
                        }
                        completed_loops += 1;
                    }
                }
            }

            let remaining_to_end = self.end_frame.saturating_sub(self.engine.frame());
            let available = left.len() - offset;
            let engine_frames = match usize::try_from(remaining_to_end) {
                Ok(remaining) => available.min(remaining),
                Err(_) => available,
            };
            let engine_frames = self
                .reload
                .as_ref()
                .and_then(|reload| reload.frames_until_apply(self.engine.frame()))
                .map_or(engine_frames, |until_reload| {
                    engine_frames.min(until_reload)
                });
            if engine_frames == 0 {
                continue;
            }

            let end = offset + engine_frames;
            let report = if let Some(capture) = &mut self.capture {
                self.engine.process_block_with_capture(
                    &mut left[offset..end],
                    &mut right[offset..end],
                    capture,
                )?
            } else {
                self.engine
                    .process_block(&mut left[offset..end], &mut right[offset..end])?
            };
            started_notes += report.started_notes;
            stolen_voices += report.stolen_voices;
            feedback_clamps += report.feedback_clamps;
            captured_frames += report.captured_frames;
            looped_capture_frames += report.looped_capture_frames;
            completed_capture_loops += report.completed_capture_loops;
            plugin_processed_nodes += report.plugin_processed_nodes;
            plugin_bypassed_nodes += report.plugin_bypassed_nodes;
            plugin_failed_nodes += report.plugin_failed_nodes;
            offset = end;
        }

        if !self.finished && self.engine.frame() >= self.end_frame {
            match self.mode {
                PlaybackMode::Once => self.finished = true,
                PlaybackMode::Loop => {
                    self.reset_loop();
                    if let Some(reload) = &mut self.reload {
                        reload.transport_reset(&self.engine);
                    }
                    completed_loops += 1;
                }
            }
        }

        if let Some(c) = &self.control {
            c.record_plugins(
                plugin_processed_nodes,
                plugin_bypassed_nodes,
                plugin_failed_nodes,
            );
        }
        if self.control.is_some() {
            self.telemetry(
                left.iter()
                    .chain(right.iter())
                    .fold(0.0_f32, |p, x| p.max(x.abs())),
            );
        }
        Ok(RenderBlockReport {
            output_frames: left.len(),
            engine_frames: offset,
            started_notes,
            stolen_voices,
            feedback_clamps,
            captured_frames,
            looped_capture_frames,
            completed_capture_loops,
            plugin_processed_nodes,
            plugin_bypassed_nodes,
            plugin_failed_nodes,
            completed_loops,
            applied_reloads: reload_state.applied,
            boundary_fallbacks: reload_state.boundary_fallbacks,
            last_reload_generation: reload_state.last_generation,
            last_reload_frame: reload_state.last_frame,
            state: self.state(),
        })
    }

    pub fn process_interleaved(
        &mut self,
        output: &mut [f32],
    ) -> Result<RenderBlockReport, ProcessError> {
        let channels = self.output_channels();
        if output.len() % channels != 0 {
            return Err(ProcessError::InterleavedLengthMismatch {
                samples: output.len(),
                channels,
            });
        }

        output.fill(0.0);
        let output_frames = output.len() / channels;
        if self.control.is_some() {
            self.engine.clear_bus_meters();
        }
        if self.paused() {
            self.telemetry(0.0);
            return Ok(RenderBlockReport {
                output_frames,
                ..Default::default()
            });
        }
        let mut offset = 0usize;
        let mut started_notes = 0u64;
        let mut stolen_voices = 0u64;
        let mut feedback_clamps = 0u64;
        let mut captured_frames = 0u64;
        let mut looped_capture_frames = 0u64;
        let mut completed_capture_loops = 0u64;
        let mut plugin_processed_nodes = 0u64;
        let mut plugin_bypassed_nodes = 0u64;
        let mut plugin_failed_nodes = 0u64;
        let mut completed_loops = 0u64;
        let mut reload_state = ReloadBlockState::default();

        if let Some(reload) = &mut self.reload {
            reload.begin_block(&self.engine);
        }

        while offset < output_frames {
            let applied = self.apply_reload_if_due()?;
            if applied.applied > 0 {
                reload_state.applied += applied.applied;
                reload_state.boundary_fallbacks += applied.boundary_fallbacks;
                reload_state.last_generation = applied.last_generation;
                reload_state.last_frame = applied.last_frame;
            }
            if self.finished {
                break;
            }

            if self.engine.frame() >= self.end_frame {
                match self.mode {
                    PlaybackMode::Once => {
                        self.finished = true;
                        break;
                    }
                    PlaybackMode::Loop => {
                        self.reset_loop();
                        if let Some(reload) = &mut self.reload {
                            reload.transport_reset(&self.engine);
                        }
                        completed_loops += 1;
                    }
                }
            }

            let remaining_to_end = self.end_frame.saturating_sub(self.engine.frame());
            let available = output_frames - offset;
            let engine_frames = match usize::try_from(remaining_to_end) {
                Ok(remaining) => available.min(remaining),
                Err(_) => available,
            };
            let engine_frames = self
                .reload
                .as_ref()
                .and_then(|reload| reload.frames_until_apply(self.engine.frame()))
                .map_or(engine_frames, |until_reload| {
                    engine_frames.min(until_reload)
                });
            if engine_frames == 0 {
                continue;
            }

            let end = offset + engine_frames;
            let sample_start = offset * channels;
            let sample_end = end * channels;
            let report = if let Some(capture) = &mut self.capture {
                self.engine.process_interleaved_with_capture(
                    &mut output[sample_start..sample_end],
                    capture,
                )?
            } else {
                self.engine
                    .process_interleaved(&mut output[sample_start..sample_end])?
            };
            started_notes += report.started_notes;
            stolen_voices += report.stolen_voices;
            feedback_clamps += report.feedback_clamps;
            captured_frames += report.captured_frames;
            looped_capture_frames += report.looped_capture_frames;
            completed_capture_loops += report.completed_capture_loops;
            plugin_processed_nodes += report.plugin_processed_nodes;
            plugin_bypassed_nodes += report.plugin_bypassed_nodes;
            plugin_failed_nodes += report.plugin_failed_nodes;
            offset = end;
        }

        if !self.finished && self.engine.frame() >= self.end_frame {
            match self.mode {
                PlaybackMode::Once => self.finished = true,
                PlaybackMode::Loop => {
                    self.reset_loop();
                    if let Some(reload) = &mut self.reload {
                        reload.transport_reset(&self.engine);
                    }
                    completed_loops += 1;
                }
            }
        }

        if let Some(c) = &self.control {
            c.record_plugins(
                plugin_processed_nodes,
                plugin_bypassed_nodes,
                plugin_failed_nodes,
            );
        }
        if self.control.is_some() {
            self.telemetry(output.iter().fold(0.0_f32, |p, x| p.max(x.abs())));
        }
        Ok(RenderBlockReport {
            output_frames,
            engine_frames: offset,
            started_notes,
            stolen_voices,
            feedback_clamps,
            captured_frames,
            looped_capture_frames,
            completed_capture_loops,
            plugin_processed_nodes,
            plugin_bypassed_nodes,
            plugin_failed_nodes,
            completed_loops,
            applied_reloads: reload_state.applied,
            boundary_fallbacks: reload_state.boundary_fallbacks,
            last_reload_generation: reload_state.last_generation,
            last_reload_frame: reload_state.last_frame,
            state: self.state(),
        })
    }

    fn apply_reload_if_due(&mut self) -> Result<ReloadBlockState, ProcessError> {
        let Some(reload) = &mut self.reload else {
            return Ok(ReloadBlockState::default());
        };
        let state = reload.apply_if_due(&mut self.engine)?;
        if state.applied > 0 {
            self.end_frame = self
                .engine
                .snapshot()
                .end_frame()
                .expect("prepared reloads cannot be empty");
            self.finished = false;
        }
        Ok(state)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererConfigError {
    PhysicsOfflineOnly,
    EmptySnapshot,
    EndsBeforeTransportEpoch,
}

impl std::fmt::Display for RendererConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PhysicsOfflineOnly => write!(formatter, "PH5 requires offline rendering"),
            Self::EmptySnapshot => write!(formatter, "cannot play an empty execution snapshot"),
            Self::EndsBeforeTransportEpoch => {
                write!(formatter, "execution snapshot ends before frame zero")
            }
        }
    }
}

impl std::error::Error for RendererConfigError {}

#[cfg(test)]
mod tests {
    use super::{PlaybackMode, RealtimeRenderer, RenderState};
    use crate::{PreparedReload, ReloadBoundary, reload_channel};
    use mcore_capture::{CaptureConfig, CaptureProcessor};
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_engine::SineEngine;
    use mcore_scheduler::{SampleRate, prepare_snapshot, prepare_snapshot_with_spatial};
    use mcore_spatial::SpatialScene;
    use std::sync::Arc;

    fn document_with_duration(duration: Rational) -> ProjectDocument {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:test").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:renderer-test").expect("valid id"),
                "Renderer test",
                1,
            ),
            clocks: vec![Clock::new(
                clock_id.clone(),
                Tempo::new(Rational::from_integer(60)).expect("positive tempo"),
                Meter::new(4, 4).expect("valid meter"),
                None,
            )],
            tunings: vec![
                Tuning::equal_division(
                    tuning_id.clone(),
                    12,
                    Rational::from_integer(1200),
                    TuningReference::new(
                        0,
                        Frequency::from_hertz(440).expect("positive frequency"),
                    ),
                )
                .expect("valid tuning"),
            ],
            audio_assets: vec![],
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            sends: vec![],
            automation: vec![],
            tracks: vec![Track::new(
                TrackId::parse("track:test").expect("valid id"),
                clock_id.clone(),
                instrument_id,
                bus_id,
                vec![NoteEvent::new(
                    EventId::parse("event:one").expect("valid id"),
                    MusicalTime::new(clock_id, Rational::ZERO, TimeUnit::Beats),
                    MusicalDuration::new(duration, TimeUnit::Beats).expect("positive duration"),
                    Pitch::Degree {
                        tuning: tuning_id,
                        degree: 0,
                    },
                    UnitValue::new(Rational::ONE).expect("unit velocity"),
                    BipolarValue::new(Rational::ZERO).expect("center pan"),
                )],
            )],
            arrangement: None,
        }
    }

    #[test]
    fn controlled_range_pause_resume_and_exact_loop() {
        let document = document_with_duration(Rational::new(1, 100).unwrap());
        let snapshot =
            Arc::new(prepare_snapshot(&document, SampleRate::new(1000).unwrap()).unwrap());
        let engine = SineEngine::new(snapshot.clone(), 4).unwrap();
        let control = Arc::new(super::TransportControl::default());
        let mut r =
            RealtimeRenderer::controlled(engine, snapshot, 2, 7, Some(2), control.clone()).unwrap();
        let mut left = [0.0; 12];
        let mut right = [0.0; 12];
        let report = r.process_stereo(&mut left, &mut right).unwrap();
        assert_eq!(report.engine_frames, 12);
        assert_eq!(report.completed_loops, 2);
        assert_eq!(control.frame(), 4);
        control.pause(true);
        let mut interleaved = [1.0; 8];
        assert_eq!(
            r.process_interleaved(&mut interleaved)
                .unwrap()
                .engine_frames,
            0
        );
        assert_eq!(interleaved, [0.0; 8]);
        assert_eq!(control.frame(), 4);
        assert_eq!(control.peak(), 0.0);
        control.pause(false);
        assert_eq!(
            r.process_interleaved(&mut [0.0; 6])
                .unwrap()
                .completed_loops,
            1
        );
        assert_eq!(control.frame(), 2);
        assert_eq!(control.blocks(), 3);
    }

    #[test]
    fn controlled_once_stops_at_range_boundary() {
        let document = document_with_duration(Rational::new(1, 100).unwrap());
        let snapshot =
            Arc::new(prepare_snapshot(&document, SampleRate::new(1000).unwrap()).unwrap());
        let engine = SineEngine::new(snapshot.clone(), 4).unwrap();
        let control = Arc::new(super::TransportControl::default());
        let mut r =
            RealtimeRenderer::controlled(engine, snapshot, 3, 8, None, control.clone()).unwrap();
        let mut samples = [1.0; 14];
        let report = r.process_interleaved(&mut samples).unwrap();
        assert_eq!(report.state, RenderState::Finished);
        assert_eq!(report.engine_frames, 5);
        assert_eq!(control.frame(), 8);
        assert_eq!(&samples[10..], &[0.0; 4]);
    }

    #[test]
    fn physics_cannot_enter_realtime_renderer() {
        let mut document = document_with_duration(Rational::ONE);
        let id = document.instruments[0].id().clone();
        document.instruments[0] = Instrument::new(id, InstrumentKind::BuiltinPhysics);
        let snapshot =
            Arc::new(prepare_snapshot(&document, SampleRate::new(48000).unwrap()).unwrap());
        assert!(matches!(
            SineEngine::new(Arc::clone(&snapshot), 4),
            Err(mcore_engine::EngineConfigError::PhysicsOfflineOnly)
        ));
        let mut engine = SineEngine::new_offline(Arc::clone(&snapshot), 4).unwrap();
        assert!(matches!(
            engine.replace_snapshot(snapshot),
            Err(mcore_engine::SnapshotSwapError::PhysicsSnapshotUnsupported)
        ));
        assert!(matches!(
            RealtimeRenderer::new(engine, PlaybackMode::Once),
            Err(super::RendererConfigError::PhysicsOfflineOnly)
        ));
    }

    fn engine_with_duration(duration: Rational) -> SineEngine {
        let document = document_with_duration(duration);
        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(1_000).expect("valid sample rate"),
        )
        .expect("document schedules");
        SineEngine::new(Arc::new(snapshot), 4).expect("engine")
    }

    fn renderer(mode: PlaybackMode) -> RealtimeRenderer {
        let engine = engine_with_duration(Rational::new(1, 100).expect("valid test duration"));
        RealtimeRenderer::new(engine, mode).expect("renderer")
    }

    #[test]
    fn once_mode_zero_fills_the_tail_of_the_last_block() {
        let mut renderer = renderer(PlaybackMode::Once);
        let mut left = [1.0; 16];
        let mut right = [1.0; 16];

        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("render succeeds");

        assert_eq!(report.engine_frames, 10);
        assert_eq!(report.state, RenderState::Finished);
        assert!(left[10..].iter().all(|sample| *sample == 0.0));
        assert!(right[10..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn realtime_renderer_accepts_foa_interleaved_output() {
        let document = document_with_duration(Rational::new(1, 100).expect("duration"));
        let scene = SpatialScene::parse(
            "decoder ambisonic-foa\nsource center bus:master azimuth=0 elevation=0 gain=1\n",
        )
        .expect("valid spatial scene");
        let snapshot = prepare_snapshot_with_spatial(
            &document,
            SampleRate::new(1_000).expect("sample rate"),
            16,
            scene,
        )
        .expect("spatial snapshot");
        let engine = SineEngine::new(Arc::new(snapshot), 4).expect("engine");
        let mut renderer = RealtimeRenderer::new(engine, PlaybackMode::Once).expect("renderer");
        let mut output = [0.0; 64];

        let report = renderer
            .process_interleaved(&mut output)
            .expect("FOA block renders");

        assert_eq!(renderer.output_channels(), 4);
        assert_eq!(renderer.output_channel_labels(), &["W", "Y", "Z", "X"]);
        assert_eq!(report.output_frames, 16);
        assert_eq!(report.engine_frames, 10);
        assert!(output[..40].iter().any(|sample| *sample != 0.0));
        assert!(output[40..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn loop_mode_can_cross_more_than_one_transport_epoch_per_block() {
        let mut renderer = renderer(PlaybackMode::Loop);
        let mut left = [0.0; 25];
        let mut right = [0.0; 25];

        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("render succeeds");

        assert_eq!(report.engine_frames, 25);
        assert_eq!(report.completed_loops, 2);
        assert_eq!(report.state, RenderState::Playing);
        assert_eq!(renderer.frame(), 5);
    }

    #[test]
    fn completed_bus_capture_joins_the_return_bus_without_file_io() {
        let engine = engine_with_duration(Rational::new(1, 100).expect("duration"));
        let bus = BusId::parse("bus:master").expect("bus");
        let config =
            CaptureConfig::new(bus.clone(), 0, bus, 0, 1_000, 10, 1).expect("capture config");
        let mut renderer = RealtimeRenderer::with_capture(
            engine,
            PlaybackMode::Loop,
            CaptureProcessor::new(config),
        )
        .expect("renderer");
        let mut left = [0.0; 25];
        let mut right = [0.0; 25];

        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("capture render");

        assert_eq!(report.captured_frames, 10);
        assert_eq!(report.looped_capture_frames, 15);
        assert_eq!(report.completed_capture_loops, 1);
        for index in 0..10 {
            assert!((left[index + 10] - 2.0 * left[index]).abs() < 1e-6);
            assert!((right[index + 10] - 2.0 * right[index]).abs() < 1e-6);
        }
        let captured = renderer.take_completed_capture().expect("captured bus");
        assert_eq!(captured.frames().len(), 10);
    }

    #[test]
    fn next_block_reload_is_applied_and_retired_outside_the_renderer() {
        let engine = engine_with_duration(Rational::from_integer(2));
        let replacement = Arc::new(
            engine_with_duration(Rational::from_integer(3))
                .snapshot()
                .clone(),
        );
        let (mut publisher, receiver) = reload_channel();
        publisher
            .try_publish(
                PreparedReload::new(1, replacement, ReloadBoundary::NextBlock)
                    .expect("valid reload"),
            )
            .expect("single slot is free");
        let mut renderer =
            RealtimeRenderer::with_reload(engine, PlaybackMode::Loop, receiver).expect("renderer");
        let mut left = [0.0; 64];
        let mut right = [0.0; 64];

        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("reload block renders");
        let retired = publisher.poll_applied().expect("old snapshot is returned");

        assert_eq!(report.applied_reloads, 1);
        assert_eq!(report.last_reload_generation, 1);
        assert_eq!(report.last_reload_frame, 0);
        assert_eq!(retired.generation(), 1);
        assert_eq!(retired.frame(), 0);
        assert!(!retired.used_boundary_fallback());
    }

    #[test]
    fn beat_reload_splits_a_block_at_the_exact_sample_boundary() {
        let mut engine = engine_with_duration(Rational::from_integer(2));
        let replacement = Arc::new(
            engine_with_duration(Rational::from_integer(3))
                .snapshot()
                .clone(),
        );
        let mut lead_left = vec![0.0; 750];
        let mut lead_right = vec![0.0; 750];
        engine
            .process_block(&mut lead_left, &mut lead_right)
            .expect("lead-in renders");

        let (mut publisher, receiver) = reload_channel();
        publisher
            .try_publish(
                PreparedReload::new(
                    7,
                    replacement,
                    ReloadBoundary::NextBeat(ClockId::parse("clock:main").expect("valid clock id")),
                )
                .expect("valid reload"),
            )
            .expect("single slot is free");
        let mut renderer =
            RealtimeRenderer::with_reload(engine, PlaybackMode::Loop, receiver).expect("renderer");
        let mut left = vec![0.0; 500];
        let mut right = vec![0.0; 500];

        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("cross-boundary block renders");
        let retired = publisher.poll_applied().expect("old snapshot is returned");

        assert_eq!(report.engine_frames, 500);
        assert_eq!(report.applied_reloads, 1);
        assert_eq!(report.last_reload_generation, 7);
        assert_eq!(report.last_reload_frame, 1_000);
        assert_eq!(retired.frame(), 1_000);
        assert_eq!(renderer.frame(), 1_250);
    }
}
