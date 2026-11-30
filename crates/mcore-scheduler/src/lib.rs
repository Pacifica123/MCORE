//! Exact conversion from an MCORE document to an immutable sample schedule.
//!
//! Scheduling is an ordinary-thread operation. It validates the document,
//! resolves clock relations and tuning degrees, and prepares every numeric
//! value needed by the audio thread. No parser, file access, or audio backend
//! belongs in this crate.

#![forbid(unsafe_code)]

mod arrangement;
mod mixer;
mod pitch;
mod time;

pub use arrangement::{MAX_ARRANGEMENT_VISITS, PreparedArrangement, PreparedArrangementVisit};
use mcore_assets::PreparedAssetBank;
use mcore_domain::{
    ArrangementId, AudioAssetId, AutomationId, BipolarValue, BusId, ClockId, DocumentError,
    EventId, InstrumentId, InstrumentKind, ProjectDocument, Rational, RationalError, SectionId,
    TrackId, UnitValue,
};
use mcore_plugin::PreparedPluginGraph;
use mcore_spatial::{PreparedSpatialScene, SpatialPrepareError, SpatialScene};
pub use mixer::{
    MAX_AUTOMATION_LANES, MAX_DELAY_FRAMES, MAX_MIXER_BUSES, MAX_MIXER_PARAMETERS,
    MAX_MIXER_ROUTES, MixerSnapshot, ParameterIndex, PreparedAutomationLane,
    PreparedAutomationPoint, PreparedBus, PreparedParameter, PreparedReverb, PreparedRoute,
    PreparedRouteKind,
};
pub use pitch::PitchResolutionError;
use pitch::resolve_pitch;
use std::collections::HashMap;
use std::error::Error;
use std::f64::consts::{FRAC_PI_4, TAU};
use std::fmt;
use std::num::NonZeroU32;
pub use time::FrameBoundaryError;
use time::{ClockBoundaryGrid, ClockTable};

pub const DEFAULT_SCHEDULER_BLOCK_FRAMES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SampleRate(NonZeroU32);

impl SampleRate {
    pub fn new(frames_per_second: u32) -> Result<Self, SampleRateError> {
        NonZeroU32::new(frames_per_second)
            .map(Self)
            .ok_or(SampleRateError)
    }

    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for SampleRate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} Hz", self.get())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SampleRateError;

impl fmt::Display for SampleRateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "sample rate must be greater than zero")
    }
}

impl Error for SampleRateError {}

/// A performer holds the excitation gate over this half-open interval.
/// The score interval remains unchanged; the DSP may outlive the gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PerformanceGate {
    pub on_frame: i64,
    pub off_frame: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledNote {
    event_id: EventId,
    track_id: TrackId,
    instrument_id: InstrumentId,
    output: BusId,
    output_bus_index: usize,
    instrument_kind: InstrumentKind,
    pub sample_step: f64,
    sample_asset_index: Option<usize>,
    start_frame: i64,
    end_frame: i64,
    frequency_hz: f64,
    phase_step_radians: f64,
    left_gain: f32,
    right_gain: f32,
    arrangement_visit: Option<usize>,
    performance: mcore_domain::PerformanceGesture,
    legato_from: Option<usize>,
    legato_to: Option<usize>,
    body_index: Option<usize>,
    gate: PerformanceGate,
}

impl ScheduledNote {
    pub fn event_id(&self) -> &EventId {
        &self.event_id
    }

    pub fn track_id(&self) -> &TrackId {
        &self.track_id
    }

    pub fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    pub fn output(&self) -> &BusId {
        &self.output
    }

    pub const fn output_bus_index(&self) -> usize {
        self.output_bus_index
    }

    pub fn instrument_kind(&self) -> InstrumentKind {
        self.instrument_kind.clone()
    }

    pub const fn instrument_kind_ref(&self) -> &InstrumentKind {
        &self.instrument_kind
    }

    pub const fn sample_asset_index(&self) -> Option<usize> {
        self.sample_asset_index
    }

    pub const fn start_frame(&self) -> i64 {
        self.start_frame
    }

    pub const fn end_frame(&self) -> i64 {
        self.end_frame
    }

    pub fn performance_gate(&self) -> PerformanceGate {
        self.gate
    }

    fn prepare_gate(&mut self, rate: u32) -> Result<(), ScheduleError> {
        let off_frame = if self.articulation() == mcore_domain::Articulation::Staccato {
            let frames = self.end_frame - self.start_frame;
            self.start_frame
                .saturating_add((frames as f64 * 0.55).ceil().max(1.0) as i64)
                .min(self.end_frame)
        } else {
            self.end_frame
        };
        let frames = |ms: u16| (i64::from(ms) * i64::from(rate) + 500) / 1000;
        self.gate = PerformanceGate {
            on_frame: self
                .start_frame
                .saturating_add(frames(self.performance.gate_delay_ms)),
            off_frame: off_frame.saturating_sub(frames(self.performance.gate_trim_ms)),
        };
        if self.gate.on_frame >= self.gate.off_frame {
            return Err(ScheduleError::InvalidGesture {
                event_id: self.event_id.clone(),
                reason: "gate delay/trim leaves no sounding frames",
            });
        }
        Ok(())
    }

    pub const fn frequency_hz(&self) -> f64 {
        self.frequency_hz
    }

    pub const fn phase_step_radians(&self) -> f64 {
        self.phase_step_radians
    }

    pub const fn left_gain(&self) -> f32 {
        self.left_gain
    }

    pub const fn right_gain(&self) -> f32 {
        self.right_gain
    }

    pub const fn articulation(&self) -> mcore_domain::Articulation {
        self.performance.articulation
    }

    pub const fn performance(&self) -> mcore_domain::PerformanceGesture {
        self.performance
    }

    pub const fn body_index(&self) -> Option<usize> {
        self.body_index
    }

    pub const fn legato_from(&self) -> Option<usize> {
        self.legato_from
    }

