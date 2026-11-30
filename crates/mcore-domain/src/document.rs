use crate::{
    ArrangementId, AudioAssetId, AutomationId, BipolarValue, BusId, ClockId, EventId, InstrumentId,
    MusicalDuration, MusicalTime, Pitch, ProjectId, Rational, SectionId, SendId, Tempo, TrackId,
    Tuning, UnitValue,
};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

pub const EXPERIMENTAL_FORMAT_VERSION: u32 = 0;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectMetadata {
    pub format_version: u32,
    pub id: ProjectId,
    pub title: String,
    pub deterministic_seed: u64,
}

impl ProjectMetadata {
    pub fn new(id: ProjectId, title: impl Into<String>, deterministic_seed: u64) -> Self {
        Self {
            format_version: EXPERIMENTAL_FORMAT_VERSION,
            id,
            title: title.into(),
            deterministic_seed,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Meter {
    beats_per_bar: u16,
    beat_unit: u16,
}

impl Meter {
    pub fn new(beats_per_bar: u16, beat_unit: u16) -> Result<Self, DocumentError> {
        if beats_per_bar == 0 || beat_unit == 0 {
            return Err(DocumentError::InvalidMeter {
                beats_per_bar,
                beat_unit,
            });
        }
        Ok(Self {
            beats_per_bar,
            beat_unit,
        })
    }

    pub const fn beats_per_bar(self) -> u16 {
        self.beats_per_bar
    }

    pub const fn beat_unit(self) -> u16 {
        self.beat_unit
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClockRelation {
    parent: ClockId,
    rate: Rational,
    phase: Rational,
}

impl ClockRelation {
    pub fn new(parent: ClockId, rate: Rational, phase: Rational) -> Result<Self, DocumentError> {
        if !rate.is_positive() {
            return Err(DocumentError::NonPositiveClockRate(rate));
        }
        Ok(Self {
            parent,
            rate,
            phase,
        })
    }

    pub fn parent(&self) -> &ClockId {
        &self.parent
    }

    pub const fn rate(&self) -> Rational {
        self.rate
    }

    pub const fn phase(&self) -> Rational {
        self.phase
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clock {
    id: ClockId,
    tempo: Tempo,
    meter: Meter,
    relation: Option<ClockRelation>,
}

impl Clock {
    pub const fn new(
        id: ClockId,
        tempo: Tempo,
        meter: Meter,
        relation: Option<ClockRelation>,
    ) -> Self {
        Self {
            id,
            tempo,
            meter,
            relation,
        }
    }

    pub fn id(&self) -> &ClockId {
        &self.id
    }

    pub const fn tempo(&self) -> Tempo {
        self.tempo
    }

    pub const fn meter(&self) -> Meter {
        self.meter
    }

    pub fn relation(&self) -> Option<&ClockRelation> {
        self.relation.as_ref()
    }
}

/// Fixed-point acoustic parameters: Hz, milliseconds, signed gain in permille.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BodyMode {
    pub frequency_hz: u32,
    pub t60_ms: u32,
    pub signed_gain: i16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BodyModel {
    pub enabled: bool,
    pub dry_pct: u8,
    pub coupling_pct: u8,
    pub modes: [BodyMode; 32],
}

impl Default for BodyModel {
    fn default() -> Self {
        Self {
            enabled: false,
            dry_pct: 25,
            coupling_pct: 75,
            modes: [BodyMode::default(); 32],
        }
    }
}

impl BodyModel {
    /// Heuristic radiation modes, NOT a measured violin FRF.
    pub fn synthetic_violin() -> Self {
        let mut model = Self {
            enabled: true,
            ..Self::default()
        };
        let modes = [
            (280, 160, 300),
            (460, 105, -180),
            (535, 140, 250),
            (610, 90, 120),
            (720, 90, -120),
            (850, 75, 160),
            (1010, 65, 140),
            (1220, 55, -130),
            (1450, 48, 120),
            (1710, 42, 130),
            (1980, 38, -140),
            (2230, 32, 210),
            (2540, 28, 260),
            (2860, 24, -220),
            (3210, 22, 160),
            (3900, 18, 100),
        ];
        for (slot, (frequency_hz, t60_ms, signed_gain)) in model.modes.iter_mut().zip(modes) {
            *slot = BodyMode {
                frequency_hz,
                t60_ms,
                signed_gain,
            };
        }
        model
    }

    pub fn is_valid(self) -> bool {
        self.dry_pct <= 100
            && self.coupling_pct <= 100
            && u16::from(self.dry_pct) + u16::from(self.coupling_pct) <= 100
            && self.modes.iter().all(|m| {
                *m == BodyMode::default()
                    || ((20..=20000).contains(&m.frequency_hz)
                        && (1..=5000).contains(&m.t60_ms)
                        && (-1000..=1000).contains(&m.signed_gain))
            })
            && (!self.enabled || self.modes.iter().any(|m| m.signed_gain != 0))
    }
}

/// Source coefficients: signed endpoint amplitudes in permille, phase in milliradians.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PartialTarget {
    pub start: i16,
    pub end: i16,
    pub phase_mrad: i16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timbre {
    pub acoustic_body: BodyModel,
    pub partials: [Option<PartialTarget>; 32],
    /// Open-string frequencies in millihertz, low to high; all zero disables constraints.
    pub strings_mhz: [u32; 4],
    pub harmonics: u8,
    pub body_hz: u32,
    pub brightness: u8,
    pub attack_ms: u32,
    pub decay_ms: u32,
    pub release_ms: u32,
    pub vibrato_cents: u8,
    pub stiffness: u8,
    pub pick: u8,
    pub human_attack_pct: u8,
    pub human_pitch_cents: u8,
    pub human_velocity_pct: u8,
    pub phase_spread: u8,
    pub human_seed: u32,
    pub physical_voice: bool,
    pub control_ms: u32,
    pub body_drive: u8,
    pub legato: bool,
    pub glide_ms: u32,
    pub harmonic_mix: u8,
    pub noise_mix: u8,
    pub noise_color: u8,
    pub transient_mix: u8,
    pub transient_ms: u32,
    pub resonance_mix: u8,
    pub resonator1_hz: u32,
    pub resonator2_hz: u32,
    pub resonator_decay_ms: u32,
    pub brightness_end: Option<u8>,
    pub body_end: u8,
    pub excitation_start: u8,
    pub excitation_end: u8,
    pub vibrato_start_cents: Option<u8>,
    pub vibrato_rate_mhz: u32,
    pub pitch_start_cents: i16,
    pub pitch_end_cents: i16,
}

impl Default for Timbre {
    fn default() -> Self {
        Self {
            acoustic_body: BodyModel::default(),
            partials: [None; 32],
            strings_mhz: [0; 4],
            harmonics: 8,
            body_hz: 0,
            brightness: 60,
            attack_ms: 8,
            decay_ms: 0,
            release_ms: 20,
            vibrato_cents: 0,
            stiffness: 0,
            pick: 0,
            human_attack_pct: 0,
            human_pitch_cents: 0,
            human_velocity_pct: 0,
            phase_spread: 0,
            human_seed: 0,
            physical_voice: false,
            control_ms: 12,
            body_drive: 70,
            legato: false,
            glide_ms: 0,
            harmonic_mix: 100,
            noise_mix: 0,
            noise_color: 50,
            transient_mix: 0,
            transient_ms: 12,
            resonance_mix: 0,
            resonator1_hz: 0,
            resonator2_hz: 0,
            resonator_decay_ms: 100,
            brightness_end: None,
            body_end: 100,
            excitation_start: 100,
            excitation_end: 100,
            vibrato_start_cents: None,
            vibrato_rate_mhz: 5400,
            pitch_start_cents: 0,
            pitch_end_cents: 0,
        }
    }
}

impl Timbre {
    pub fn is_valid(self) -> bool {
        (self.strings_mhz == [0; 4]
            || (self.physical_voice
                && self
                    .strings_mhz
                    .iter()
                    .all(|hz| (20000..=20000000).contains(hz))
                && self.strings_mhz.windows(2).all(|p| p[0] < p[1])))
            && self.acoustic_body.is_valid()
            && (!self.acoustic_body.enabled || (self.physical_voice && self.resonance_mix == 0))
            && self.partials.iter().flatten().all(|p| {
                (-1000..=1000).contains(&p.start)
                    && (-1000..=1000).contains(&p.end)
                    && (-6284..=6284).contains(&p.phase_mrad)
            })
            && (1..=32).contains(&self.harmonics)
            && self.body_hz <= 20000
            && self.brightness <= 100
            && self.brightness_end.is_none_or(|n| n <= 100)
            && self.harmonic_mix <= 100
            && self.noise_mix <= 100
            && self.noise_color <= 100
            && self.transient_mix <= 100
            && (1..=1000).contains(&self.transient_ms)
            && self.resonance_mix <= 100
            && self.resonator1_hz <= 20000
            && self.resonator2_hz <= 20000
            && (1..=5000).contains(&self.resonator_decay_ms)
            && (self.resonance_mix == 0 || self.resonator1_hz > 0 || self.resonator2_hz > 0)
            && (1..=200).contains(&self.control_ms)
            && self.body_drive <= 100
            && self.glide_ms <= 2000
            && self.human_attack_pct <= 100
            && self.human_pitch_cents <= 100
            && self.human_velocity_pct <= 100
            && self.phase_spread <= 100
            && self.body_end <= 100
            && self.excitation_start <= 100
            && self.excitation_end <= 100
            && self.vibrato_cents <= 100
            && self.vibrato_start_cents.is_none_or(|n| n <= 100)
            && (100..=20000).contains(&self.vibrato_rate_mhz)
            && (-1200..=1200).contains(&self.pitch_start_cents)
            && (-1200..=1200).contains(&self.pitch_end_cents)
            && self.stiffness <= 100
            && self.pick <= 100
            && self.attack_ms <= 60000
            && self.decay_ms <= 60000
            && self.release_ms <= 60000
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstrumentKind {
    Graph(std::sync::Arc<crate::GraphSpec>),
    Pulse(crate::PulseSpec),
    Synth(Timbre),
    BuiltinSine,
    BuiltinPhysics,
    BuiltinGuitar,
    BuiltinSampler,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioAsset {
    id: AudioAssetId,
    relative_path: String,
}

impl AudioAsset {
    pub fn new(id: AudioAssetId, relative_path: impl Into<String>) -> Self {
        Self {
            id,
            relative_path: relative_path.into(),
        }
    }

    pub fn id(&self) -> &AudioAssetId {
        &self.id
    }

    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Instrument {
    id: InstrumentId,
    kind: InstrumentKind,
    pub root_hz: Option<std::num::NonZeroU32>,
    audio_asset: Option<AudioAssetId>,
}

impl Instrument {
    pub const fn new(id: InstrumentId, kind: InstrumentKind) -> Self {
        Self {
            id,
            kind,
            root_hz: None,
            audio_asset: None,
        }
    }

    pub const fn sampler(id: InstrumentId, audio_asset: AudioAssetId) -> Self {
        Self {
            id,
            kind: InstrumentKind::BuiltinSampler,
            root_hz: None,
            audio_asset: Some(audio_asset),
        }
    }

    pub fn id(&self) -> &InstrumentId {
        &self.id
    }

    pub fn kind(&self) -> InstrumentKind {
        self.kind.clone()
    }

    pub const fn audio_asset(&self) -> Option<&AudioAssetId> {
        self.audio_asset.as_ref()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BusKind {
    Master,
    Channel,
    Group,
    Aux,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reverb {
    pub mix: u8,
    pub decay_ms: u32,
    pub damping: u8,
    pub diffusion: u8,
}

impl Default for Reverb {
    fn default() -> Self {
        Self {
            mix: 0,
            decay_ms: 1800,
            damping: 45,
            diffusion: 70,
        }
    }
}

impl Reverb {
    pub fn is_valid(self) -> bool {
        self.mix <= 100
            && (100..=12000).contains(&self.decay_ms)
            && self.damping <= 100
            && self.diffusion <= 100
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bus {
    id: BusId,
    kind: BusKind,
    output: Option<BusId>,
    gain: UnitValue,
    pan: BipolarValue,
    reverb: Reverb,
}

impl Bus {
    /// Compatibility constructor for documents created before the mixer stage.
    ///
    /// A terminal bus is treated as the master. A routed bus is treated as a
    /// group. New code should use [`Self::with_mixer`].
    pub fn new(id: BusId, output: Option<BusId>) -> Self {
        let kind = if output.is_none() {
            BusKind::Master
        } else {
            BusKind::Group
        };
        Self::with_mixer(
            id,
            kind,
            output,
            UnitValue::new(Rational::ONE).expect("constant unit gain"),
            BipolarValue::new(Rational::ZERO).expect("constant center pan"),
        )
    }

    pub const fn with_mixer(
        id: BusId,
        kind: BusKind,
        output: Option<BusId>,
        gain: UnitValue,
        pan: BipolarValue,
    ) -> Self {
        Self {
            id,
            kind,
            output,
            gain,
            pan,
            reverb: Reverb {
                mix: 0,
                decay_ms: 1800,
                damping: 45,
                diffusion: 70,
            },
        }
    }

    pub const fn with_reverb(mut self, reverb: Reverb) -> Self {
        self.reverb = reverb;
        self
    }

    pub const fn reverb(&self) -> Reverb {
        self.reverb
    }

    pub fn id(&self) -> &BusId {
        &self.id
    }

    pub const fn kind(&self) -> BusKind {
        self.kind
    }

    pub fn output(&self) -> Option<&BusId> {
        self.output.as_ref()
    }

    pub const fn gain(&self) -> UnitValue {
        self.gain
    }

    pub const fn pan(&self) -> BipolarValue {
        self.pan
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BusSend {
    id: SendId,
    source: BusId,
    destination: BusId,
    gain: UnitValue,
    pub musical_delay: Option<(ClockId, MusicalDuration)>,
    delay_blocks: u32,
}

impl BusSend {
    pub const fn new(
        id: SendId,
        source: BusId,
        destination: BusId,
        gain: UnitValue,
        delay_blocks: u32,
    ) -> Self {
        Self {
            id,
            source,
            destination,
            gain,
            musical_delay: None,
            delay_blocks,
        }
    }

    pub fn id(&self) -> &SendId {
        &self.id
    }

    pub fn source(&self) -> &BusId {
        &self.source
    }

    pub fn destination(&self) -> &BusId {
        &self.destination
    }

    pub const fn gain(&self) -> UnitValue {
        self.gain
    }

    pub const fn delay_blocks(&self) -> u32 {
        self.delay_blocks
    }

    pub const fn is_delayed(&self) -> bool {
        self.delay_blocks > 0 || self.musical_delay.is_some()
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ParameterKind {
    Gain,
    Pan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParameterTarget {
    bus: BusId,
    kind: ParameterKind,
}

impl ParameterTarget {
    pub const fn new(bus: BusId, kind: ParameterKind) -> Self {
        Self { bus, kind }
    }

    pub fn bus(&self) -> &BusId {
        &self.bus
    }

    pub const fn kind(&self) -> ParameterKind {
        self.kind
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomationPoint {
    position_beats: Rational,
    value: BipolarValue,
}

impl AutomationPoint {
    pub const fn new(position_beats: Rational, value: BipolarValue) -> Self {
        Self {
            position_beats,
            value,
        }
    }

    pub const fn position_beats(self) -> Rational {
        self.position_beats
    }

    pub const fn value(self) -> BipolarValue {
        self.value
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutomationLane {
    id: AutomationId,
    target: ParameterTarget,
    clock: ClockId,
    depth: BipolarValue,
    points: Vec<AutomationPoint>,
}

impl AutomationLane {
    pub fn new(
        id: AutomationId,
        target: ParameterTarget,
        clock: ClockId,
        depth: BipolarValue,
        points: Vec<AutomationPoint>,
    ) -> Self {
        Self {
            id,
            target,
            clock,
            depth,
            points,
        }
    }

    pub fn id(&self) -> &AutomationId {
        &self.id
    }

    pub const fn target(&self) -> &ParameterTarget {
        &self.target
    }

    pub fn clock(&self) -> &ClockId {
        &self.clock
    }

    pub const fn depth(&self) -> BipolarValue {
        self.depth
    }

    pub fn points(&self) -> &[AutomationPoint] {
        &self.points
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Articulation {
    #[default]
    Normal,
    Accent,
    Staccato,
    Tenuto,
    Legato,
}

impl Articulation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Accent => "accent",
            Self::Staccato => "staccato",
            Self::Tenuto => "tenuto",
            Self::Legato => "legato",
        }
    }
}

/// Piecewise-linear performer trajectory; positions are in gate permille.
/// Value units are defined by the lane (see GESTURE_LANES).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GesturePoint {
    pub position: u16,
    pub value: i16,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GestureLane {
    pub len: u8,
    pub points: [GesturePoint; 8],
}

pub const GESTURE_LANES: [(&str, i16, i16); 10] = [
    ("excitation_curve", 0, 100),
    ("brightness_curve", 0, 100),
    ("noise_curve", 0, 100),
    ("pitch_curve", -1200, 1200),
    ("vibrato_depth", 0, 100),
    ("vibrato_rate", 100, 20000),
    ("attack_curve", 0, 100),
    ("bow_speed", 0, 100),
    ("bow_force", 0, 100),
    ("bow_position", 0, 100),
];

impl GestureLane {
    pub fn valid(self, min: i16, max: i16) -> bool {
        let len = usize::from(self.len);
        if len == 0 {
            return true;
        }
        if !(2..=8).contains(&len) {
            return false;
        }
        let points = &self.points[..len];
        points[0].position == 0
            && points[len - 1].position == 1000
            && points.iter().all(|p| (min..=max).contains(&p.value))
            && points
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position)
    }

    pub fn value(&self, progress: f64, default: f64) -> f64 {
        if self.len == 0 {
            return default;
        }
        let points = &self.points[..usize::from(self.len).min(8)];
        let position = progress.clamp(0.0, 1.0) * 1000.0;
        for pair in points.windows(2) {
            if position <= f64::from(pair[1].position) {
                let t = (position - f64::from(pair[0].position))
                    / f64::from(pair[1].position - pair[0].position);
                return f64::from(pair[0].value) + t * f64::from(pair[1].value - pair[0].value);
            }
        }
        f64::from(points[points.len() - 1].value)
    }
}

/// Performer intent attached to a note, separate from pitch and score time.
/// Pressure is a normalized excitation control, not a physical force in newtons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PerformanceGesture {
    pub articulation: Articulation,
    pub pressure_start: u8,
    pub pressure_end: u8,
    /// 0 = unrestricted synth; 1..=4 select a physical string, low to high.
    pub string_id: u8,
    pub gate_delay_ms: u16,
    pub gate_trim_ms: u16,
    pub lanes: [GestureLane; 10],
}

impl PerformanceGesture {
    pub const DEFAULT: Self = Self {
        articulation: Articulation::Normal,
        pressure_start: 100,
        pressure_end: 100,
        string_id: 0,
        gate_delay_ms: 0,
        gate_trim_ms: 0,
        lanes: [GestureLane {
            len: 0,
            points: [GesturePoint {
                position: 0,
                value: 0,
            }; 8],
        }; 10],
    };

    pub fn has_extended_controls(self) -> bool {
        self.string_id != 0
            || self.gate_delay_ms != 0
            || self.gate_trim_ms != 0
            || self.lanes.iter().any(|lane| lane.len != 0)
    }

    pub fn valid(self) -> bool {
        self.pressure_start <= 100
            && self.pressure_end <= 100
            && self.string_id <= 4
            && self.gate_delay_ms <= 2000
            && self.gate_trim_ms <= 2000
            && self
                .lanes
                .iter()
                .zip(GESTURE_LANES)
                .all(|(lane, (_, min, max))| lane.valid(min, max))
    }
}

impl Default for PerformanceGesture {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoteEvent {
    id: EventId,
    start: MusicalTime,
    duration: MusicalDuration,
    pitch: Pitch,
    velocity: UnitValue,
    pan: BipolarValue,
    origin: EventOrigin,
    performance: PerformanceGesture,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EventOrigin {
    Procedural,
    Materialized { source_event: EventId },
}

impl NoteEvent {
    pub const fn new(
        id: EventId,
        start: MusicalTime,
        duration: MusicalDuration,
        pitch: Pitch,
        velocity: UnitValue,
        pan: BipolarValue,
    ) -> Self {
        Self {
            id,
            start,
            duration,
            pitch,
            velocity,
            pan,
            origin: EventOrigin::Procedural,
            performance: PerformanceGesture::DEFAULT,
        }
    }

    pub const fn materialized(
        id: EventId,
        start: MusicalTime,
        duration: MusicalDuration,
        pitch: Pitch,
        velocity: UnitValue,
        pan: BipolarValue,
        source_event: EventId,
    ) -> Self {
        Self {
            id,
            start,
            duration,
            pitch,
            velocity,
            pan,
            origin: EventOrigin::Materialized { source_event },
            performance: PerformanceGesture::DEFAULT,
        }
    }

    pub fn id(&self) -> &EventId {
        &self.id
    }

    pub fn start(&self) -> &MusicalTime {
        &self.start
    }

    pub const fn duration(&self) -> MusicalDuration {
        self.duration
    }

    pub fn pitch(&self) -> &Pitch {
        &self.pitch
    }

    pub const fn velocity(&self) -> UnitValue {
        self.velocity
    }

    pub const fn pan(&self) -> BipolarValue {
        self.pan
    }

    pub const fn with_articulation(mut self, articulation: Articulation) -> Self {
        self.performance.articulation = articulation;
        self
    }

    pub const fn articulation(&self) -> Articulation {
        self.performance.articulation
    }

    pub const fn with_performance(mut self, performance: PerformanceGesture) -> Self {
        self.performance = performance;
        self
    }

    pub const fn performance(&self) -> PerformanceGesture {
        self.performance
    }

    pub const fn origin(&self) -> &EventOrigin {
        &self.origin
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    id: TrackId,
    default_clock: ClockId,
    instrument: InstrumentId,
    output: BusId,
    notes: Vec<NoteEvent>,
}

impl Track {
    pub fn new(
        id: TrackId,
        default_clock: ClockId,
        instrument: InstrumentId,
        output: BusId,
        notes: Vec<NoteEvent>,
    ) -> Self {
        Self {
            id,
            default_clock,
            instrument,
            output,
            notes,
        }
    }

    pub fn id(&self) -> &TrackId {
        &self.id
    }

    pub fn default_clock(&self) -> &ClockId {
        &self.default_clock
    }

    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    pub fn output(&self) -> &BusId {
        &self.output
    }

    pub fn notes(&self) -> &[NoteEvent] {
        &self.notes
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementSection {
    id: SectionId,
    duration_beats: Rational,
    tracks: Vec<TrackId>,
}

impl ArrangementSection {
    pub fn new(id: SectionId, duration_beats: Rational, tracks: Vec<TrackId>) -> Self {
        Self {
            id,
            duration_beats,
            tracks,
        }
    }

    pub fn id(&self) -> &SectionId {
        &self.id
    }

    pub const fn duration_beats(&self) -> Rational {
        self.duration_beats
    }

    pub fn tracks(&self) -> &[TrackId] {
        &self.tracks
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ArrangementTransitionKind {
    Always,
    Route(String),
    Repeat { times: u32 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementTransition {
    source: SectionId,
    destination: SectionId,
    kind: ArrangementTransitionKind,
}

impl ArrangementTransition {
    pub const fn new(
        source: SectionId,
        destination: SectionId,
        kind: ArrangementTransitionKind,
    ) -> Self {
        Self {
            source,
            destination,
            kind,
        }
    }

    pub fn source(&self) -> &SectionId {
        &self.source
    }

    pub fn destination(&self) -> &SectionId {
        &self.destination
    }

    pub const fn kind(&self) -> &ArrangementTransitionKind {
        &self.kind
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementGraph {
    id: ArrangementId,
    clock: ClockId,
    start: SectionId,
    default_route: String,
    sections: Vec<ArrangementSection>,
    transitions: Vec<ArrangementTransition>,
}

impl ArrangementGraph {
    pub fn new(
        id: ArrangementId,
        clock: ClockId,
        start: SectionId,
        default_route: impl Into<String>,
        sections: Vec<ArrangementSection>,
        transitions: Vec<ArrangementTransition>,
    ) -> Self {
        Self {
            id,
            clock,
            start,
            default_route: default_route.into(),
            sections,
            transitions,
        }
    }

    pub fn id(&self) -> &ArrangementId {
        &self.id
    }

    pub fn clock(&self) -> &ClockId {
        &self.clock
    }

    pub fn start(&self) -> &SectionId {
        &self.start
    }

    pub fn default_route(&self) -> &str {
        &self.default_route
    }

    pub fn sections(&self) -> &[ArrangementSection] {
        &self.sections
    }

    pub fn transitions(&self) -> &[ArrangementTransition] {
        &self.transitions
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectDocument {
    pub metadata: ProjectMetadata,
    pub clocks: Vec<Clock>,
    pub tunings: Vec<Tuning>,
    pub audio_assets: Vec<AudioAsset>,
    pub instruments: Vec<Instrument>,
    pub buses: Vec<Bus>,
    pub sends: Vec<BusSend>,
    pub automation: Vec<AutomationLane>,
    pub tracks: Vec<Track>,
    pub arrangement: Option<ArrangementGraph>,
}

impl ProjectDocument {
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.metadata.format_version != EXPERIMENTAL_FORMAT_VERSION {
            return Err(DocumentError::UnsupportedFormatVersion(
                self.metadata.format_version,
            ));
        }

        let clocks = unique_map("clock", self.clocks.iter().map(|item| item.id().as_str()))?;
        let tunings = unique_set("tuning", self.tunings.iter().map(|item| item.id().as_str()))?;
        let audio_assets = unique_set(
            "audio asset",
            self.audio_assets.iter().map(|item| item.id().as_str()),
        )?;
        let instruments = unique_set(
            "instrument",
            self.instruments.iter().map(|item| item.id().as_str()),
        )?;
        let buses = unique_map("bus", self.buses.iter().map(|item| item.id().as_str()))?;
        unique_set("send", self.sends.iter().map(|item| item.id().as_str()))?;
        unique_set(
            "automation",
            self.automation.iter().map(|item| item.id().as_str()),
        )?;
        let tracks = unique_set("track", self.tracks.iter().map(|item| item.id().as_str()))?;

        for asset in &self.audio_assets {
            if asset.relative_path().trim().is_empty() {
                return Err(DocumentError::InvalidAudioAssetPath {
                    asset_id: asset.id().as_str().to_owned(),
                });
            }
        }

        for instrument in &self.instruments {
            if let InstrumentKind::Synth(t) = instrument.kind() {
                if !t.is_valid() {
                    return Err(DocumentError::InvalidTimbre {
                        instrument_id: instrument.id().as_str().to_owned(),
                    });
                }
            }
            match (instrument.kind(), instrument.audio_asset()) {
                (
                    InstrumentKind::BuiltinSine
                    | InstrumentKind::BuiltinPhysics
                    | InstrumentKind::BuiltinGuitar
                    | InstrumentKind::Synth(_)
                    | InstrumentKind::Pulse(_)
                    | InstrumentKind::Graph(_),
                    None,
                ) => {}
                (InstrumentKind::BuiltinSampler, Some(asset))
                    if audio_assets.contains(asset.as_str()) => {}
                (InstrumentKind::BuiltinSampler, Some(asset)) => {
                    return Err(DocumentError::missing(
                        "instrument",
                        instrument.id().as_str(),
                        "audio asset",
                        asset.as_str(),
                    ));
                }
                (
                    InstrumentKind::BuiltinSine
                    | InstrumentKind::BuiltinPhysics
                    | InstrumentKind::BuiltinGuitar
                    | InstrumentKind::Synth(_)
                    | InstrumentKind::Pulse(_)
                    | InstrumentKind::Graph(_),
                    Some(_),
                )
                | (InstrumentKind::BuiltinSampler, None) => {
                    return Err(DocumentError::InvalidInstrumentAsset {
                        instrument_id: instrument.id().as_str().to_owned(),
                    });
                }
            }
        }

        for bus in &self.buses {
            if !bus.reverb().is_valid() {
                return Err(DocumentError::InvalidReverb {
                    bus_id: bus.id().as_str().to_owned(),
                });
            }
        }

        for clock in &self.clocks {
            if let Some(relation) = clock.relation() {
                if !clocks.contains_key(relation.parent().as_str()) {
                    return Err(DocumentError::missing(
                        "clock",
                        clock.id().as_str(),
                        "parent",
                        relation.parent().as_str(),
                    ));
                }
            }
        }
        validate_parent_chain(
            "clock",
            self.clocks.iter().map(|item| {
                (
                    item.id().as_str(),
                    item.relation().map(|relation| relation.parent().as_str()),
                )
            }),
        )?;

        let masters = self
            .buses
            .iter()
            .filter(|bus| bus.kind() == BusKind::Master)
            .count();
        if masters != 1 {
            return Err(DocumentError::MasterBusCount { actual: masters });
        }

        let mut immediate_routes = Vec::new();
        for bus in &self.buses {
            match (bus.kind(), bus.output()) {
                (BusKind::Master, Some(_)) => {
                    return Err(DocumentError::InvalidBusOutput {
                        bus_id: bus.id().as_str().to_owned(),
                        reason: "the master bus must not have a main output",
                    });
                }
                (BusKind::Master, None) => {}
                (_, None) => {
                    return Err(DocumentError::InvalidBusOutput {
                        bus_id: bus.id().as_str().to_owned(),
                        reason: "channel, group, and aux buses need a main output",
                    });
                }
                (_, Some(output)) => {
                    if !buses.contains_key(output.as_str()) {
                        return Err(DocumentError::missing(
                            "bus",
                            bus.id().as_str(),
                            "output",
                            output.as_str(),
                        ));
                    }
                    immediate_routes.push((bus.id().as_str(), output.as_str()));
                }
            }
        }

        for send in &self.sends {
            if !buses.contains_key(send.source().as_str()) {
                return Err(DocumentError::missing(
                    "send",
                    send.id().as_str(),
                    "source",
                    send.source().as_str(),
                ));
            }
            if !buses.contains_key(send.destination().as_str()) {
                return Err(DocumentError::missing(
                    "send",
                    send.id().as_str(),
                    "destination",
                    send.destination().as_str(),
                ));
            }
            if send.is_delayed() {
                if send.gain().get() >= Rational::ONE {
                    return Err(DocumentError::NonDecayingFeedback {
                        send_id: send.id().as_str().to_owned(),
                        gain: send.gain().get(),
                    });
                }
            } else {
                immediate_routes.push((send.source().as_str(), send.destination().as_str()));
            }
        }
        validate_acyclic_routes(
            "zero-delay bus route",
            buses.keys().copied(),
            immediate_routes.into_iter(),
        )?;

        for lane in &self.automation {
            if !buses.contains_key(lane.target().bus().as_str()) {
                return Err(DocumentError::missing(
                    "automation",
                    lane.id().as_str(),
                    "target bus",
                    lane.target().bus().as_str(),
                ));
            }
            if !clocks.contains_key(lane.clock().as_str()) {
                return Err(DocumentError::missing(
                    "automation",
                    lane.id().as_str(),
                    "clock",
                    lane.clock().as_str(),
                ));
            }
            if lane.points().is_empty() {
                return Err(DocumentError::EmptyAutomationLane {
                    lane_id: lane.id().as_str().to_owned(),
                });
            }
            let mut previous = None;
            for point in lane.points() {
                if point.position_beats().is_negative() {
                    return Err(DocumentError::NegativeAutomationPosition {
                        lane_id: lane.id().as_str().to_owned(),
                        position: point.position_beats(),
                    });
                }
                if previous.is_some_and(|value| point.position_beats() <= value) {
                    return Err(DocumentError::UnorderedAutomationPoints {
                        lane_id: lane.id().as_str().to_owned(),
                    });
                }
                previous = Some(point.position_beats());
            }
        }

        let instrument_kinds: HashMap<_, _> = self
            .instruments
            .iter()
            .map(|i| (i.id().as_str(), i.kind()))
            .collect();
        let mut event_ids = HashSet::new();
        for track in &self.tracks {
            if !clocks.contains_key(track.default_clock().as_str()) {
                return Err(DocumentError::missing(
                    "track",
                    track.id().as_str(),
                    "default_clock",
                    track.default_clock().as_str(),
                ));
            }
            if !instruments.contains(track.instrument().as_str()) {
                return Err(DocumentError::missing(
                    "track",
                    track.id().as_str(),
                    "instrument",
                    track.instrument().as_str(),
                ));
            }
            if !buses.contains_key(track.output().as_str()) {
                return Err(DocumentError::missing(
                    "track",
                    track.id().as_str(),
                    "output",
                    track.output().as_str(),
                ));
            }

            for note in track.notes() {
                let gesture = note.performance();
                let physics = matches!(
                    instrument_kinds.get(track.instrument().as_str()),
                    Some(InstrumentKind::BuiltinPhysics | InstrumentKind::BuiltinGuitar)
                );
                if physics
                    && (gesture.string_id != 0
                        || gesture.lanes.iter().any(|lane| lane.len != 0)
                        || note.pan().get() != Rational::ZERO)
                {
                    return Err(DocumentError::InvalidPerformance {
                        event_id: note.id().as_str().to_owned(),
                    });
                }
                if !gesture.valid()
                    || ((gesture.pressure_start != 100
                        || gesture.pressure_end != 100
                        || gesture.has_extended_controls())
                        && !physics
                        && !matches!(instrument_kinds.get(track.instrument().as_str()),
                            Some(InstrumentKind::Synth(t)) if t.physical_voice))
                {
                    return Err(DocumentError::InvalidPerformance {
                        event_id: note.id().as_str().to_owned(),
                    });
                }
                let guitar = matches!(
                    instrument_kinds.get(track.instrument().as_str()),
                    Some(InstrumentKind::BuiltinGuitar)
                );
                if note.articulation() != Articulation::Normal
                    && !(guitar
                        && matches!(
                            note.articulation(),
                            Articulation::Staccato | Articulation::Tenuto | Articulation::Accent
                        ))
                    && !matches!(
                        instrument_kinds.get(track.instrument().as_str()),
                        Some(InstrumentKind::Synth(_))
                    )
                {
                    return Err(DocumentError::UnsupportedArticulation {
                        event_id: note.id().as_str().to_owned(),
                    });
                }
                if !event_ids.insert(note.id().as_str()) {
                    return Err(DocumentError::duplicate("event", note.id().as_str()));
                }
                if !clocks.contains_key(note.start().clock().as_str()) {
                    return Err(DocumentError::missing(
                        "event",
                        note.id().as_str(),
                        "clock",
                        note.start().clock().as_str(),
                    ));
                }
                if let Some(tuning) = note.pitch().tuning() {
                    if !tunings.contains(tuning.as_str()) {
                        return Err(DocumentError::missing(
                            "event",
                            note.id().as_str(),
                            "tuning",
                            tuning.as_str(),
                        ));
                    }
                }
            }
        }

        if let Some(arrangement) = &self.arrangement {
            validate_arrangement(arrangement, &clocks, &tracks)?;
        }

        Ok(())
    }
}

fn validate_arrangement(
    arrangement: &ArrangementGraph,
    clocks: &HashMap<&str, ()>,
    tracks: &HashSet<&str>,
) -> Result<(), DocumentError> {
    if !clocks.contains_key(arrangement.clock().as_str()) {
        return Err(DocumentError::missing(
            "arrangement",
            arrangement.id().as_str(),
            "clock",
            arrangement.clock().as_str(),
        ));
    }
    if arrangement.default_route().trim().is_empty() {
        return Err(DocumentError::InvalidArrangement {
            arrangement_id: arrangement.id().as_str().to_owned(),
            reason: "the default route must not be empty",
        });
    }

    let sections = unique_map(
        "arrangement section",
        arrangement
            .sections()
            .iter()
            .map(|section| section.id().as_str()),
    )?;
    if sections.is_empty() {
        return Err(DocumentError::InvalidArrangement {
            arrangement_id: arrangement.id().as_str().to_owned(),
            reason: "at least one section is required",
        });
    }
    if !sections.contains_key(arrangement.start().as_str()) {
        return Err(DocumentError::missing(
            "arrangement",
            arrangement.id().as_str(),
            "start section",
            arrangement.start().as_str(),
        ));
    }

    for section in arrangement.sections() {
        if !section.duration_beats().is_positive() {
            return Err(DocumentError::InvalidArrangementSection {
                section_id: section.id().as_str().to_owned(),
                reason: "duration must be positive",
            });
        }
        if section.tracks().is_empty() {
            return Err(DocumentError::InvalidArrangementSection {
                section_id: section.id().as_str().to_owned(),
                reason: "at least one track is required",
            });
        }
        let mut section_tracks = HashSet::new();
        for track in section.tracks() {
            if !tracks.contains(track.as_str()) {
                return Err(DocumentError::missing(
                    "arrangement section",
                    section.id().as_str(),
                    "track",
                    track.as_str(),
                ));
            }
            if !section_tracks.insert(track.as_str()) {
                return Err(DocumentError::InvalidArrangementSection {
                    section_id: section.id().as_str().to_owned(),
                    reason: "the same track is listed more than once",
                });
            }
        }
    }

    let mut defaults = HashSet::new();
    let mut repeats = HashSet::new();
    let mut route_edges = HashSet::new();
    let mut route_labels = HashSet::new();
    let mut finite_edges = Vec::new();
    let mut reachable_edges = HashMap::<&str, Vec<&str>>::new();
    for transition in arrangement.transitions() {
        let source = transition.source().as_str();
        let destination = transition.destination().as_str();
        if !sections.contains_key(source) {
            return Err(DocumentError::missing(
                "arrangement transition",
                source,
                "source section",
                source,
            ));
        }
        if !sections.contains_key(destination) {
            return Err(DocumentError::missing(
                "arrangement transition",
                source,
                "destination section",
                destination,
            ));
        }
        reachable_edges.entry(source).or_default().push(destination);
        match transition.kind() {
            ArrangementTransitionKind::Always => {
                if !defaults.insert(source) {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "a section may have at most one unconditional transition",
                    });
                }
                finite_edges.push((source, destination));
            }
            ArrangementTransitionKind::Route(route) => {
                if route.trim().is_empty() {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "route condition must not be empty",
                    });
                }
                route_labels.insert(route.as_str());
                if !route_edges.insert((source, route.as_str())) {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "a section has duplicate transitions for one route",
                    });
                }
                finite_edges.push((source, destination));
            }
            ArrangementTransitionKind::Repeat { times } => {
                if *times == 0 {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "repeat count must be positive",
                    });
                }
                if source != destination {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "repeat transitions must target their own source section",
                    });
                }
                if !repeats.insert(source) {
                    return Err(DocumentError::InvalidArrangementTransition {
                        source: source.to_owned(),
                        reason: "a section may have at most one repeat transition",
                    });
                }
            }
        }
    }
    if !route_labels.is_empty() && !route_labels.contains(arrangement.default_route()) {
        return Err(DocumentError::UnknownArrangementRoute {
            arrangement_id: arrangement.id().as_str().to_owned(),
            route: arrangement.default_route().to_owned(),
        });
    }

    validate_acyclic_routes(
        "non-repeat arrangement transition",
        sections.keys().copied(),
        finite_edges.into_iter(),
    )?;

    let mut reachable = HashSet::new();
    let mut pending = vec![arrangement.start().as_str()];
    while let Some(section) = pending.pop() {
        if !reachable.insert(section) {
            continue;
        }
        if let Some(destinations) = reachable_edges.get(section) {
            pending.extend(destinations.iter().copied());
        }
    }
    if let Some(section) = arrangement
        .sections()
        .iter()
        .find(|section| !reachable.contains(section.id().as_str()))
    {
        return Err(DocumentError::UnreachableArrangementSection {
            section_id: section.id().as_str().to_owned(),
        });
    }
    Ok(())
}

fn unique_set<'a>(
    entity: &'static str,
    ids: impl Iterator<Item = &'a str>,
) -> Result<HashSet<&'a str>, DocumentError> {
    let mut result = HashSet::new();
    for id in ids {
        if !result.insert(id) {
            return Err(DocumentError::duplicate(entity, id));
        }
    }
    Ok(result)
}

fn unique_map<'a>(
    entity: &'static str,
    ids: impl Iterator<Item = &'a str>,
) -> Result<HashMap<&'a str, ()>, DocumentError> {
    let mut result = HashMap::new();
    for id in ids {
        if result.insert(id, ()).is_some() {
            return Err(DocumentError::duplicate(entity, id));
        }
    }
    Ok(result)
}

fn validate_parent_chain<'a>(
    entity: &'static str,
    relations: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<(), DocumentError> {
    let relations: HashMap<&str, Option<&str>> = relations.collect();
    for origin in relations.keys() {
        let mut visited = HashSet::new();
        let mut current = Some(*origin);
        while let Some(id) = current {
            if !visited.insert(id) {
                return Err(DocumentError::Cycle {
                    entity,
                    id: id.to_owned(),
                });
            }
            current = relations.get(id).copied().flatten();
        }
    }
    Ok(())
}

fn validate_acyclic_routes<'a>(
    entity: &'static str,
    bus_ids: impl Iterator<Item = &'a str>,
    routes: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<(), DocumentError> {
    let ids = bus_ids.collect::<Vec<_>>();
    let mut indegree = ids
        .iter()
        .map(|id| (*id, 0usize))
        .collect::<HashMap<_, _>>();
    let mut destinations = HashMap::<&str, Vec<&str>>::new();

    for (source, destination) in routes {
        destinations.entry(source).or_default().push(destination);
        let degree = indegree
            .get_mut(destination)
            .expect("route references were checked before cycle detection");
        *degree += 1;
    }

    let mut ready = indegree
        .iter()
        .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
        .collect::<Vec<_>>();
    let mut visited = 0usize;
    while let Some(source) = ready.pop() {
        visited += 1;
        if let Some(targets) = destinations.get(source) {
            for destination in targets {
                let degree = indegree
                    .get_mut(destination)
                    .expect("all destinations are known");
                *degree -= 1;
                if *degree == 0 {
                    ready.push(destination);
                }
            }
        }
    }

    if visited != ids.len() {
        let id = indegree
            .iter()
            .find_map(|(id, degree)| (*degree > 0).then_some((*id).to_owned()))
            .unwrap_or_else(|| "unknown".to_owned());
        return Err(DocumentError::Cycle { entity, id });
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DocumentError {
    UnsupportedFormatVersion(u32),
    InvalidMeter {
        beats_per_bar: u16,
        beat_unit: u16,
    },
    NonPositiveClockRate(Rational),
    DuplicateId {
        entity: &'static str,
        id: String,
    },
    MissingReference {
        owner_entity: &'static str,
        owner_id: String,
        field: &'static str,
        target_id: String,
    },
    InvalidAudioAssetPath {
        asset_id: String,
    },
    InvalidTimbre {
        instrument_id: String,
    },
    InvalidReverb {
        bus_id: String,
    },
    UnsupportedArticulation {
        event_id: String,
    },
    InvalidPerformance {
        event_id: String,
    },
    InvalidInstrumentAsset {
        instrument_id: String,
    },
    MasterBusCount {
        actual: usize,
    },
    InvalidBusOutput {
        bus_id: String,
        reason: &'static str,
    },
    NonDecayingFeedback {
        send_id: String,
        gain: Rational,
    },
    EmptyAutomationLane {
        lane_id: String,
    },
    NegativeAutomationPosition {
        lane_id: String,
        position: Rational,
    },
    UnorderedAutomationPoints {
        lane_id: String,
    },
    InvalidArrangement {
        arrangement_id: String,
        reason: &'static str,
    },
    InvalidArrangementSection {
        section_id: String,
        reason: &'static str,
    },
    InvalidArrangementTransition {
        source: String,
        reason: &'static str,
    },
    UnknownArrangementRoute {
        arrangement_id: String,
        route: String,
    },
    UnreachableArrangementSection {
        section_id: String,
    },
    Cycle {
        entity: &'static str,
        id: String,
    },
}

impl DocumentError {
    fn duplicate(entity: &'static str, id: &str) -> Self {
        Self::DuplicateId {
            entity,
            id: id.to_owned(),
        }
    }

    fn missing(
        owner_entity: &'static str,
        owner_id: &str,
        field: &'static str,
        target_id: &str,
    ) -> Self {
        Self::MissingReference {
            owner_entity,
            owner_id: owner_id.to_owned(),
            field,
            target_id: target_id.to_owned(),
        }
    }
}

impl fmt::Display for DocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormatVersion(version) => {
                write!(formatter, "unsupported project format version {version}")
            }
            Self::InvalidMeter {
                beats_per_bar,
                beat_unit,
            } => write!(
                formatter,
                "meter values must be non-zero, got {beats_per_bar}/{beat_unit}"
            ),
            Self::NonPositiveClockRate(rate) => {
                write!(
                    formatter,
                    "clock relation rate must be positive, got {rate}"
                )
            }
            Self::DuplicateId { entity, id } => {
                write!(formatter, "duplicate {entity} id {id:?}")
            }
            Self::MissingReference {
                owner_entity,
                owner_id,
                field,
                target_id,
            } => write!(
                formatter,
                "{owner_entity} {owner_id:?} references missing {field} {target_id:?}"
            ),
            Self::InvalidAudioAssetPath { asset_id } => {
                write!(formatter, "audio asset {asset_id:?} has an empty path")
            }
            Self::InvalidPerformance { event_id } => write!(
                formatter,
                "invalid performance controls for {event_id}; use documented instrument-specific control ranges (PH5 supports pressure/gate timing and centered notes only)"
            ),
            Self::UnsupportedArticulation { event_id } => write!(
                formatter,
                "articulation requires builtin.synth for {event_id}"
            ),
            Self::InvalidReverb { bus_id } => {
                write!(formatter, "invalid reverb parameters for {bus_id}")
            }
            Self::InvalidTimbre { instrument_id } => {
                write!(formatter, "invalid synth parameters for {instrument_id}")
            }
            Self::InvalidInstrumentAsset { instrument_id } => write!(
                formatter,
                "instrument {instrument_id:?} has an asset configuration incompatible with its kind"
            ),
            Self::MasterBusCount { actual } => {
                write!(
                    formatter,
                    "mixer must contain exactly one master bus, got {actual}"
                )
            }
            Self::InvalidBusOutput { bus_id, reason } => {
                write!(formatter, "bus {bus_id:?} has an invalid output: {reason}")
            }
            Self::NonDecayingFeedback { send_id, gain } => write!(
                formatter,
                "delayed send {send_id:?} must have gain below 1, got {gain}"
            ),
            Self::EmptyAutomationLane { lane_id } => {
                write!(formatter, "automation lane {lane_id:?} has no points")
            }
            Self::NegativeAutomationPosition { lane_id, position } => write!(
                formatter,
                "automation lane {lane_id:?} has a negative point position {position}"
            ),
            Self::UnorderedAutomationPoints { lane_id } => write!(
                formatter,
                "automation lane {lane_id:?} points must be strictly increasing"
            ),
            Self::InvalidArrangement {
                arrangement_id,
                reason,
            } => write!(
                formatter,
                "arrangement {arrangement_id:?} is invalid: {reason}"
            ),
            Self::InvalidArrangementSection { section_id, reason } => {
                write!(
                    formatter,
                    "arrangement section {section_id:?} is invalid: {reason}"
                )
            }
            Self::InvalidArrangementTransition { source, reason } => write!(
                formatter,
                "arrangement transition from {source:?} is invalid: {reason}"
            ),
            Self::UnknownArrangementRoute {
                arrangement_id,
                route,
            } => write!(
                formatter,
                "arrangement {arrangement_id:?} has no transition for default route {route:?}"
            ),
            Self::UnreachableArrangementSection { section_id } => write!(
                formatter,
                "arrangement section {section_id:?} is unreachable from the start"
            ),
            Self::Cycle { entity, id } => {
                write!(formatter, "{entity} graph contains a cycle at {id:?}")
            }
        }
    }
}

impl Error for DocumentError {}

#[cfg(test)]
mod tests {
    use super::{
        AutomationLane, AutomationPoint, Bus, BusKind, BusSend, Clock, ClockRelation,
        DocumentError, Instrument, InstrumentKind, Meter, NoteEvent, ParameterKind,
        ParameterTarget, ProjectDocument, ProjectMetadata, Track,
    };
    use crate::{
        AutomationId, BipolarValue, BusId, ClockId, EventId, Frequency, InstrumentId,
        MusicalDuration, MusicalTime, Pitch, ProjectId, Rational, SendId, Tempo, TimeUnit, TrackId,
        Tuning, TuningId, TuningReference, UnitValue,
    };

    fn valid_document() -> ProjectDocument {
        let main_clock = ClockId::parse("clock:main").expect("valid id");
        let child_clock = ClockId::parse("clock:five").expect("valid id");
        let tempo = Tempo::new(Rational::from_integer(120)).expect("positive tempo");
        let meter = Meter::new(7, 8).expect("valid meter");
        let child_relation = ClockRelation::new(
            main_clock.clone(),
            Rational::new(5, 7).expect("valid fraction"),
            Rational::ZERO,
        )
        .expect("positive relation");

        let tuning_id = TuningId::parse("tuning:19edo").expect("valid id");
        let tuning = Tuning::equal_division(
            tuning_id.clone(),
            19,
            Rational::from_integer(1200),
            TuningReference::new(0, Frequency::from_hertz(440).expect("positive")),
        )
        .expect("valid tuning");

        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let event = NoteEvent::new(
            EventId::parse("event:opening").expect("valid id"),
            MusicalTime::new(
                child_clock.clone(),
                Rational::new(1, 3).expect("valid fraction"),
                TimeUnit::Beats,
            ),
            MusicalDuration::new(
                Rational::new(2, 5).expect("valid fraction"),
                TimeUnit::Beats,
            )
            .expect("positive duration"),
            Pitch::Degree {
                tuning: tuning_id,
                degree: 11,
            },
            UnitValue::new(Rational::new(4, 5).expect("valid fraction")).expect("inside range"),
            BipolarValue::new(Rational::ZERO).expect("inside range"),
        );

        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:contract-test").expect("valid id"),
                "Contract test",
                42,
            ),
            clocks: vec![
                Clock::new(main_clock, tempo, meter, None),
                Clock::new(child_clock.clone(), tempo, meter, Some(child_relation)),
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
                TrackId::parse("track:lead").expect("valid id"),
                child_clock,
                instrument_id,
                bus_id,
                vec![event],
            )],
            arrangement: None,
        }
    }

    #[test]
    fn a_multi_clock_microtonal_document_is_valid() {
        valid_document().validate().expect("document must be valid");
    }

    #[test]
    fn a_missing_event_clock_is_reported_before_scheduling() {
        let mut document = valid_document();
        document.tracks[0].notes[0].start = MusicalTime::new(
            ClockId::parse("clock:missing").expect("valid id"),
            Rational::ZERO,
            TimeUnit::Beats,
        );

        assert!(matches!(
            document.validate(),
            Err(DocumentError::MissingReference {
                owner_entity: "event",
                field: "clock",
                ..
            })
        ));
    }

    #[test]
    fn cyclic_bus_routing_is_rejected() {
        let mut document = valid_document();
        let master = document.buses[0].clone();
        let first = BusId::parse("bus:first").expect("valid id");
        let second = BusId::parse("bus:second").expect("valid id");
        document.buses = vec![
            master,
            Bus::new(first.clone(), Some(second.clone())),
            Bus::new(second, Some(first)),
        ];

        assert!(matches!(
            document.validate(),
            Err(DocumentError::Cycle {
                entity: "zero-delay bus route",
                ..
            })
        ));
    }

    #[test]
    fn a_feedback_cycle_requires_an_explicit_decaying_delay() {
        let mut document = valid_document();
        let master = document.buses[0].id().clone();
        let group = BusId::parse("bus:group").expect("valid id");
        document.buses.push(Bus::with_mixer(
            group.clone(),
            BusKind::Group,
            Some(master.clone()),
            UnitValue::new(Rational::ONE).expect("unit"),
            BipolarValue::new(Rational::ZERO).expect("center"),
        ));
        document.sends.push(BusSend::new(
            SendId::parse("send:return").expect("valid id"),
            master,
            group,
            UnitValue::new(Rational::new(1, 2).expect("fraction")).expect("unit"),
            1,
        ));

        document
            .validate()
            .expect("the delayed edge breaks the immediate cycle");
    }

    #[test]
    fn multiple_lanes_may_target_the_same_numeric_parameter() {
        let mut document = valid_document();
        let clock = document.clocks[0].id().clone();
        let target = ParameterTarget::new(document.buses[0].id().clone(), ParameterKind::Gain);
        for name in ["slow", "pulse"] {
            document.automation.push(AutomationLane::new(
                AutomationId::parse(format!("automation:{name}")).expect("valid id"),
                target.clone(),
                clock.clone(),
                BipolarValue::new(Rational::new(1, 4).expect("fraction")).expect("depth"),
                vec![
                    AutomationPoint::new(
                        Rational::ZERO,
                        BipolarValue::new(Rational::ZERO).expect("value"),
                    ),
                    AutomationPoint::new(
                        Rational::ONE,
                        BipolarValue::new(Rational::ONE).expect("value"),
                    ),
                ],
            ));
        }

        document
            .validate()
            .expect("modulation sources are additive, not exclusive");
    }
}
