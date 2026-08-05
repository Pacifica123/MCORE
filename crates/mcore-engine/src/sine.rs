use mcore_capture::CaptureProcessor;
use mcore_domain::InstrumentKind;
use mcore_mixer::{MixerConfigError, MixerRuntime, StereoFrame};
use mcore_plugin::{PluginGraphRuntime, PluginRuntimeConfigError};
use mcore_scheduler::ExecutionSnapshot;
use std::error::Error;
use std::f64::consts::TAU;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct Voice {
    active: bool,
    note_index: usize,
    end_frame: i64,
    phase: f64,
    phase_step: f64,
    source: VoiceSource,
    bus_index: usize,
    left_gain: f32,
    right_gain: f32,
}

#[derive(Clone, Copy, Debug)]
enum VoiceSource {
    Sine,
    Sample { asset_index: usize, position: usize },
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            note_index: 0,
            end_frame: 0,
            phase: 0.0,
            phase_step: 0.0,
            source: VoiceSource::Sine,
            bus_index: 0,
            left_gain: 0.0,
            right_gain: 0.0,
        }
    }
}

pub struct SineEngine {
    snapshot: Arc<ExecutionSnapshot>,
    voices: Vec<Voice>,
    mixer: MixerRuntime,
    plugins: PluginGraphRuntime,
    next_note: usize,
    frame: i64,
    stolen_voices: u64,
}

impl SineEngine {
    pub fn new(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
    ) -> Result<Self, EngineConfigError> {
        Self::new_with_plugin_mode(snapshot, maximum_voices, false)
    }

    pub fn new_offline(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
    ) -> Result<Self, EngineConfigError> {
        Self::new_with_plugin_mode(snapshot, maximum_voices, true)
    }

    fn new_with_plugin_mode(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
        offline_plugins: bool,
    ) -> Result<Self, EngineConfigError> {
        if maximum_voices == 0 {
            return Err(EngineConfigError::ZeroVoices);
        }

        let mixer = MixerRuntime::new(snapshot.mixer()).map_err(EngineConfigError::Mixer)?;
        let plugins = if offline_plugins {
            PluginGraphRuntime::new_offline(
                snapshot.plugins(),
                snapshot.sample_rate().get(),
                snapshot.block_frames(),
            )
        } else {
            PluginGraphRuntime::new(
                snapshot.plugins(),
                snapshot.sample_rate().get(),
                snapshot.block_frames(),
            )
        }
        .map_err(EngineConfigError::Plugins)?;
        let mut engine = Self {
            snapshot,
            voices: vec![Voice::default(); maximum_voices],
            mixer,
            plugins,
            next_note: 0,
            frame: 0,
            stolen_voices: 0,
        };
        engine.prepare_transport_epoch();
        Ok(engine)
    }

    pub fn snapshot(&self) -> &ExecutionSnapshot {
        &self.snapshot
    }

    pub const fn frame(&self) -> i64 {
        self.frame
    }