    pub const fn legato_to(&self) -> Option<usize> {
        self.legato_to
    }

    pub const fn arrangement_visit(&self) -> Option<usize> {
        self.arrangement_visit
    }
}

/// An instrument instance is identified by instrument ID and output bus.
/// Separate instrument declarations give independent body state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstrumentBody {
    pub instrument_id: InstrumentId,
    pub bus_index: usize,
    pub model: mcore_domain::BodyModel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionSnapshot {
    physics_resonator_count: usize,
    bodies: Vec<InstrumentBody>,
    sample_rate: SampleRate,
    block_frames: usize,
    notes: Vec<ScheduledNote>,
    clock_boundaries: Vec<ClockBoundaryGrid>,
    mixer: MixerSnapshot,
    assets: PreparedAssetBank,
    plugins: PreparedPluginGraph,
    spatial: PreparedSpatialScene,
    arrangement: Option<PreparedArrangement>,
    first_frame: Option<i64>,
    end_frame: Option<i64>,
}

impl ExecutionSnapshot {
    pub const fn physics_resonator_count(&self) -> usize {
        self.physics_resonator_count
    }

    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub const fn block_frames(&self) -> usize {
        self.block_frames
    }

    pub fn bodies(&self) -> &[InstrumentBody] {
        &self.bodies
    }

    pub fn notes(&self) -> &[ScheduledNote] {
        &self.notes
    }

    pub const fn mixer(&self) -> &MixerSnapshot {
        &self.mixer
    }

    pub const fn assets(&self) -> &PreparedAssetBank {
        &self.assets
    }

    pub const fn plugins(&self) -> &PreparedPluginGraph {
        &self.plugins
    }

    pub const fn spatial(&self) -> &PreparedSpatialScene {
        &self.spatial
    }

    pub const fn arrangement(&self) -> Option<&PreparedArrangement> {
        self.arrangement.as_ref()
    }

    pub const fn first_frame(&self) -> Option<i64> {
        self.first_frame
    }

