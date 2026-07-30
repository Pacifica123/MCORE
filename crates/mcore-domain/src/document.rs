use crate::{
    BipolarValue, BusId, ClockId, EventId, InstrumentId, MusicalDuration, MusicalTime, Pitch,
    ProjectId, Rational, Tempo, TrackId, Tuning, UnitValue,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstrumentKind {
    BuiltinSine,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Instrument {
    id: InstrumentId,
    kind: InstrumentKind,
}

impl Instrument {
    pub const fn new(id: InstrumentId, kind: InstrumentKind) -> Self {
        Self { id, kind }
    }

    pub fn id(&self) -> &InstrumentId {
        &self.id
    }

    pub const fn kind(&self) -> InstrumentKind {
        self.kind
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bus {
    id: BusId,
    output: Option<BusId>,
}

impl Bus {
    pub const fn new(id: BusId, output: Option<BusId>) -> Self {
        Self { id, output }
    }

    pub fn id(&self) -> &BusId {
        &self.id
    }

    pub fn output(&self) -> Option<&BusId> {
        self.output.as_ref()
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
pub struct ProjectDocument {
    pub metadata: ProjectMetadata,
    pub clocks: Vec<Clock>,
    pub tunings: Vec<Tuning>,
    pub instruments: Vec<Instrument>,
    pub buses: Vec<Bus>,
    pub tracks: Vec<Track>,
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
        let instruments = unique_set(
            "instrument",
            self.instruments.iter().map(|item| item.id().as_str()),
        )?;
        let buses = unique_map("bus", self.buses.iter().map(|item| item.id().as_str()))?;
        unique_set("track", self.tracks.iter().map(|item| item.id().as_str()))?;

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

        for bus in &self.buses {
            if let Some(output) = bus.output() {
                if !buses.contains_key(output.as_str()) {
                    return Err(DocumentError::missing(
                        "bus",
                        bus.id().as_str(),
                        "output",
                        output.as_str(),
                    ));
                }
            }
        }
        validate_parent_chain(
            "bus",
            self.buses
                .iter()
                .map(|item| (item.id().as_str(), item.output().map(BusId::as_str))),
        )?;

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

        Ok(())
    }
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
            Self::Cycle { entity, id } => {
                write!(
                    formatter,
                    "{entity} parent chain contains a cycle at {id:?}"
                )
            }
        }
    }
}

impl Error for DocumentError {}

#[cfg(test)]
mod tests {
    use super::{
        Bus, Clock, ClockRelation, DocumentError, Instrument, InstrumentKind, Meter, NoteEvent,
        ProjectDocument, ProjectMetadata, Track,
    };
    use crate::{
        BipolarValue, BusId, ClockId, EventId, Frequency, InstrumentId, MusicalDuration,
        MusicalTime, Pitch, ProjectId, Rational, Tempo, TimeUnit, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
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
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            tracks: vec![Track::new(
                TrackId::parse("track:lead").expect("valid id"),
                child_clock,
                instrument_id,
                bus_id,
                vec![event],
            )],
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
        let first = BusId::parse("bus:first").expect("valid id");
        let second = BusId::parse("bus:second").expect("valid id");
        document.buses = vec![
            Bus::new(first.clone(), Some(second.clone())),
            Bus::new(second, Some(first)),
        ];

        assert!(matches!(
            document.validate(),
            Err(DocumentError::Cycle { entity: "bus", .. })
        ));
    }
}
