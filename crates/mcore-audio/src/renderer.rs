use mcore_engine::{ProcessError, SineEngine};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackMode {
    Once,
    Loop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderState {
    Playing,
    Finished,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderBlockReport {
    pub output_frames: usize,
    pub engine_frames: usize,
    pub started_notes: u64,
    pub stolen_voices: u64,
    pub completed_loops: u64,
    pub state: RenderState,
}

pub struct RealtimeRenderer {
    engine: SineEngine,
    mode: PlaybackMode,
    end_frame: i64,
    finished: bool,
}

impl RealtimeRenderer {
    pub fn new(engine: SineEngine, mode: PlaybackMode) -> Result<Self, RendererConfigError> {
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
        })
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
        let mut offset = 0usize;
        let mut started_notes = 0u64;
        let mut stolen_voices = 0u64;
        let mut completed_loops = 0u64;

        while offset < left.len() && !self.finished {
            if self.engine.frame() >= self.end_frame {
                match self.mode {
                    PlaybackMode::Once => {
                        self.finished = true;
                        break;
                    }
                    PlaybackMode::Loop => {
                        self.engine.reset();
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
            if engine_frames == 0 {
                continue;
            }

            let end = offset + engine_frames;
            let report = self
                .engine
                .process_block(&mut left[offset..end], &mut right[offset..end])?;
            started_notes += report.started_notes;
            stolen_voices += report.stolen_voices;
            offset = end;
        }

        if !self.finished && self.engine.frame() >= self.end_frame {
            match self.mode {
                PlaybackMode::Once => self.finished = true,
                PlaybackMode::Loop => {
                    self.engine.reset();
                    completed_loops += 1;
                }
            }
        }

        Ok(RenderBlockReport {
            output_frames: left.len(),
            engine_frames: offset,
            started_notes,
            stolen_voices,
            completed_loops,
            state: self.state(),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererConfigError {
    EmptySnapshot,
    EndsBeforeTransportEpoch,
}

impl std::fmt::Display for RendererConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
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
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_engine::SineEngine;
    use mcore_scheduler::{SampleRate, prepare_snapshot};
    use std::sync::Arc;

    fn renderer(mode: PlaybackMode) -> RealtimeRenderer {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:test").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let document = ProjectDocument {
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
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            tracks: vec![Track::new(
                TrackId::parse("track:test").expect("valid id"),
                clock_id.clone(),
                instrument_id,
                bus_id,
                vec![NoteEvent::new(
                    EventId::parse("event:one").expect("valid id"),
                    MusicalTime::new(clock_id, Rational::ZERO, TimeUnit::Beats),
                    MusicalDuration::new(
                        Rational::new(1, 100).expect("valid duration"),
                        TimeUnit::Beats,
                    )
                    .expect("positive duration"),
                    Pitch::Degree {
                        tuning: tuning_id,
                        degree: 0,
                    },
                    UnitValue::new(Rational::ONE).expect("unit velocity"),
                    BipolarValue::new(Rational::ZERO).expect("center pan"),
                )],
            )],
        };
        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(1_000).expect("valid sample rate"),
        )
        .expect("document schedules");
        let engine = SineEngine::new(Arc::new(snapshot), 4).expect("engine");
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
}