    pub fn maximum_voices(&self) -> usize {
        self.voices.len()
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|voice| voice.active).count()
    }

    pub const fn stolen_voices(&self) -> u64 {
        self.stolen_voices
    }

    pub fn replace_snapshot(
        &mut self,
        snapshot: Arc<ExecutionSnapshot>,
    ) -> Result<Arc<ExecutionSnapshot>, SnapshotSwapError> {
        if snapshot.sample_rate() != self.snapshot.sample_rate() {
            return Err(SnapshotSwapError::SampleRateMismatch {
                current: self.snapshot.sample_rate().get(),
                replacement: snapshot.sample_rate().get(),
            });
        }
        if snapshot.block_frames() != self.snapshot.block_frames() {
            return Err(SnapshotSwapError::BlockSizeMismatch {
                current: self.snapshot.block_frames(),
                replacement: snapshot.block_frames(),
            });
        }
        if snapshot.plugins() != self.snapshot.plugins() {
            return Err(SnapshotSwapError::PluginGraphMismatch);
        }

        let previous = std::mem::replace(&mut self.snapshot, snapshot);
        self.voices.fill(Voice::default());
        self.next_note = 0;
        self.mixer.reset(self.snapshot.mixer());
        self.plugins.reset();
        self.prepare_current_frame();
        Ok(previous)
    }

    pub fn process_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<ProcessReport, ProcessError> {
        self.process_block_inner(left, right, None)
    }

    pub fn process_block_with_capture(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        capture: &mut CaptureProcessor,
    ) -> Result<ProcessReport, ProcessError> {
        self.process_block_inner(left, right, Some(capture))
    }

    fn process_block_inner(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mut capture: Option<&mut CaptureProcessor>,
    ) -> Result<ProcessReport, ProcessError> {
        if left.len() != right.len() {
            return Err(ProcessError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }
        let frame_count =
            i64::try_from(left.len()).map_err(|_| ProcessError::BlockLengthOutsideI64)?;
        self.frame
            .checked_add(frame_count)
            .ok_or(ProcessError::TimelineOverflow)?;

        left.fill(0.0);
        right.fill(0.0);
        let stolen_before = self.stolen_voices;
        let mut started_notes = 0u64;
        let mut ended_voices = 0u64;
        let mut feedback_clamps = 0u64;
        let captured_before = capture
            .as_deref()
            .map_or(0, |capture| capture.captured_frames() as u64);
        let looped_before = capture
            .as_deref()
            .map_or(0, CaptureProcessor::looped_frames);
        let capture_loops_before = capture
            .as_deref()
            .map_or(0, CaptureProcessor::completed_loops);

        for (left_sample, right_sample) in left.iter_mut().zip(right.iter_mut()) {
            ended_voices += self.release_finished(self.frame);
            started_notes += self.trigger_ready(self.frame);

            self.mixer.begin_frame(self.snapshot.mixer(), self.frame);
            if let Some(capture) = capture.as_deref_mut() {
                if let Some(frame) = capture.next_loop_frame() {
                    self.mixer.add_input(
                        capture.config().return_bus_index(),
                        StereoFrame {
                            left: frame.left,
                            right: frame.right,
                        },
                    );
                }
            }
            for voice in &mut self.voices {
                if !voice.active {
                    continue;
                }
                let input = match &mut voice.source {
                    VoiceSource::Sine => {
                        let sample = voice.phase.sin() as f32;
                        voice.phase = (voice.phase + voice.phase_step) % TAU;
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Sample {
                        asset_index,
                        position,
                    } => {
                        let Some(asset) = self.snapshot.assets().get(*asset_index) else {
                            voice.active = false;
                            ended_voices += 1;
                            continue;
                        };
                        let Some(sample) = asset.frames().get(*position) else {
                            voice.active = false;
                            ended_voices += 1;
                            continue;
                        };
                        *position = position.saturating_add(1);
                        StereoFrame {
                            left: sample.left * voice.left_gain,
                            right: sample.right * voice.right_gain,
                        }
                    }
                };
                self.mixer.add_input(voice.bus_index, input);
            }
            let tap_bus = capture
                .as_deref()
                .map(|capture| capture.config().source_bus_index());
            let (mixed, captured, mixer_report) = self
                .mixer
                .finish_frame_with_tap(self.snapshot.mixer(), tap_bus);
            if let Some(capture) = capture.as_deref_mut() {
                if let Some(captured) = captured {
                    capture.record_stereo(captured.left, captured.right);
                }
            }
            *left_sample = mixed.left;
            *right_sample = mixed.right;
            feedback_clamps += mixer_report.feedback_clamps;
            self.frame += 1;
        }

        let plugin_report = self.plugins.process_stereo(left, right);
        Ok(ProcessReport {
            frames: left.len(),
            started_notes,
            ended_voices,
            stolen_voices: self.stolen_voices - stolen_before,
            feedback_clamps,
            captured_frames: capture
                .as_deref()
                .map_or(0, |capture| capture.captured_frames() as u64)
                .saturating_sub(captured_before),
            looped_capture_frames: capture
                .as_deref()
                .map_or(0, CaptureProcessor::looped_frames)
                .saturating_sub(looped_before),
            completed_capture_loops: capture
                .as_deref()
                .map_or(0, CaptureProcessor::completed_loops)
                .saturating_sub(capture_loops_before),
            plugin_processed_nodes: plugin_report.processed_nodes,
            plugin_bypassed_nodes: plugin_report.bypassed_nodes,
            plugin_failed_nodes: plugin_report.failed_nodes,
        })
    }

    pub fn reset(&mut self) {
        self.voices.fill(Voice::default());
        self.next_note = 0;
        self.frame = 0;
        self.stolen_voices = 0;
        self.mixer.reset(self.snapshot.mixer());
        self.plugins.reset();
        self.prepare_current_frame();
    }

    fn prepare_transport_epoch(&mut self) {
        self.prepare_current_frame();
    }

    fn prepare_current_frame(&mut self) {
        while self.next_note < self.snapshot.notes().len()
            && self.snapshot.notes()[self.next_note].start_frame() < self.frame
        {
            let note_index = self.next_note;
            let note = &self.snapshot.notes()[note_index];
            if note.end_frame() > self.frame {
                self.activate(note_index, self.frame);
            }
            self.next_note += 1;
        }
    }

    fn release_finished(&mut self, frame: i64) -> u64 {
        let mut ended = 0;
        for voice in &mut self.voices {
            if voice.active && voice.end_frame <= frame {
                voice.active = false;
                ended += 1;
            }
        }
        ended
    }

    fn trigger_ready(&mut self, frame: i64) -> u64 {
        let mut started = 0;
        while self.next_note < self.snapshot.notes().len()
            && self.snapshot.notes()[self.next_note].start_frame() <= frame
        {
            let note_index = self.next_note;
            if self.snapshot.notes()[note_index].end_frame() > frame {
                self.activate(note_index, frame);
                started += 1;
            }
            self.next_note += 1;
        }
        started
    }

    fn activate(&mut self, note_index: usize, frame: i64) {
        let note = &self.snapshot.notes()[note_index];
        let (slot, stolen) = self.voice_slot();
        if stolen {
            self.stolen_voices += 1;
        }
        let elapsed_frames = frame.saturating_sub(note.start_frame()) as f64;
        let phase = (elapsed_frames * note.phase_step_radians()) % TAU;
        let source = match note.instrument_kind() {
            InstrumentKind::BuiltinSine => VoiceSource::Sine,
            InstrumentKind::BuiltinSampler => VoiceSource::Sample {
                asset_index: note
                    .sample_asset_index()
                    .expect("scheduler resolves sampler asset indices"),
                position: elapsed_frames as usize,
            },
        };
        self.voices[slot] = Voice {
            active: true,
            note_index,
            end_frame: note.end_frame(),
            phase,
            phase_step: note.phase_step_radians(),
            source,
            bus_index: note.output_bus_index(),
            left_gain: note.left_gain(),
            right_gain: note.right_gain(),
        };
    }

    fn voice_slot(&self) -> (usize, bool) {
        if let Some(index) = self.voices.iter().position(|voice| !voice.active) {
            return (index, false);
        }

        let index = self
            .voices
            .iter()
            .enumerate()
            .min_by_key(|(index, voice)| (voice.end_frame, voice.note_index, *index))
            .map(|(index, _)| index)
            .expect("engine configuration guarantees at least one voice");
        (index, true)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EngineConfigError {
    ZeroVoices,
    Mixer(MixerConfigError),
    Plugins(PluginRuntimeConfigError),
}

impl fmt::Display for EngineConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroVoices => write!(formatter, "maximum voice count must be greater than zero"),
            Self::Mixer(error) => error.fmt(formatter),
            Self::Plugins(error) => error.fmt(formatter),
        }
    }
}