    pub const fn end_frame(&self) -> Option<i64> {
        self.end_frame
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn has_clock(&self, clock_id: &ClockId) -> bool {
        self.clock_boundaries
            .iter()
            .any(|grid| &grid.clock_id == clock_id)
    }

    pub fn next_clock_boundary(
        &self,
        clock_id: &ClockId,
        unit: ClockBoundaryUnit,
        at_or_after_frame: i64,
    ) -> Result<i64, ClockBoundaryError> {
        let grid = self
            .clock_boundaries
            .iter()
            .find(|grid| &grid.clock_id == clock_id)
            .ok_or_else(|| ClockBoundaryError::MissingClock(clock_id.clone()))?;
        let local_beats = match unit {
            ClockBoundaryUnit::Beat => 1,
            ClockBoundaryUnit::Bar | ClockBoundaryUnit::Cycle => i64::from(grid.beats_per_cycle),
        };
        let period = grid
            .beat_frames
            .checked_mul(Rational::from_integer(local_beats))
            .map_err(ClockBoundaryError::Arithmetic)?;
        let distance = Rational::from_integer(at_or_after_frame)
            .checked_sub(grid.phase_frames)
            .map_err(ClockBoundaryError::Arithmetic)?;
        let index = if distance.is_positive() {
            ceil_positive(
                distance
                    .checked_div(period)
                    .map_err(ClockBoundaryError::Arithmetic)?,
            )?
        } else {
            0
        };
        let exact = grid
            .phase_frames
            .checked_add(
                period
                    .checked_mul(Rational::from_integer(index))
                    .map_err(ClockBoundaryError::Arithmetic)?,
            )
            .map_err(ClockBoundaryError::Arithmetic)?;
        time::round_frame(exact).map_err(|_| ClockBoundaryError::OutsideTimeline)
    }

    pub fn clock_duration_frames(
        &self,
        clock_id: &ClockId,
        beats: Rational,
    ) -> Result<i64, ClockBoundaryError> {
        if !beats.is_positive() {
            return Err(ClockBoundaryError::NonPositiveDuration(beats));
        }
        let grid = self
            .clock_boundaries
            .iter()
            .find(|grid| &grid.clock_id == clock_id)
            .ok_or_else(|| ClockBoundaryError::MissingClock(clock_id.clone()))?;
        let exact = grid
            .beat_frames
            .checked_mul(beats)
            .map_err(ClockBoundaryError::Arithmetic)?;
        let frames = time::round_frame(exact).map_err(|_| ClockBoundaryError::OutsideTimeline)?;
        if frames <= 0 {
            return Err(ClockBoundaryError::OutsideTimeline);
        }
        Ok(frames)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClockBoundaryUnit {
    Beat,
    Bar,
    Cycle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClockBoundaryError {
    MissingClock(ClockId),
    NonPositiveDuration(Rational),
    Arithmetic(RationalError),
    OutsideTimeline,
}

impl fmt::Display for ClockBoundaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingClock(clock_id) => {
                write!(formatter, "execution snapshot has no clock {clock_id}")
            }
            Self::NonPositiveDuration(duration) => {
                write!(formatter, "clock duration must be positive, got {duration}")
            }
            Self::Arithmetic(error) => {
                write!(
                    formatter,
                    "cannot calculate an exact clock boundary: {error}"
                )
            }
            Self::OutsideTimeline => write!(formatter, "clock boundary lies outside i64 frames"),
        }
    }
}

impl Error for ClockBoundaryError {}

fn ceil_positive(value: Rational) -> Result<i64, ClockBoundaryError> {
    debug_assert!(value.is_positive());
    let numerator = u128::from(value.numerator().unsigned_abs());
    let denominator = u128::from(value.denominator());
    let quotient = numerator / denominator;
    let rounded = if numerator % denominator == 0 {
        quotient
    } else {
        quotient
            .checked_add(1)
            .ok_or(ClockBoundaryError::OutsideTimeline)?
    };
    i64::try_from(rounded).map_err(|_| ClockBoundaryError::OutsideTimeline)
}

pub fn prepare_snapshot(
    document: &ProjectDocument,
    sample_rate: SampleRate,
) -> Result<ExecutionSnapshot, ScheduleError> {
    prepare_snapshot_with_block(document, sample_rate, DEFAULT_SCHEDULER_BLOCK_FRAMES)
}

pub fn prepare_snapshot_with_block(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
) -> Result<ExecutionSnapshot, ScheduleError> {
    let assets = PreparedAssetBank::empty(sample_rate.get())
        .expect("validated scheduler sample rate is positive");
    prepare_snapshot_with_assets(document, sample_rate, block_frames, assets)
}

pub fn prepare_snapshot_with_spatial(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
    spatial: SpatialScene,
) -> Result<ExecutionSnapshot, ScheduleError> {
    let assets = PreparedAssetBank::empty(sample_rate.get())
        .expect("validated scheduler sample rate is positive");
    prepare_snapshot_with_assets_plugins_spatial_for_route(
        document,
        sample_rate,
        block_frames,
        assets,
        PreparedPluginGraph::empty(),
        spatial,
        None,
    )
}

pub fn prepare_snapshot_with_assets(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
    assets: PreparedAssetBank,
) -> Result<ExecutionSnapshot, ScheduleError> {
    prepare_snapshot_with_assets_for_route(document, sample_rate, block_frames, assets, None)
}

pub fn prepare_snapshot_with_assets_for_route(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
    assets: PreparedAssetBank,
    route: Option<&str>,
) -> Result<ExecutionSnapshot, ScheduleError> {
    prepare_snapshot_with_assets_plugins_for_route(
        document,
        sample_rate,
        block_frames,
        assets,
        PreparedPluginGraph::empty(),
        route,
    )
}

pub fn prepare_snapshot_with_assets_plugins_for_route(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
    assets: PreparedAssetBank,
    plugins: PreparedPluginGraph,
    route: Option<&str>,
) -> Result<ExecutionSnapshot, ScheduleError> {
    prepare_snapshot_with_assets_plugins_spatial_for_route(
        document,
        sample_rate,
        block_frames,
        assets,
        plugins,
        SpatialScene::stereo_passthrough(),
        route,
    )
}

pub fn prepare_snapshot_with_assets_plugins_spatial_for_route(
    document: &ProjectDocument,
    sample_rate: SampleRate,
    block_frames: usize,
    assets: PreparedAssetBank,
    plugins: PreparedPluginGraph,
    spatial_scene: SpatialScene,
    route: Option<&str>,
) -> Result<ExecutionSnapshot, ScheduleError> {
    document
        .validate()
        .map_err(ScheduleError::InvalidDocument)?;
    if assets.sample_rate() != sample_rate.get() {
        return Err(ScheduleError::AssetSampleRateMismatch {
            expected: sample_rate.get(),
            actual: assets.sample_rate(),
        });
    }

    let clocks = ClockTable::new(&document.clocks, sample_rate)?;
    let clock_boundaries = clocks.boundary_grids(&document.clocks)?;
    let mixer = mixer::prepare_mixer(document, &clocks, block_frames, sample_rate.get())?;
    let spatial = PreparedSpatialScene::prepare(spatial_scene, mixer.master_bus(), |bus| {
        mixer.bus_index(bus)
    })
    .map_err(ScheduleError::Spatial)?;
    let tunings = document
        .tunings
        .iter()
        .map(|tuning| (tuning.id().as_str(), tuning))
        .collect::<HashMap<_, _>>();
    let instruments = document
        .instruments
        .iter()
        .map(|instrument| (instrument.id().as_str(), instrument))
        .collect::<HashMap<_, _>>();

    let note_count = document.tracks.iter().try_fold(0usize, |count, track| {
        count
            .checked_add(track.notes().len())
            .ok_or(ScheduleError::TooManyEvents)
    })?;
    let mut scheduled = Vec::with_capacity(note_count);

    for track in &document.tracks {
        let instrument = instruments
            .get(track.instrument().as_str())
            .copied()
            .ok_or_else(|| ScheduleError::MissingInstrument(track.instrument().clone()))?;
        let sample_asset_index = match instrument.kind() {
            InstrumentKind::BuiltinSine
            | InstrumentKind::BuiltinPhysics
            | InstrumentKind::BuiltinGuitar
            | InstrumentKind::Synth(_)
            | InstrumentKind::Pulse(_)
            | InstrumentKind::Graph(_) => None,
            InstrumentKind::BuiltinSampler => {
                let asset_id = instrument.audio_asset().ok_or_else(|| {
                    ScheduleError::MissingInstrumentAsset(instrument.id().clone())
                })?;
                Some(
                    assets
                        .index_of(asset_id)
                        .ok_or_else(|| ScheduleError::MissingPreparedAsset(asset_id.clone()))?,
                )
            }
        };

        for note in track.notes() {
            let exact_start = clocks.position_in_frames(note.start())?;
            let exact_duration =
                clocks.duration_in_frames(note.start().clock(), note.duration())?;
            let exact_end = exact_start.checked_add(exact_duration).map_err(|source| {
                ScheduleError::Arithmetic {
                    context: "adding a note duration to its start",
                    source,
                }
            })?;
            let start_frame =
                time::round_frame(exact_start).map_err(|source| ScheduleError::FrameBoundary {
                    event_id: note.id().clone(),
                    boundary: "start",
                    source,
                })?;
            let end_frame =
                time::round_frame(exact_end).map_err(|source| ScheduleError::FrameBoundary {
                    event_id: note.id().clone(),
                    boundary: "end",
                    source,
                })?;
            if end_frame <= start_frame {
                return Err(ScheduleError::DurationBelowOneFrame {
                    event_id: note.id().clone(),
                    start_frame,
                    end_frame,
                });
            }

            let frequency_hz =
                resolve_pitch(note.pitch(), &tunings).map_err(|source| ScheduleError::Pitch {
                    event_id: note.id().clone(),
                    source,
                })?;
            let nyquist_hz = f64::from(sample_rate.get()) / 2.0;
            if frequency_hz >= nyquist_hz {
                return Err(ScheduleError::AtOrAboveNyquist {
                    event_id: note.id().clone(),
                    frequency_hz,
                    nyquist_hz,
                });
            }

            let (left_gain, right_gain) = stereo_gains(note.velocity(), note.pan());
            let phase_step_radians = TAU * frequency_hz / f64::from(sample_rate.get());
            scheduled.push(ScheduledNote {
                event_id: note.id().clone(),
                track_id: track.id().clone(),
                instrument_id: instrument.id().clone(),
                output: track.output().clone(),
                output_bus_index: mixer
                    .bus_index(track.output())
                    .ok_or_else(|| ScheduleError::MissingBus(track.output().clone()))?,
                instrument_kind: instrument.kind(),
                sample_step: instrument
                    .root_hz
                    .map_or(1.0, |root| frequency_hz / f64::from(root.get())),
                sample_asset_index,
                start_frame,
                end_frame,
                frequency_hz,
                phase_step_radians,
                left_gain,
                right_gain,
                arrangement_visit: None,
                performance: note.performance(),
                legato_from: None,
                legato_to: None,
                body_index: None,
                gate: PerformanceGate {
                    on_frame: start_frame,
                    off_frame: end_frame,
                },
            });
        }
    }

    let resolved = arrangement::resolve(document, &clocks, scheduled, route)?;
    let mut scheduled = resolved.notes;
    for note in &mut scheduled {
        note.prepare_gate(sample_rate.get())?;
    }
    scheduled.sort_by(|left, right| {
        left.gate
            .on_frame
            .cmp(&right.gate.on_frame)
            .then_with(|| left.track_id.cmp(&right.track_id))
            .then_with(|| left.event_id.cmp(&right.event_id))
    });
    let mut physics_ports: Vec<(TrackId, InstrumentId, usize, u64, i64)> = Vec::new();
    for note in &scheduled {
        if !matches!(
            &note.instrument_kind,
            InstrumentKind::BuiltinPhysics | InstrumentKind::BuiltinGuitar
        ) {
            continue;
        }
        let invalid = |reason| ScheduleError::InvalidGesture {
            event_id: note.event_id.clone(),
            reason,
        };
        if !(40.0..=800.0).contains(&note.frequency_hz)
            || !(44100..=96000).contains(&sample_rate.get())
        {
            return Err(invalid(
                "PH5 requires 40..800 Hz pitches and 44100..96000 Hz sample rate",
            ));
        }
        if note.gate.on_frame < 0 {
            return Err(invalid("PH5 requires nonnegative resolved gate time"));
        }
        let key = (
            note.track_id.clone(),
            note.instrument_id.clone(),
            note.output_bus_index,
            note.frequency_hz.to_bits(),
        );
        if let Some(port) = physics_ports
            .iter_mut()
            .find(|p| p.0 == key.0 && p.1 == key.1 && p.2 == key.2 && p.3 == key.3)
        {
            if port.4 > note.gate.on_frame {
                return Err(invalid(
                    if note.instrument_kind == InstrumentKind::BuiltinGuitar {
                        "overlapping gates on one PH6 virtual string"
                    } else {
                        "overlapping gates on one PH5 resonator"
                    },
                ));
            }
            port.4 = note.gate.off_frame;
        } else {
            if physics_ports.len() >= 32 {
                return Err(invalid("PH5 maximum 32 prepared resonators"));
            }
            physics_ports.push((key.0, key.1, key.2, key.3, note.gate.off_frame));
        }
    }
    prepare_legato(&mut scheduled);
    prepare_strings(&mut scheduled, sample_rate.get())?;
    let mut bodies = Vec::<InstrumentBody>::new();
    for note in &mut scheduled {
        if let InstrumentKind::Synth(t) = &note.instrument_kind {
            if t.acoustic_body.enabled {
                if t.acoustic_body.modes.iter().any(|mode| {
                    mode.signed_gain != 0
                        && f64::from(mode.frequency_hz) >= f64::from(sample_rate.get()) / 2.0
                }) {
                    return Err(ScheduleError::InvalidBodyMode {
                        event_id: note.event_id.clone(),
                        sample_rate: sample_rate.get(),
                    });
                }
                let index = bodies.iter().position(|b| {
                    b.instrument_id == note.instrument_id && b.bus_index == note.output_bus_index
                });
                note.body_index = Some(match index {
                    Some(i) => i,
                    None => {
                        bodies.push(InstrumentBody {
                            instrument_id: note.instrument_id.clone(),
                            bus_index: note.output_bus_index,
                            model: t.acoustic_body,
                        });
                        bodies.len() - 1
                    }
                });
            }
        }
    }
    let first_frame = scheduled.iter().map(ScheduledNote::start_frame).min();
    let end_frame = resolved
        .end_frame
        .or_else(|| scheduled.iter().map(ScheduledNote::end_frame).max());

    Ok(ExecutionSnapshot {
        physics_resonator_count: physics_ports.len(),
        bodies,
        sample_rate,
        block_frames,
        notes: scheduled,
        clock_boundaries,
        mixer,
        assets,
        plugins,
        spatial,
        arrangement: resolved.arrangement,
        first_frame,
        end_frame,
    })
}

// Only isolated, touching notes on one track link. Overlapping/polyphonic
// phrases are intentionally left alone. Resolve after arrangement expansion.
fn prepare_legato(notes: &mut [ScheduledNote]) {
    let mut tracks: HashMap<TrackId, Vec<usize>> = HashMap::new();
    for (i, note) in notes.iter().enumerate() {
        if matches!(&note.instrument_kind, InstrumentKind::Synth(t) if t.strings_mhz == [0; 4]) {
            tracks.entry(note.track_id.clone()).or_default().push(i);
        }
    }
    for indices in tracks.values() {
        let mut isolated = vec![false; indices.len()];
        let mut previous_end = i64::MIN;
        for (position, &i) in indices.iter().enumerate() {
            let note = &notes[i];
            let next_start = indices
                .get(position + 1)
                .map_or(i64::MAX, |&j| notes[j].start_frame);
            isolated[position] = previous_end <= note.start_frame && next_start >= note.end_frame;
            previous_end = previous_end.max(note.end_frame);
        }
        for (position, pair) in indices.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let legato = matches!(&notes[b].instrument_kind, InstrumentKind::Synth(t) if t.legato)
                || notes[b].articulation() == mcore_domain::Articulation::Legato;
            if legato
                && notes[a].articulation() != mcore_domain::Articulation::Staccato
                && notes[b].articulation() != mcore_domain::Articulation::Staccato
                && isolated[position]
                && isolated[position + 1]
                && notes[a].gate.off_frame == notes[b].gate.on_frame
                && notes[a].end_frame == notes[b].start_frame
                && notes[a].instrument_id == notes[b].instrument_id
                && notes[a].arrangement_visit == notes[b].arrangement_visit
            {
                notes[a].legato_to = Some(b);
                notes[b].legato_from = Some(a);
            }
        }
    }
}

