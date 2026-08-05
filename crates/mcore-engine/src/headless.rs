use crate::{ProcessError, SineEngine};
use std::error::Error;
use std::fmt;

const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

pub struct HeadlessBackend {
    block_frames: usize,
    interleaved: Vec<f32>,
}

impl HeadlessBackend {
    pub fn new(block_frames: usize) -> Result<Self, HeadlessError> {
        if block_frames == 0 {
            return Err(HeadlessError::ZeroBlockSize);
        }
        let samples = block_frames
            .checked_mul(mcore_spatial::MAX_OUTPUT_CHANNELS)
            .ok_or(HeadlessError::BlockSizeOverflow)?;
        Ok(Self {
            block_frames,
            interleaved: vec![0.0; samples],
        })
    }

    pub const fn block_frames(&self) -> usize {
        self.block_frames
    }

    pub fn run_to_end(&mut self, engine: &mut SineEngine) -> Result<HeadlessReport, HeadlessError> {
        let end_frame = engine.snapshot().end_frame().unwrap_or(engine.frame());
        let remaining = end_frame.saturating_sub(engine.frame());
        let frames = u64::try_from(remaining).map_err(|_| HeadlessError::FrameCountOutsideU64)?;
        self.run_frames(engine, frames)
    }

    pub fn run_frames(
        &mut self,
        engine: &mut SineEngine,
        frames: u64,
    ) -> Result<HeadlessReport, HeadlessError> {
        let channels = engine.output_channels();
        let mut remaining = frames;
        let mut rendered = 0u64;
        let mut peak = 0.0f32;
        let mut sum_squares = 0.0f64;
        let mut checksum = FNV_OFFSET_BASIS;
        let mut started_notes = 0u64;
        let mut feedback_clamps = 0u64;
        let mut plugin_processed_nodes = 0u64;
        let mut plugin_bypassed_nodes = 0u64;
        let mut plugin_failed_nodes = 0u64;
        let stolen_before = engine.stolen_voices();

        while remaining > 0 {
            let block = usize::try_from(remaining.min(self.block_frames() as u64))
                .map_err(|_| HeadlessError::FrameCountOutsideU64)?;
            let samples = block
                .checked_mul(channels)
                .ok_or(HeadlessError::BlockSizeOverflow)?;
            let report = engine.process_interleaved(&mut self.interleaved[..samples])?;
            started_notes += report.started_notes;
            feedback_clamps += report.feedback_clamps;
            plugin_processed_nodes += report.plugin_processed_nodes;
            plugin_bypassed_nodes += report.plugin_bypassed_nodes;
            plugin_failed_nodes += report.plugin_failed_nodes;

            for sample in &self.interleaved[..samples] {
                peak = peak.max(sample.abs());
                sum_squares += f64::from(*sample) * f64::from(*sample);
                checksum = hash_sample(checksum, *sample);
            }
            let rendered_block =
                u64::try_from(block).map_err(|_| HeadlessError::FrameCountOutsideU64)?;
            rendered += rendered_block;
            remaining -= rendered_block;
        }

        let sample_count = rendered.saturating_mul(channels as u64);
        let rms = if sample_count == 0 {
            0.0
        } else {
            (sum_squares / sample_count as f64).sqrt()
        };

        Ok(HeadlessReport {
            frames: rendered,
            output_channels: channels,
            peak,
            rms,
            checksum,
            started_notes,
            stolen_voices: engine.stolen_voices() - stolen_before,
            feedback_clamps,
            plugin_processed_nodes,
            plugin_bypassed_nodes,
            plugin_failed_nodes,
        })
    }
}

fn hash_sample(mut hash: u64, sample: f32) -> u64 {
    for byte in sample.to_bits().to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadlessReport {
    pub frames: u64,
    pub output_channels: usize,
    pub peak: f32,
    pub rms: f64,
    pub checksum: u64,
    pub started_notes: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub plugin_processed_nodes: u64,
    pub plugin_bypassed_nodes: u64,
    pub plugin_failed_nodes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeadlessError {
    ZeroBlockSize,
    BlockSizeOverflow,
    FrameCountOutsideU64,
    Process(ProcessError),
}

impl fmt::Display for HeadlessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroBlockSize => write!(formatter, "headless block size must be positive"),
            Self::BlockSizeOverflow => write!(formatter, "headless output buffer size overflow"),
            Self::FrameCountOutsideU64 => {
                write!(formatter, "headless render frame count is out of range")
            }
            Self::Process(error) => error.fmt(formatter),
        }
    }
}

impl Error for HeadlessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Process(error) => Some(error),
            Self::ZeroBlockSize | Self::BlockSizeOverflow | Self::FrameCountOutsideU64 => None,
        }
    }
}

impl From<ProcessError> for HeadlessError {
    fn from(error: ProcessError) -> Self {
        Self::Process(error)
    }
}

#[cfg(test)]
mod tests {
    use super::HeadlessBackend;
    use crate::SineEngine;
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_scheduler::{SampleRate, prepare_snapshot};
    use std::sync::Arc;

    fn snapshot() -> Arc<mcore_scheduler::ExecutionSnapshot> {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:19edo").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let document = ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:headless-test").expect("valid id"),
                "Headless test",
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
                vec![NoteEvent::new(
                    EventId::parse("event:one").expect("valid id"),
                    MusicalTime::new(clock_id, Rational::ZERO, TimeUnit::Beats),
                    MusicalDuration::new(Rational::ONE, TimeUnit::Beats)
                        .expect("positive duration"),
                    Pitch::Degree {
                        tuning: tuning_id,
                        degree: 7,
                    },
                    UnitValue::new(Rational::new(4, 5).expect("valid fraction"))
                        .expect("unit velocity"),
                    BipolarValue::new(Rational::new(-1, 2).expect("valid fraction"))
                        .expect("valid pan"),
                )],
            )],
            arrangement: None,
        };

        Arc::new(
            prepare_snapshot(
                &document,
                SampleRate::new(48_000).expect("valid sample rate"),
            )
            .expect("valid schedule"),
        )
    }

    fn run_once(block_frames: usize) -> super::HeadlessReport {
        let mut engine = SineEngine::new(snapshot(), 8).expect("valid engine");
        let mut backend = HeadlessBackend::new(block_frames).expect("valid backend");
        backend.run_to_end(&mut engine).expect("render must work")
    }

    #[test]
    fn repeated_headless_runs_are_deterministic() {
        let first = run_once(127);
        let second = run_once(127);

        assert_eq!(first, second);
        assert_eq!(first.frames, 24_000);
        assert_eq!(first.started_notes, 1);
        assert!(first.peak > 0.0);
        assert!(first.rms > 0.0);
    }

    #[test]
    fn block_partition_does_not_change_samples() {
        let small = run_once(31);
        let large = run_once(512);

        assert_eq!(small.frames, large.frames);
        assert_eq!(small.checksum, large.checksum);
        assert_eq!(small.peak, large.peak);
        assert_eq!(small.rms, large.rms);
    }
}