impl Error for EngineConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotSwapError {
    SampleRateMismatch { current: u32, replacement: u32 },
    BlockSizeMismatch { current: usize, replacement: usize },
    PluginGraphMismatch,
}

impl fmt::Display for SnapshotSwapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRateMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "cannot replace a {current} Hz snapshot with a {replacement} Hz snapshot"
            ),
            Self::BlockSizeMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "cannot replace a {current}-frame mixer snapshot with a {replacement}-frame snapshot"
            ),
            Self::PluginGraphMismatch => write!(
                formatter,
                "cannot replace the prepared plugin graph inside the audio callback; restart the realtime session"
            ),
        }
    }
}

impl Error for SnapshotSwapError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessError {
    ChannelLengthMismatch { left: usize, right: usize },
    BlockLengthOutsideI64,
    TimelineOverflow,
    SnapshotSampleRateMismatch { current: u32, replacement: u32 },
    SnapshotBlockSizeMismatch { current: usize, replacement: usize },
    SnapshotPluginGraphMismatch,
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChannelLengthMismatch { left, right } => {
                write!(
                    formatter,
                    "stereo channel lengths differ: left={left}, right={right}"
                )
            }
            Self::BlockLengthOutsideI64 => {
                write!(formatter, "audio block length exceeds the i64 timeline")
            }
            Self::TimelineOverflow => write!(formatter, "audio transport timeline overflow"),
            Self::SnapshotSampleRateMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "realtime snapshot rate mismatch: current={current} Hz, replacement={replacement} Hz"
            ),
            Self::SnapshotBlockSizeMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "realtime snapshot block mismatch: current={current} frames, replacement={replacement} frames"
            ),
            Self::SnapshotPluginGraphMismatch => write!(
                formatter,
                "realtime plugin graph changed; restart the session to rebuild isolated hosts"
            ),
        }
    }
}