/// Prepared contact schedule for one bow per instrument instance. A roll is
/// explicit gate delay/trim, not a mutation of score events.
fn prepare_strings(notes: &mut [ScheduledNote], rate: u32) -> Result<(), ScheduleError> {
    let mut contacts = HashMap::<(InstrumentId, usize), [Option<usize>; 4]>::new();
    for i in 0..notes.len() {
        let InstrumentKind::Synth(t) = &notes[i].instrument_kind else {
            continue;
        };
        let id = notes[i].performance.string_id;
        let enabled = t.strings_mhz != [0; 4];
        if !enabled && id == 0 {
            continue;
        }
        let fail = |reason| ScheduleError::InvalidGesture {
            event_id: notes[i].event_id.clone(),
            reason,
        };
        if !enabled || id == 0 {
            return Err(fail(
                "physical string layout requires string_id 1..=4 on every note",
            ));
        }
        let string = usize::from(id - 1);
        let open = f64::from(t.strings_mhz[string]) / 1000.0;
        if notes[i].frequency_hz < open * 2f64.powf(-0.1 / 1200.0) {
            return Err(fail("pitch is below selected open string"));
        }
        let current = notes[i].gate.on_frame;
        let key = (notes[i].instrument_id.clone(), notes[i].output_bus_index);
        let strings = contacts.entry(key).or_insert([None; 4]);
        let mut active = [false; 4];
        for (j, previous) in strings.iter().enumerate() {
            active[j] = previous.is_some_and(|p| notes[p].gate.off_frame > current);
        }
        if active[string] {
            return Err(fail("two simultaneous pitches on one physical string"));
        }
        active[string] = true;
        let count = active.iter().filter(|a| **a).count();
        let adjacent = active.windows(2).any(|p| p[0] && p[1]);
        if count > 2 || (count == 2 && !adjacent) {
            return Err(fail(
                "bow contact requires at most two adjacent strings; use gate_delay_ms/gate_trim_ms for rolls",
            ));
        }
        if let Some(p) = strings[string] {
            if notes[i].articulation() == mcore_domain::Articulation::Legato
                && notes[p].articulation() != mcore_domain::Articulation::Staccato
                && notes[p].arrangement_visit == notes[i].arrangement_visit
                && current.saturating_sub(notes[p].gate.off_frame) <= i64::from(rate) * 80 / 1000
            {
                notes[p].legato_to = Some(i);
                notes[i].legato_from = Some(p);
            }
        }
        // Open strings cannot use finger vibrato by default. Explicit curves are retained.
        if (notes[i].frequency_hz / open).log2().abs() * 1200.0 <= 0.1
            && notes[i].performance.lanes[4].len == 0
        {
            let lane = &mut notes[i].performance.lanes[4];
            lane.len = 2;
            lane.points[1].position = 1000;
        }
        strings[string] = Some(i);
    }
    Ok(())
}

