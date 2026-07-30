//! Fundamental, UI-independent musical contracts used by MCORE.
//!
//! This crate deliberately has no audio backend, parser, file watcher, or GUI.
//! Those layers may depend on the domain model; the domain model must not depend
//! on them.

#![forbid(unsafe_code)]

mod document;
mod id;
mod pitch;
mod time;
mod value;

pub use document::{
    AutomationLane, AutomationPoint, Bus, BusKind, BusSend, Clock, ClockRelation, DocumentError,
    EXPERIMENTAL_FORMAT_VERSION, Instrument, InstrumentKind, Meter, NoteEvent, ParameterKind,
    ParameterTarget, ProjectDocument, ProjectMetadata, Track,
};
pub use id::{
    AutomationId, BusId, ClockId, EventId, IdError, InstrumentId, ProjectId, SendId, TrackId,
    TuningId,
};
pub use pitch::{Frequency, Interval, Pitch, PitchError, Tuning, TuningReference};
pub use time::{MusicalDuration, MusicalTime, Rational, RationalError, Tempo, TimeError, TimeUnit};
pub use value::{BipolarValue, UnitValue, ValueError};