impl Error for ProcessError {}

impl From<SnapshotSwapError> for ProcessError {
    fn from(error: SnapshotSwapError) -> Self {
        match error {
            SnapshotSwapError::SampleRateMismatch {
                current,
                replacement,
            } => Self::SnapshotSampleRateMismatch {
                current,
                replacement,
            },
            SnapshotSwapError::BlockSizeMismatch {
                current,
                replacement,
            } => Self::SnapshotBlockSizeMismatch {
                current,
                replacement,
            },
            SnapshotSwapError::PluginGraphMismatch => Self::SnapshotPluginGraphMismatch,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessReport {
    pub frames: usize,
    pub started_notes: u64,
    pub ended_voices: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub captured_frames: u64,
    pub looped_capture_frames: u64,
    pub completed_capture_loops: u64,
    pub plugin_processed_nodes: u64,
    pub plugin_bypassed_nodes: u64,
    pub plugin_failed_nodes: u64,
}

#[cfg(test)]
mod tests {
    use super::{ProcessError, SineEngine};
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_scheduler::{SampleRate, prepare_snapshot};
    use std::sync::Arc;

    fn overlapping_document() -> ProjectDocument {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:19edo").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let note = |id: &str, degree: i64| {
            NoteEvent::new(
                EventId::parse(id).expect("valid id"),
                MusicalTime::new(clock_id.clone(), Rational::ZERO, TimeUnit::Beats),
                MusicalDuration::new(Rational::ONE, TimeUnit::Beats).expect("positive duration"),
                Pitch::Degree {
                    tuning: tuning_id.clone(),
                    degree,
                },
                UnitValue::new(Rational::ONE).expect("unit velocity"),
                BipolarValue::new(Rational::ZERO).expect("center pan"),
            )
        };

        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:engine-test").expect("valid id"),
                "Engine test",
                1,
            ),
            clocks: vec![Clock::new(
                clock_id.clone(),
                Tempo::new(Rational::from_integer(120)).expect("positive tempo"),
                Meter::new(4, 4).expect("valid meter"),
                None,
            )],
            tunings: vec![
                Tuning::equal_division(
                    tuning_id.clone(),
                    19,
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
                vec![
                    note("event:first", 0),
                    note("event:second", 7),
                    note("event:third", 11),
                ],
            )],
            arrangement: None,
        }
    }

    fn engine(maximum_voices: usize) -> SineEngine {
        let snapshot = prepare_snapshot(
            &overlapping_document(),
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("valid schedule");
        SineEngine::new(Arc::new(snapshot), maximum_voices).expect("valid engine")
    }

    #[test]
    fn unequal_channel_buffers_are_rejected_without_moving_transport() {
        let mut engine = engine(4);
        let mut left = [0.0; 8];
        let mut right = [0.0; 7];

        assert_eq!(
            engine.process_block(&mut left, &mut right),
            Err(ProcessError::ChannelLengthMismatch { left: 8, right: 7 })
        );
        assert_eq!(engine.frame(), 0);
    }

    #[test]
    fn fixed_voice_pool_steals_deterministically() {
        let mut engine = engine(1);
        let capacity = engine.maximum_voices();
        let mut left = [0.0; 32];
        let mut right = [0.0; 32];

        let report = engine
            .process_block(&mut left, &mut right)
            .expect("block must render");

        assert_eq!(capacity, 1);
        assert_eq!(engine.maximum_voices(), capacity);
        assert_eq!(report.started_notes, 3);
        assert_eq!(report.stolen_voices, 2);
        assert_eq!(engine.active_voices(), 1);
        assert!(left.iter().any(|sample| *sample != 0.0));
    }

    #[test]
    fn replacing_a_snapshot_preserves_transport_and_rebuilds_active_voices() {
        let mut engine = engine(4);
        let mut left = [0.0; 128];
        let mut right = [0.0; 128];
        engine
            .process_block(&mut left, &mut right)
            .expect("initial block renders");
        let replacement = Arc::new(
            prepare_snapshot(
                &overlapping_document(),
                SampleRate::new(48_000).expect("valid sample rate"),
            )
            .expect("valid schedule"),
        );

        let previous = engine
            .replace_snapshot(Arc::clone(&replacement))
            .expect("matching sample rate");

        assert_eq!(engine.frame(), 128);
        assert_eq!(engine.active_voices(), 3);
        assert_eq!(engine.snapshot(), replacement.as_ref());
        assert_eq!(previous.sample_rate(), replacement.sample_rate());
    }
}