fn stereo_gains(velocity: UnitValue, pan: BipolarValue) -> (f32, f32) {
    let amplitude = velocity.get().to_f64();
    let angle = (pan.get().to_f64() + 1.0) * FRAC_PI_4;
    (
        (amplitude * angle.cos()) as f32,
        (amplitude * angle.sin()) as f32,
    )
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleError {
    InvalidDocument(DocumentError),
    InvalidBodyMode {
        event_id: EventId,
        sample_rate: u32,
    },
    InvalidGesture {
        event_id: EventId,
        reason: &'static str,
    },
    TooManyEvents,
    ZeroBlockSize,
    MissingClock(String),
    MissingInstrument(InstrumentId),
    MissingInstrumentAsset(InstrumentId),
    MissingPreparedAsset(AudioAssetId),
    AssetSampleRateMismatch {
        expected: u32,
        actual: u32,
    },
    Spatial(SpatialPrepareError),
    RouteWithoutArrangement(String),
    UnknownArrangementRoute {
        arrangement_id: ArrangementId,
        route: String,
    },
    MissingArrangementSection(SectionId),
    TooManyArrangementVisits {
        maximum: usize,
    },
    ArrangementFrameBoundary {
        section_id: SectionId,
        source: FrameBoundaryError,
    },
    ArrangementSectionBelowOneFrame {
        section_id: SectionId,
    },
    ArrangementTimelineOverflow,
    MissingBus(BusId),
    MixerLimit {
        resource: &'static str,
        actual: usize,
        maximum: usize,
    },
    DelaySizeOverflow,
    ParameterAddressOverflow,
    ImmediateRouteCycle,
    AutomationFrameBoundary {
        lane_id: AutomationId,
        source: FrameBoundaryError,
    },
    AutomationPointCollision {
        lane_id: AutomationId,
        frame: i64,
    },
    Arithmetic {
        context: &'static str,
        source: RationalError,
    },
    FrameBoundary {
        event_id: EventId,
        boundary: &'static str,
        source: FrameBoundaryError,
    },
    DurationBelowOneFrame {
        event_id: EventId,
        start_frame: i64,
        end_frame: i64,
    },
    Pitch {
        event_id: EventId,
        source: PitchResolutionError,
    },
    AtOrAboveNyquist {
        event_id: EventId,
        frequency_hz: f64,
        nyquist_hz: f64,
    },
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDocument(error) => write!(formatter, "invalid document: {error}"),
            Self::InvalidBodyMode {
                event_id,
                sample_rate,
            } => write!(
                formatter,
                "body mode at or above Nyquist for {event_id} at {sample_rate} Hz"
            ),
            Self::InvalidGesture { event_id, reason } => {
                write!(formatter, "invalid gesture for {event_id}: {reason}")
            }
            Self::TooManyEvents => write!(formatter, "event count exceeds addressable memory"),
            Self::ZeroBlockSize => write!(formatter, "scheduler block size must be positive"),
            Self::MissingClock(id) => write!(formatter, "cannot schedule missing clock {id:?}"),
            Self::MissingInstrument(id) => {
                write!(formatter, "cannot schedule missing instrument {id}")
            }
            Self::MissingInstrumentAsset(id) => {
                write!(formatter, "sampler instrument {id} has no audio asset")
            }
            Self::MissingPreparedAsset(id) => {
                write!(formatter, "sampler audio asset {id} was not prepared")
            }
            Self::AssetSampleRateMismatch { expected, actual } => write!(
                formatter,
                "prepared assets use {actual} Hz but the schedule uses {expected} Hz"
            ),
            Self::Spatial(error) => error.fmt(formatter),
            Self::RouteWithoutArrangement(route) => write!(
                formatter,
                "route {route:?} was selected, but the project has no arrangement graph"
            ),
            Self::UnknownArrangementRoute {
                arrangement_id,
                route,
            } => write!(
                formatter,
                "arrangement {arrangement_id} has no selectable route {route:?}"
            ),
            Self::MissingArrangementSection(section_id) => write!(
                formatter,
                "arrangement snapshot references missing section {section_id}"
            ),
            Self::TooManyArrangementVisits { maximum } => write!(
                formatter,
                "arrangement trajectory exceeds the safety limit of {maximum} section visits"
            ),
            Self::ArrangementFrameBoundary { section_id, source } => write!(
                formatter,
                "arrangement section {section_id} has an unrepresentable frame duration: {source}"
            ),
            Self::ArrangementSectionBelowOneFrame { section_id } => write!(
                formatter,
                "arrangement section {section_id} becomes shorter than one sample frame"
            ),
            Self::ArrangementTimelineOverflow => {
                write!(
                    formatter,
                    "arrangement trajectory exceeds the i64 frame timeline"
                )
            }
            Self::MissingBus(id) => write!(formatter, "cannot schedule missing bus {id}"),
            Self::MixerLimit {
                resource,
                actual,
                maximum,
            } => write!(
                formatter,
                "mixer {resource} count {actual} exceeds the realtime limit {maximum}"
            ),
            Self::DelaySizeOverflow => {
                write!(
                    formatter,
                    "delayed route storage exceeds addressable memory"
                )
            }
            Self::ParameterAddressOverflow => {
                write!(formatter, "numeric mixer parameter address exceeds u32")
            }
            Self::ImmediateRouteCycle => {
                write!(formatter, "zero-delay mixer routes contain a cycle")
            }
            Self::AutomationFrameBoundary { lane_id, source } => write!(
                formatter,
                "automation lane {lane_id} has an unrepresentable point frame: {source}"
            ),
            Self::AutomationPointCollision { lane_id, frame } => write!(
                formatter,
                "automation lane {lane_id} has multiple exact points rounded to frame {frame}"
            ),
            Self::Arithmetic { context, source } => {
                write!(
                    formatter,
                    "exact arithmetic failed while {context}: {source}"
                )
            }
            Self::FrameBoundary {
                event_id,
                boundary,
                source,
            } => write!(
                formatter,
                "event {event_id} has an unrepresentable {boundary} frame: {source}"
            ),
            Self::DurationBelowOneFrame {
                event_id,
                start_frame,
                end_frame,
            } => write!(
                formatter,
                "event {event_id} becomes shorter than one sample frame ({start_frame}..{end_frame})"
            ),
            Self::Pitch { event_id, source } => {
                write!(
                    formatter,
                    "cannot resolve pitch for event {event_id}: {source}"
                )
            }
            Self::AtOrAboveNyquist {
                event_id,
                frequency_hz,
                nyquist_hz,
            } => write!(
                formatter,
                "event {event_id} resolves to {frequency_hz:.6} Hz, at or above the {nyquist_hz:.6} Hz Nyquist limit"
            ),
        }
    }
}

