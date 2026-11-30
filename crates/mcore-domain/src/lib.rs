//! Fundamental, UI-independent musical contracts used by MCORE.
//!
//! This crate deliberately has no audio backend, parser, file watcher, or GUI.
//! Those layers may depend on the domain model; the domain model must not depend
//! on them.

#![forbid(unsafe_code)]

mod control;
mod document;
mod graph;
mod pulse;
pub use control::{ControlCurve, MAX_CONTROL_POINTS};
pub use graph::{DspNode, GraphSpec, MAX_DSP_NODES};
pub use pulse::PulseSpec;
mod id;
mod pitch;
mod time;
mod value;

pub use document::{
    ArrangementGraph, ArrangementSection, ArrangementTransition, ArrangementTransitionKind,
    Articulation, AudioAsset, AutomationLane, AutomationPoint, BodyMode, BodyModel, Bus, BusKind,
    BusSend, Clock, ClockRelation, DocumentError, EXPERIMENTAL_FORMAT_VERSION, EventOrigin,
    GESTURE_LANES, GestureLane, GesturePoint, Instrument, InstrumentKind, Meter, NoteEvent,
    ParameterKind, ParameterTarget, PartialTarget, PerformanceGesture, ProjectDocument,
    ProjectMetadata, Reverb, Timbre, Track,
};
pub use id::{
    ArrangementId, AudioAssetId, AutomationId, BusId, ClockId, EventId, IdError, InstrumentId,
    ProjectId, SectionId, SendId, TrackId, TuningId,
};
pub use pitch::{Frequency, Interval, Pitch, PitchError, Tuning, TuningReference};
pub use time::{MusicalDuration, MusicalTime, Rational, RationalError, Tempo, TimeError, TimeUnit};
pub use value::{BipolarValue, UnitValue, ValueError};