impl Error for ScheduleError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidDocument(error) => Some(error),
            Self::Spatial(error) => Some(error),
            Self::Arithmetic { source, .. } => Some(source),
            Self::FrameBoundary { source, .. } => Some(source),
            Self::AutomationFrameBoundary { source, .. } => Some(source),
            Self::ArrangementFrameBoundary { source, .. } => Some(source),
            Self::Pitch { source, .. } => Some(source),
            Self::TooManyEvents
            | Self::InvalidBodyMode { .. }
            | Self::InvalidGesture { .. }
            | Self::ZeroBlockSize
            | Self::MissingClock(_)
            | Self::MissingInstrument(_)
            | Self::MissingInstrumentAsset(_)
            | Self::MissingPreparedAsset(_)
            | Self::AssetSampleRateMismatch { .. }
            | Self::RouteWithoutArrangement(_)
            | Self::UnknownArrangementRoute { .. }
            | Self::MissingArrangementSection(_)
            | Self::TooManyArrangementVisits { .. }
            | Self::ArrangementSectionBelowOneFrame { .. }
            | Self::ArrangementTimelineOverflow
            | Self::MissingBus(_)
            | Self::MixerLimit { .. }
            | Self::DelaySizeOverflow
            | Self::ParameterAddressOverflow
            | Self::ImmediateRouteCycle
            | Self::AutomationPointCollision { .. }
            | Self::DurationBelowOneFrame { .. }
            | Self::AtOrAboveNyquist { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ClockBoundaryUnit, SampleRate, prepare_snapshot, prepare_snapshot_with_block};
    use mcore_domain::{
        AutomationId, AutomationLane, AutomationPoint, BipolarValue, Bus, BusId, BusKind, BusSend,
        Clock, ClockId, ClockRelation, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, ParameterKind,
        ParameterTarget, Pitch, ProjectDocument, ProjectId, ProjectMetadata, Rational, SendId,
        Tempo, TimeUnit, Track, TrackId, Tuning, TuningId, TuningReference, UnitValue,
    };

    fn fraction(numerator: i64, denominator: u64) -> Rational {
        Rational::new(numerator, denominator).expect("test fraction must be valid")
    }

    fn note(
        id: &str,
        clock: &ClockId,
        start: Rational,
        duration: Rational,
        tuning: &TuningId,
        degree: i64,
    ) -> NoteEvent {
        NoteEvent::new(
            EventId::parse(id).expect("valid event id"),
            MusicalTime::new(clock.clone(), start, TimeUnit::Beats),
            MusicalDuration::new(duration, TimeUnit::Beats).expect("positive duration"),
            Pitch::Degree {
                tuning: tuning.clone(),
                degree,
            },
            UnitValue::new(Rational::ONE).expect("unit velocity"),
            BipolarValue::new(Rational::ZERO).expect("center pan"),
        )
    }

    fn document_with_notes(
        child_rate: Rational,
        child_phase: Rational,
        tempo: Rational,
        notes: Vec<NoteEvent>,
    ) -> ProjectDocument {
        let root_id = ClockId::parse("clock:root").expect("valid clock id");
        let child_id = ClockId::parse("clock:child").expect("valid clock id");
        let meter = Meter::new(7, 8).expect("valid meter");
        let tempo = Tempo::new(tempo).expect("positive tempo");
        let relation = ClockRelation::new(root_id.clone(), child_rate, child_phase)
            .expect("positive child rate");
        let tuning_id = TuningId::parse("tuning:nineteen").expect("valid tuning id");
        let tuning = Tuning::equal_division(
            tuning_id,
            19,
            Rational::from_integer(1200),
            TuningReference::new(0, Frequency::from_hertz(440).expect("positive frequency")),
        )
        .expect("valid tuning");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid instrument id");
        let bus_id = BusId::parse("bus:master").expect("valid bus id");

        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:scheduler-test").expect("valid project id"),
                "Scheduler test",
                7,
            ),
            clocks: vec![
                Clock::new(root_id, tempo, meter, None),
                Clock::new(child_id.clone(), tempo, meter, Some(relation)),
            ],
            tunings: vec![tuning],
            audio_assets: vec![],
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            sends: vec![],
            automation: vec![],
            tracks: vec![Track::new(
                TrackId::parse("track:test").expect("valid track id"),
                child_id,
                instrument_id,
                bus_id,
                notes,
            )],
            arrangement: None,
        }
    }

    #[test]
    fn five_child_beats_span_exactly_seven_parent_beats() {
        let child = ClockId::parse("clock:child").expect("valid id");
        let tuning = TuningId::parse("tuning:nineteen").expect("valid id");
        let document = document_with_notes(
            fraction(5, 7),
            Rational::ZERO,
            Rational::from_integer(120),
            vec![note(
                "event:five",
                &child,
                Rational::from_integer(5),
                fraction(1, 5),
                &tuning,
                0,
            )],
        );

        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("schedule must compile");
        let event = &snapshot.notes()[0];
        assert_eq!(event.start_frame(), 168_000);
        assert_eq!(event.end_frame(), 174_720);
    }

    #[test]
    fn one_third_phase_is_measured_in_parent_beats() {
        let child = ClockId::parse("clock:child").expect("valid id");
        let tuning = TuningId::parse("tuning:nineteen").expect("valid id");
        let document = document_with_notes(
            fraction(5, 7),
            fraction(1, 3),
            Rational::from_integer(120),
            vec![note(
                "event:phase",
                &child,
                Rational::ZERO,
                fraction(1, 5),
                &tuning,
                0,
            )],
        );

        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("schedule must compile");
        assert_eq!(snapshot.notes()[0].start_frame(), 8_000);
    }

    #[test]
    fn derived_clock_boundaries_keep_exact_rate_and_phase() {
        let child_id = ClockId::parse("clock:child").expect("valid clock id");
        let tuning_id = TuningId::parse("tuning:nineteen").expect("valid tuning id");
        let document = document_with_notes(
            fraction(5, 7),
            fraction(1, 3),
            Rational::from_integer(120),
            vec![note(
                "event:boundary",
                &child_id,
                Rational::ZERO,
                Rational::ONE,
                &tuning_id,
                0,
            )],
        );
        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("valid schedule");

        assert_eq!(
            snapshot.next_clock_boundary(&child_id, ClockBoundaryUnit::Beat, 0),
            Ok(8_000)
        );
        assert_eq!(
            snapshot.next_clock_boundary(&child_id, ClockBoundaryUnit::Beat, 8_001),
            Ok(41_600)
        );
        assert_eq!(
            snapshot.next_clock_boundary(&child_id, ClockBoundaryUnit::Cycle, 0),
            Ok(8_000)
        );
        assert_eq!(
            snapshot.next_clock_boundary(&child_id, ClockBoundaryUnit::Cycle, 8_001),
            Ok(243_200)
        );
    }

    #[test]
    fn missing_clock_boundary_is_reported_without_guessing() {
        let child_id = ClockId::parse("clock:child").expect("valid clock id");
        let tuning_id = TuningId::parse("tuning:nineteen").expect("valid tuning id");
        let document = document_with_notes(
            Rational::ONE,
            Rational::ZERO,
            Rational::from_integer(120),
            vec![note(
                "event:boundary",
                &child_id,
                Rational::ZERO,
                Rational::ONE,
                &tuning_id,
                0,
            )],
        );
        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("valid schedule");
        let missing = ClockId::parse("clock:missing").expect("valid clock id");

        assert!(
            snapshot
                .next_clock_boundary(&missing, ClockBoundaryUnit::Beat, 0)
                .is_err()
        );
    }

    #[test]
    fn fifth_boundaries_are_rounded_from_exact_positions_not_accumulated() {
        let child = ClockId::parse("clock:child").expect("valid id");
        let tuning = TuningId::parse("tuning:nineteen").expect("valid id");
        let starts = (0..=5)
            .map(|index| {
                note(
                    &format!("event:fifth-{index}"),
                    &child,
                    fraction(index, 5),
                    fraction(1, 100),
                    &tuning,
                    0,
                )
            })
            .collect();
        let document = document_with_notes(
            Rational::ONE,
            Rational::ZERO,
            Rational::from_integer(137),
            starts,
        );

        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(44_100).expect("valid sample rate"),
        )
        .expect("schedule must compile");
        let frames = snapshot
            .notes()
            .iter()
            .map(|event| event.start_frame())
            .collect::<Vec<_>>();

        assert_eq!(frames, vec![0, 3_863, 7_726, 11_588, 15_451, 19_314]);
        assert_ne!(frames[5], frames[1] * 5);
    }

    #[test]
    fn thirds_and_nineteen_edo_retain_their_independent_meaning() {
        let child = ClockId::parse("clock:child").expect("valid id");
        let tuning = TuningId::parse("tuning:nineteen").expect("valid id");
        let document = document_with_notes(
            Rational::ONE,
            Rational::ZERO,
            Rational::from_integer(120),
            vec![
                note(
                    "event:third",
                    &child,
                    fraction(1, 3),
                    fraction(1, 3),
                    &tuning,
                    19,
                ),
                note(
                    "event:negative-period",
                    &child,
                    fraction(2, 3),
                    fraction(1, 3),
                    &tuning,
                    -19,
                ),
            ],
        );

        let snapshot = prepare_snapshot(
            &document,
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("schedule must compile");
        assert_eq!(snapshot.notes()[0].start_frame(), 8_000);
        assert_eq!(snapshot.notes()[1].start_frame(), 16_000);
        assert!((snapshot.notes()[0].frequency_hz() - 880.0).abs() < 1e-9);
        assert!((snapshot.notes()[1].frequency_hz() - 220.0).abs() < 1e-9);
    }

    #[test]
    fn mixer_paths_become_numeric_addresses_and_block_delays() {
        let child = ClockId::parse("clock:child").expect("clock");
        let tuning = TuningId::parse("tuning:nineteen").expect("tuning");
        let mut document = document_with_notes(
            Rational::ONE,
            Rational::ZERO,
            Rational::from_integer(120),
            vec![note(
                "event:mixer",
                &child,
                Rational::ZERO,
                Rational::ONE,
                &tuning,
                0,
            )],
        );
        let master = BusId::parse("bus:master").expect("bus");
        let channel = BusId::parse("bus:channel").expect("bus");
        let aux = BusId::parse("bus:aux").expect("bus");
        let unit = UnitValue::new(Rational::ONE).expect("unit");
        let center = BipolarValue::new(Rational::ZERO).expect("center");
        document.buses = vec![
            Bus::with_mixer(master.clone(), BusKind::Master, None, unit, center),
            Bus::with_mixer(
                channel.clone(),
                BusKind::Channel,
                Some(master.clone()),
                unit,
                center,
            ),
            Bus::with_mixer(aux.clone(), BusKind::Aux, Some(master), unit, center),
        ];
        let track = &document.tracks[0];
        document.tracks[0] = Track::new(
            track.id().clone(),
            track.default_clock().clone(),
            track.instrument().clone(),
            channel.clone(),
            track.notes().to_vec(),
        );
        document.sends = vec![
            BusSend::new(
                SendId::parse("send:forward").expect("send"),
                channel.clone(),
                aux.clone(),
                UnitValue::new(fraction(1, 2)).expect("gain"),
                0,
            ),
            BusSend::new(
                SendId::parse("send:return").expect("send"),
                aux,
                channel.clone(),
                UnitValue::new(fraction(1, 4)).expect("gain"),
                2,
            ),
        ];
        let clock = document.clocks[0].id().clone();
        let target = ParameterTarget::new(channel.clone(), ParameterKind::Gain);
        document.automation = ["slow", "fast"]
            .into_iter()
            .map(|name| {
                AutomationLane::new(
                    AutomationId::parse(format!("automation:{name}")).expect("lane"),
                    target.clone(),
                    clock.clone(),
                    BipolarValue::new(fraction(1, 4)).expect("depth"),
                    vec![
                        AutomationPoint::new(Rational::ZERO, center),
                        AutomationPoint::new(Rational::ONE, center),
                    ],
                )
            })
            .collect();

        let snapshot =
            prepare_snapshot_with_block(&document, SampleRate::new(48_000).expect("rate"), 128)
                .expect("schedule");
        let address = snapshot
            .mixer()
            .parameter_address(&channel, ParameterKind::Gain)
            .expect("numeric address");

        assert_eq!(snapshot.mixer().buses().len(), 3);
        assert_eq!(snapshot.mixer().routes().len(), 4);
        assert_eq!(snapshot.mixer().total_delay_frames(), 256);
        assert_eq!(snapshot.mixer().automation()[0].target(), address);
        assert_eq!(snapshot.mixer().automation()[1].target(), address);
    }
}
