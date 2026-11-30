//! UI-independent application services for editing one MCORE document.
//!
//! CLI, browser, and future native views send structured commands here. The
//! service owns revision checks, source-preserving edits, undo/redo, validation,
//! materialization, external-change detection, and atomic persistence.

#![forbid(unsafe_code)]

mod session;
pub use session::{EditingSession, SourceBuffers, ValidationInput, ValidationResult};

use mcore_domain::{
    ArrangementTransitionKind, BipolarValue, BusKind, EventOrigin, Pitch, ProjectDocument,
    Rational, UnitValue,
};
use mcore_language::{
    Declaration, Diagnostic, Expression, SyntaxTree, TextSpan, TrackStatement, compile, parse,
};
use mcore_project::{LoadedProject, ProjectManifest, load_project};
use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_HISTORY: usize = 256;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ApplicationCommand {
    AddEvent {
        track_id: String,
        position: Rational,
        duration: Rational,
        degree: i64,
        velocity: Rational,
        pan: Rational,
        source_event: Option<String>,
        performance: mcore_domain::PerformanceGesture,
    },
    SetBusPan {
        bus_id: String,
        pan: Rational,
    },
    SetBusOutput {
        bus_id: String,
        output: String,
    },
    SetTrackOutput {
        track_id: String,
        output: String,
    },
    SetSendGain {
        send_id: String,
        gain: Rational,
    },
    SetSendDestination {
        send_id: String,
        destination: String,
    },
    SetAutomationPoint {
        lane_id: String,
        index: usize,
        position: Rational,
        value: Rational,
    },
    SetBusGain {
        bus_id: String,
        gain: Rational,
    },
    SetEventPosition {
        event_id: String,
        position: Rational,
    },
    SetEventDegree {
        event_id: String,
        degree: i64,
    },
    SetEventDuration {
        event_id: String,
        duration: Rational,
    },
    SetEventVelocity {
        event_id: String,
        velocity: Rational,
    },
    SetEventPan {
        event_id: String,
        pan: Rational,
    },
    DeleteEvent {
        event_id: String,
    },
    MaterializeTrack {
        track_id: String,
    },
    Undo,
    Redo,
    Save,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandResult {
    pub revision: u64,
    pub changed: bool,
    pub saved: bool,
    pub created_track_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplicationSnapshot {
    pub revision: u64,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub project_id: String,
    pub title: String,
    pub buses: Vec<BusView>,
    pub tracks: Vec<TrackView>,
    pub arrangement: Option<ArrangementView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BusView {
    pub id: String,
    pub name: String,
    pub kind: BusKind,
    pub gain: Rational,
    pub pan: Rational,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackView {
    pub id: String,
    pub name: String,
    pub instrument_id: String,
    pub output_bus_id: String,
    pub notes: Vec<NoteView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoteView {
    pub id: String,
    pub position: Rational,
    pub duration: Rational,
    pub degree: Option<i64>,
    pub velocity: Rational,
    pub pan: Rational,
    pub editable: bool,
    pub source_event_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementView {
    pub id: String,
    pub clock_id: String,
    pub start_section_id: String,
    pub default_route: String,
    pub sections: Vec<ArrangementSectionView>,
    pub transitions: Vec<ArrangementTransitionView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementSectionView {
    pub id: String,
    pub duration: Rational,
    pub track_ids: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementTransitionView {
    pub source_section_id: String,
    pub destination_section_id: String,
    pub route: Option<String>,
    pub repeat: Option<u32>,
}

pub struct Application {
    root: PathBuf,
    manifest: ProjectManifest,
    syntax: SyntaxTree,
    document: ProjectDocument,
    source: String,
    saved_source: String,
    revision: u64,
    undo: Vec<String>,
    redo: Vec<String>,
}

impl Application {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, ApplicationError> {
        let loaded = load_project(root.as_ref()).map_err(ApplicationError::Project)?;
        if loaded.is_modular() {
            return Err(ApplicationError::InvalidSource("modular scores require direct source editing; the single-file editor cannot preserve module ownership".to_owned()));
        }
        Ok(Self::from_loaded(loaded))
    }

    fn from_loaded(loaded: LoadedProject) -> Self {
        let source = loaded.syntax().source().to_owned();
        Self {
            root: loaded.root().to_path_buf(),
            manifest: loaded.manifest().clone(),
            syntax: loaded.syntax().clone(),
            document: loaded.document().clone(),
            saved_source: source.clone(),
            source,
            revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.source != self.saved_source
    }

    pub const fn document(&self) -> &ProjectDocument {
        &self.document
    }

    pub const fn syntax(&self) -> &SyntaxTree {
        &self.syntax
    }

    pub fn snapshot(&self) -> ApplicationSnapshot {
        let buses = self
            .document
            .buses
            .iter()
            .map(|bus| BusView {
                id: bus.id().as_str().to_owned(),
                name: strip_namespace(bus.id().as_str(), "bus:"),
                kind: bus.kind(),
                gain: bus.gain().get(),
                pan: bus.pan().get(),
            })
            .collect();
        let tracks = self
            .document
            .tracks
            .iter()
            .map(|track| TrackView {
                id: track.id().as_str().to_owned(),
                name: strip_namespace(track.id().as_str(), "track:"),
                instrument_id: track.instrument().as_str().to_owned(),
                output_bus_id: track.output().as_str().to_owned(),
                notes: track
                    .notes()
                    .iter()
                    .map(|note| {
                        let (editable, source_event_id) = match note.origin() {
                            EventOrigin::Procedural => (false, None),
                            EventOrigin::Materialized { source_event } => {
                                (true, Some(source_event.as_str().to_owned()))
                            }
                        };
                        NoteView {
                            id: note.id().as_str().to_owned(),
                            position: note.start().value(),
                            duration: note.duration().value(),
                            degree: match note.pitch() {
                                Pitch::Degree { degree, .. } => Some(*degree),
                                Pitch::Relative { .. } | Pitch::Hertz(_) => None,
                            },
                            velocity: note.velocity().get(),
                            pan: note.pan().get(),
                            editable,
                            source_event_id,
                        }
                    })
                    .collect(),
            })
            .collect();
        let arrangement = self
            .document
            .arrangement
            .as_ref()
            .map(|arrangement| ArrangementView {
                id: arrangement.id().as_str().to_owned(),
                clock_id: arrangement.clock().as_str().to_owned(),
                start_section_id: arrangement.start().as_str().to_owned(),
                default_route: arrangement.default_route().to_owned(),
                sections: arrangement
                    .sections()
                    .iter()
                    .map(|section| ArrangementSectionView {
                        id: section.id().as_str().to_owned(),
                        duration: section.duration_beats(),
                        track_ids: section
                            .tracks()
                            .iter()
                            .map(|track| track.as_str().to_owned())
                            .collect(),
                    })
                    .collect(),
                transitions: arrangement
                    .transitions()
                    .iter()
                    .map(|transition| {
                        let (route, repeat) = match transition.kind() {
                            ArrangementTransitionKind::Always => (None, None),
                            ArrangementTransitionKind::Route(route) => (Some(route.clone()), None),
                            ArrangementTransitionKind::Repeat { times } => (None, Some(*times)),
                        };
                        ArrangementTransitionView {
                            source_section_id: transition.source().as_str().to_owned(),
                            destination_section_id: transition.destination().as_str().to_owned(),
                            route,
                            repeat,
                        }
                    })
                    .collect(),
            });
        ApplicationSnapshot {
            revision: self.revision,
            dirty: self.is_dirty(),
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            project_id: self.document.metadata.id.as_str().to_owned(),
            title: self.document.metadata.title.clone(),
            buses,
            tracks,
            arrangement,
        }
    }

    pub fn execute(
        &mut self,
        expected_revision: u64,
        command: ApplicationCommand,
    ) -> Result<CommandResult, ApplicationError> {
        if expected_revision != self.revision {
            return Err(ApplicationError::RevisionConflict {
                expected: expected_revision,
                actual: self.revision,
            });
        }
        match command {
            ApplicationCommand::AddEvent {
                track_id,
                position,
                duration,
                degree,
                velocity,
                pan,
                source_event,
                performance,
            } => {
                if position.is_negative()
                    || !duration.is_positive()
                    || UnitValue::new(velocity).is_err()
                    || BipolarValue::new(pan).is_err()
                    || !performance.valid()
                {
                    return Err(ApplicationError::InvalidValue(
                        "invalid note geometry or level".into(),
                    ));
                }
                let source = self.source_with_added_event(
                    &track_id,
                    position,
                    duration,
                    degree,
                    velocity,
                    pan,
                    source_event.as_deref(),
                    performance,
                )?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetBusPan { bus_id, pan } => {
                if BipolarValue::new(pan).is_err() {
                    return Err(ApplicationError::InvalidValue(
                        "bus pan must be in -1..=1".into(),
                    ));
                }
                let bus = self.bus_declaration(&bus_id)?;
                let source = self.scalar_field(bus.span, bus.pan.map(|l| l.span), "pan", pan)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetBusOutput { bus_id, output } => {
                let bus = self.bus_declaration(&bus_id)?;
                let span = bus
                    .output
                    .as_ref()
                    .ok_or_else(|| ApplicationError::NotEditable(bus_id.clone()))?
                    .span;
                let source = self.replace_bus_name(span, &output)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetTrackOutput { track_id, output } => {
                let track = self.track_declaration(&track_id)?;
                let source = self.replace_bus_name(track.output.span, &output)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetSendGain { send_id, gain } => {
                if UnitValue::new(gain).is_err() {
                    return Err(ApplicationError::InvalidValue(
                        "send gain must be in 0..=1".into(),
                    ));
                }
                let send = self.send_declaration(&send_id)?;
                let source =
                    self.scalar_field(send.span, send.gain.map(|l| l.span), "gain", gain)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetSendDestination {
                send_id,
                destination,
            } => {
                let send = self.send_declaration(&send_id)?;
                let source = self.replace_bus_name(send.destination.span, &destination)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetAutomationPoint {
                lane_id,
                index,
                position,
                value,
            } => {
                // One contiguous point replacement, never a rewrite of the lane.
                let lane = self
                    .syntax
                    .declarations()
                    .iter()
                    .find_map(|d| match d {
                        Declaration::Automation(a)
                            if a.name.text == strip_namespace(&lane_id, "automation:") =>
                        {
                            Some(a)
                        }
                        _ => None,
                    })
                    .ok_or_else(|| ApplicationError::MissingEntity(lane_id.clone()))?;
                let point = lane
                    .points
                    .get(index)
                    .ok_or_else(|| ApplicationError::MissingEntity(lane_id.clone()))?;
                // Preserve comments and whitespace between the two expressions.
                let span = TextSpan::new(point.position.span.start, point.value.span.end);
                let between = &self.source[point.position.span.end..point.value.span.start];
                let replacement = format!(
                    "{}{}{}",
                    rational_source(position),
                    between,
                    rational_source(value)
                );
                let source = replace_span(&self.source, span, &replacement)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetBusGain { bus_id, gain } => {
                if UnitValue::new(gain).is_err() {
                    return Err(ApplicationError::InvalidValue(
                        "bus gain must be in the exact range 0..=1".to_owned(),
                    ));
                }
                let source = self.source_with_bus_gain(&bus_id, gain)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetEventPosition { event_id, position } => {
                if position.numerator() < 0 {
                    return Err(ApplicationError::InvalidValue(
                        "event position must be zero or positive".to_owned(),
                    ));
                }
                let source = self.source_with_event_position(&event_id, position)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetEventDegree { event_id, degree } => {
                let source = self.source_with_event_degree(&event_id, degree)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetEventDuration { event_id, duration } => {
                if duration.numerator() <= 0 {
                    return Err(ApplicationError::InvalidValue(
                        "event duration must be positive".to_owned(),
                    ));
                }
                let source = self.source_with_event_duration(&event_id, duration)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetEventVelocity { event_id, velocity } => {
                if UnitValue::new(velocity).is_err() {
                    return Err(ApplicationError::InvalidValue(
                        "event velocity must be in the exact range 0..=1".to_owned(),
                    ));
                }
                let source = self.source_with_event_velocity(&event_id, velocity)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::SetEventPan { event_id, pan } => {
                if BipolarValue::new(pan).is_err() {
                    return Err(ApplicationError::InvalidValue(
                        "event pan must be in the exact range -1..=1".to_owned(),
                    ));
                }
                let source = self.source_with_event_pan(&event_id, pan)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::DeleteEvent { event_id } => {
                let source = self.source_without_event(&event_id)?;
                self.commit_source(source)?;
                Ok(self.changed_result(None))
            }
            ApplicationCommand::MaterializeTrack { track_id } => {
                let (source, created_track_id) = self.source_with_materialized_track(&track_id)?;
                self.commit_source(source)?;
                Ok(self.changed_result(Some(created_track_id)))
            }
            ApplicationCommand::Undo => self.undo(),
            ApplicationCommand::Redo => self.redo(),
            ApplicationCommand::Save => self.save(),
        }
    }

    fn changed_result(&self, created_track_id: Option<String>) -> CommandResult {
        CommandResult {
            revision: self.revision,
            changed: true,
            saved: false,
            created_track_id,
        }
    }

    fn bus_declaration(
        &self,
        id: &str,
    ) -> Result<&mcore_language::BusDeclaration, ApplicationError> {
        self.syntax
            .declarations()
            .iter()
            .find_map(|d| match d {
                Declaration::Bus(b) if b.name.text == strip_namespace(id, "bus:") => Some(b),
                _ => None,
            })
            .ok_or_else(|| ApplicationError::MissingEntity(id.into()))
    }
    fn track_declaration(
        &self,
        id: &str,
    ) -> Result<&mcore_language::TrackDeclaration, ApplicationError> {
        self.syntax
            .declarations()
            .iter()
            .find_map(|d| match d {
                Declaration::Track(t) if t.name.text == strip_namespace(id, "track:") => Some(t),
                _ => None,
            })
            .ok_or_else(|| ApplicationError::MissingEntity(id.into()))
    }
    fn send_declaration(
        &self,
        id: &str,
    ) -> Result<&mcore_language::SendDeclaration, ApplicationError> {
        self.syntax
            .declarations()
            .iter()
            .find_map(|d| match d {
                Declaration::Send(s) if s.name.text == strip_namespace(id, "send:") => Some(s),
                _ => None,
            })
            .ok_or_else(|| ApplicationError::MissingEntity(id.into()))
    }
    fn replace_bus_name(&self, span: TextSpan, output: &str) -> Result<String, ApplicationError> {
        let bus = self.bus_declaration(output)?;
        replace_span(&self.source, span, &bus.name.text)
    }
    fn scalar_field(
        &self,
        declaration: TextSpan,
        existing: Option<TextSpan>,
        field: &str,
        value: Rational,
    ) -> Result<String, ApplicationError> {
        let replacement = rational_source(value);
        if let Some(span) = existing {
            return replace_span(&self.source, span, &replacement);
        }
        let closing = declaration
            .end
            .checked_sub(1)
            .ok_or_else(|| ApplicationError::InvalidSource("missing closing parenthesis".into()))?;
        if self.source.as_bytes().get(closing) != Some(&b')') {
            return Err(ApplicationError::InvalidSource(
                "missing closing parenthesis".into(),
            ));
        }
        // Last significant token before ')' handles trailing commas and comments.
        let previous = self.syntax.tokens().iter().rev().find(|t| {
            t.span.start >= declaration.start && t.span.end <= closing && !t.kind.is_trivia()
        });
        let prefix = match previous.map(|t| t.kind) {
            Some(
                mcore_language::SyntaxTokenKind::Comma
                | mcore_language::SyntaxTokenKind::LeftParenthesis,
            ) => "",
            _ => ", ",
        };
        replace_span(
            &self.source,
            TextSpan::empty(closing),
            &format!("{prefix}{field}: {replacement}"),
        )
    }
    fn source_with_bus_gain(
        &self,
        bus_id: &str,
        gain: Rational,
    ) -> Result<String, ApplicationError> {
        let bus = self.bus_declaration(bus_id)?;
        self.scalar_field(bus.span, bus.gain.map(|l| l.span), "gain", gain)
    }
    fn source_with_added_event(
        &self,
        track_id: &str,
        position: Rational,
        duration: Rational,
        degree: i64,
        velocity: Rational,
        pan: Rational,
        source_event: Option<&str>,
        performance: mcore_domain::PerformanceGesture,
    ) -> Result<String, ApplicationError> {
        let track = self.track_declaration(track_id)?;
        let domain = self
            .document
            .tracks
            .iter()
            .find(|t| t.id().as_str() == track_id)
            .ok_or_else(|| ApplicationError::MissingEntity(track_id.into()))?;
        if domain.notes().len() >= 100_000 {
            return Err(ApplicationError::InvalidValue(
                "track event limit reached".into(),
            ));
        }
        let existing: std::collections::HashSet<_> =
            domain.notes().iter().map(|n| n.id().as_str()).collect();
        let (name, id) = (0..100_000)
            .find_map(|i| {
                let name = format!("gui-{i:05}");
                let id = format!("event:{}.{}", track.name.text, name);
                (!existing.contains(id.as_str())).then_some((name, id))
            })
            .ok_or(ApplicationError::MaterializationNameExhausted)?;
        // New authored events use their own stable ID as provenance. Copies retain source ID.
        let provenance = source_event.unwrap_or(&id);
        mcore_domain::EventId::parse(provenance)
            .map_err(|e| ApplicationError::InvalidValue(e.to_string()))?;
        let closing = track.span.end - 1;
        if self.source.as_bytes().get(closing) != Some(&b'}') {
            return Err(ApplicationError::InvalidSource(
                "missing closing track brace".into(),
            ));
        }
        let articulation = if performance.articulation == mcore_domain::Articulation::Normal {
            String::new()
        } else {
            format!(", articulation: {}", performance.articulation.as_str())
        };
        let pressure = if performance.pressure_start == 100 && performance.pressure_end == 100 {
            String::new()
        } else {
            format!(
                ", pressure_start: {}, pressure_end: {}",
                performance.pressure_start, performance.pressure_end
            )
        };
        replace_span(
            &self.source,
            TextSpan::empty(closing),
            &format!(
                "\n    event {name} at {} from {} = note({degree}, duration: {}, velocity: {}, pan: {}{}{}{})\n",
                rational_source(position),
                quoted(provenance),
                rational_source(duration),
                rational_source(velocity),
                rational_source(pan),
                articulation,
                pressure,
                performance_source(performance)
            ),
        )
    }

    fn source_with_event_position(
        &self,
        event_id: &str,
        position: Rational,
    ) -> Result<String, ApplicationError> {
        for declaration in self.syntax.declarations() {
            let Declaration::Track(track) = declaration else {
                continue;
            };
            for statement in &track.statements {
                if let TrackStatement::Event {
                    name,
                    position: literal,
                    ..
                } = statement
                {
                    let candidate = format!("event:{}.{}", track.name.text, name.text);
                    if candidate == event_id {
                        return replace_span(
                            &self.source,
                            literal.span,
                            &rational_source(position),
                        );
                    }
                }
            }
        }
        Err(ApplicationError::NotEditable(event_id.to_owned()))
    }

    fn source_with_event_degree(
        &self,
        event_id: &str,
        degree: i64,
    ) -> Result<String, ApplicationError> {
        let (_, _, expression) = self
            .explicit_event(event_id)
            .ok_or_else(|| ApplicationError::NotEditable(event_id.to_owned()))?;
        let Expression::Note { degree_span, .. } = expression else {
            return Err(ApplicationError::NotEditable(event_id.to_owned()));
        };
        replace_span(&self.source, *degree_span, &degree.to_string())
    }

    fn source_with_event_duration(
        &self,
        event_id: &str,
        duration: Rational,
    ) -> Result<String, ApplicationError> {
        let (_, _, expression) = self
            .explicit_event(event_id)
            .ok_or_else(|| ApplicationError::NotEditable(event_id.to_owned()))?;
        let Expression::Note {
            duration: literal, ..
        } = expression
        else {
            return Err(ApplicationError::NotEditable(event_id.to_owned()));
        };
        replace_span(&self.source, literal.span, &rational_source(duration))
    }

    fn source_with_event_velocity(
        &self,
        event_id: &str,
        velocity: Rational,
    ) -> Result<String, ApplicationError> {
        let (_, _, expression) = self
            .explicit_event(event_id)
            .ok_or_else(|| ApplicationError::NotEditable(event_id.to_owned()))?;
        let Expression::Note {
            velocity: literal,
            span,
            ..
        } = expression
        else {
            return Err(ApplicationError::InvalidSource(
                "materialized note has no explicit velocity literal".to_owned(),
            ));
        };
        self.scalar_field(*span, literal.map(|l| l.span), "velocity", velocity)
    }

    fn source_with_event_pan(
        &self,
        event_id: &str,
        pan: Rational,
    ) -> Result<String, ApplicationError> {
        let (_, _, expression) = self
            .explicit_event(event_id)
            .ok_or_else(|| ApplicationError::NotEditable(event_id.to_owned()))?;
        let Expression::Note {
            pan: literal, span, ..
        } = expression
        else {
            return Err(ApplicationError::InvalidSource(
                "materialized note has no explicit pan literal".to_owned(),
            ));
        };
        self.scalar_field(*span, literal.map(|l| l.span), "pan", pan)
    }

    fn source_without_event(&self, event_id: &str) -> Result<String, ApplicationError> {
        let (_, span, _) = self
            .explicit_event(event_id)
            .ok_or_else(|| ApplicationError::NotEditable(event_id.to_owned()))?;
        let mut start = span.start;
        let mut end = span.end;
        let line_start = self.source[..start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        if self.source[line_start..start].trim().is_empty() {
            start = line_start;
        }
        while end < self.source.len() && matches!(self.source.as_bytes()[end], b' ' | b'\t') {
            end += 1;
        }
        if self.source.as_bytes().get(end) == Some(&b'\n') {
            end += 1;
        }
        replace_span(&self.source, TextSpan::new(start, end), "")
    }

    fn explicit_event(&self, event_id: &str) -> Option<(&str, TextSpan, &Expression)> {
        for declaration in self.syntax.declarations() {
            let Declaration::Track(track) = declaration else {
                continue;
            };
            for statement in &track.statements {
                if let TrackStatement::Event {
                    name,
                    expression,
                    span,
                    ..
                } = statement
                {
                    let candidate = format!("event:{}.{}", track.name.text, name.text);
                    if candidate == event_id {
                        return Some((&track.name.text, *span, expression));
                    }
                }
            }
        }
        None
    }

    fn source_with_materialized_track(
        &self,
        track_id: &str,
    ) -> Result<(String, String), ApplicationError> {
        let track = self
            .document
            .tracks
            .iter()
            .find(|track| track.id().as_str() == track_id)
            .ok_or_else(|| ApplicationError::MissingEntity(track_id.to_owned()))?;
        if track.notes().is_empty() {
            return Err(ApplicationError::EmptyTrack(track_id.to_owned()));
        }
        let source_name = strip_namespace(track.id().as_str(), "track:");
        let mut suffix = 1u32;
        let created_name = loop {
            let candidate = format!("{source_name}-materialized-{suffix:02}");
            let candidate_id = format!("track:{candidate}");
            if !self
                .document
                .tracks
                .iter()
                .any(|item| item.id().as_str() == candidate_id)
            {
                break candidate;
            }
            suffix = suffix
                .checked_add(1)
                .ok_or(ApplicationError::MaterializationNameExhausted)?;
        };
        let tuning_id = track
            .notes()
            .iter()
            .find_map(|note| match note.pitch() {
                Pitch::Degree { tuning, .. } => Some(tuning.as_str()),
                Pitch::Relative { .. } | Pitch::Hertz(_) => None,
            })
            .ok_or_else(|| ApplicationError::UnsupportedPitch(track_id.to_owned()))?;
        if track.notes().iter().any(|note| {
            !matches!(note.pitch(), Pitch::Degree { tuning, .. } if tuning.as_str() == tuning_id)
        }) {
            return Err(ApplicationError::UnsupportedPitch(track_id.to_owned()));
        }

        let clock = strip_namespace(track.default_clock().as_str(), "clock:");
        let tuning = strip_namespace(tuning_id, "tuning:");
        let instrument = strip_namespace(track.instrument().as_str(), "instrument:");
        let output = strip_namespace(track.output().as_str(), "bus:");
        let fingerprint = source_hash(&self.source);
        let mut block = String::new();
        if !self.source.ends_with('\n') {
            block.push('\n');
        }
        block.push_str(&format!(
            "\n// materialized-from: {}; source-revision: {fingerprint:016x}\n",
            track.id().as_str()
        ));
        block.push_str(&format!(
            "track {created_name}(clock: {clock}, tuning: {tuning}, instrument: {instrument}) -> {output} {{\n"
        ));
        for (index, note) in track.notes().iter().enumerate() {
            let Pitch::Degree { degree, .. } = note.pitch() else {
                return Err(ApplicationError::UnsupportedPitch(track_id.to_owned()));
            };
            block.push_str(&format!(
                "    event e{index:05} at {} from {} = note({}, duration: {}, velocity: {}, pan: {}{}{}{})\n",
                rational_source(note.start().value()),
                quoted(note.id().as_str()),
                degree,
                rational_source(note.duration().value()),
                rational_source(note.velocity().get()),
                rational_source(note.pan().get()),
                if note.articulation() == mcore_domain::Articulation::Normal { String::new() } else { format!(", articulation: {}", note.articulation().as_str()) },
                if note.performance().pressure_start == 100 && note.performance().pressure_end == 100 {
                    String::new()
                } else {
                    format!(", pressure_start: {}, pressure_end: {}", note.performance().pressure_start, note.performance().pressure_end)
                },
                performance_source(note.performance()),
            ));
        }
        block.push_str("}\n");
        let mut source = self.source.clone();
        source.push_str(&block);
        Ok((source, format!("track:{created_name}")))
    }

    fn commit_source(&mut self, source: String) -> Result<(), ApplicationError> {
        if source == self.source {
            return Ok(());
        }
        let (syntax, document) = self.validate_source(source.clone())?;
        push_bounded(&mut self.undo, self.source.clone());
        self.redo.clear();
        self.source = source;
        self.syntax = syntax;
        self.document = document;
        self.bump_revision();
        Ok(())
    }

    fn validate_source(
        &self,
        source: String,
    ) -> Result<(SyntaxTree, ProjectDocument), ApplicationError> {
        let parsed = parse(self.entry_path().display().to_string(), source);
        if !parsed.diagnostics.is_empty() {
            return Err(ApplicationError::Diagnostics(parsed.diagnostics));
        }
        let compiled = compile(&parsed.syntax, self.manifest.metadata());
        let Some(document) = compiled.document else {
            return Err(ApplicationError::Diagnostics(compiled.diagnostics));
        };
        Ok((parsed.syntax, document))
    }

    fn undo(&mut self) -> Result<CommandResult, ApplicationError> {
        let Some(source) = self.undo.pop() else {
            return Ok(CommandResult {
                revision: self.revision,
                changed: false,
                saved: false,
                created_track_id: None,
            });
        };
        let (syntax, document) = self.validate_source(source.clone())?;
        push_bounded(&mut self.redo, self.source.clone());
        self.source = source;
        self.syntax = syntax;
        self.document = document;
        self.bump_revision();
        Ok(self.changed_result(None))
    }

    fn redo(&mut self) -> Result<CommandResult, ApplicationError> {
        let Some(source) = self.redo.pop() else {
            return Ok(CommandResult {
                revision: self.revision,
                changed: false,
                saved: false,
                created_track_id: None,
            });
        };
        let (syntax, document) = self.validate_source(source.clone())?;
        push_bounded(&mut self.undo, self.source.clone());
        self.source = source;
        self.syntax = syntax;
        self.document = document;
        self.bump_revision();
        Ok(self.changed_result(None))
    }

    fn save(&mut self) -> Result<CommandResult, ApplicationError> {
        let path = self.entry_path();
        let disk = fs::read_to_string(&path).map_err(|source| ApplicationError::Io {
            operation: "read score before save",
            path: path.clone(),
            source,
        })?;
        if disk != self.saved_source {
            return Err(ApplicationError::ExternalChange(path));
        }
        if self.source == self.saved_source {
            return Ok(CommandResult {
                revision: self.revision,
                changed: false,
                saved: true,
                created_track_id: None,
            });
        }
        atomic_write(&path, self.source.as_bytes())?;
        self.saved_source.clone_from(&self.source);
        Ok(CommandResult {
            revision: self.revision,
            changed: false,
            saved: true,
            created_track_id: None,
        })
    }

    fn entry_path(&self) -> PathBuf {
        self.root.join(self.manifest.entry())
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1).max(1);
    }
}

fn strip_namespace(value: &str, prefix: &str) -> String {
    value.strip_prefix(prefix).unwrap_or(value).to_owned()
}

fn performance_source(gesture: mcore_domain::PerformanceGesture) -> String {
    let mut out = String::new();
    for (name, value) in [
        ("string_id", u16::from(gesture.string_id)),
        ("gate_delay_ms", gesture.gate_delay_ms),
        ("gate_trim_ms", gesture.gate_trim_ms),
    ] {
        if value != 0 {
            out.push_str(&format!(", {name}: {value}"));
        }
    }
    for ((name, _, _), lane) in mcore_domain::GESTURE_LANES.iter().zip(gesture.lanes) {
        if lane.len != 0 {
            let points = lane.points[..usize::from(lane.len)]
                .iter()
                .map(|p| format!("{}, {}", p.position, p.value))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(", {name}: ({points})"));
        }
    }
    out
}

fn rational_source(value: Rational) -> String {
    if value.denominator() == 1 {
        value.numerator().to_string()
    } else {
        format!("{} / {}", value.numerator(), value.denominator())
    }
}

fn quoted(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn replace_span(
    source: &str,
    span: TextSpan,
    replacement: &str,
) -> Result<String, ApplicationError> {
    if span.start > span.end
        || span.end > source.len()
        || !source.is_char_boundary(span.start)
        || !source.is_char_boundary(span.end)
    {
        return Err(ApplicationError::InvalidSource(
            "edit span is outside UTF-8 source boundaries".to_owned(),
        ));
    }
    let mut result = String::with_capacity(source.len() - span.len() + replacement.len());
    result.push_str(&source[..span.start]);
    result.push_str(replacement);
    result.push_str(&source[span.end..]);
    Ok(result)
}

fn push_bounded(history: &mut Vec<String>, source: String) {
    if history.len() == MAX_HISTORY {
        history.remove(0);
    }
    history.push(source);
}

fn source_hash(source: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in source.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), ApplicationError> {
    let parent = path.parent().ok_or_else(|| {
        ApplicationError::InvalidSource("score entry has no parent directory".to_owned())
    })?;
    let permissions = fs::metadata(path)
        .map_err(|source| ApplicationError::Io {
            operation: "inspect score permissions",
            path: path.to_path_buf(),
            source,
        })?
        .permissions();
    for _ in 0..128 {
        let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".mcore-edit-{}-{unique}.tmp", std::process::id()));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(ApplicationError::Io {
                    operation: "create temporary score",
                    path: temp,
                    source,
                });
            }
        };
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::set_permissions(&temp, permissions.clone())?;
            fs::rename(&temp, path)?;
            Ok::<(), io::Error>(())
        })();
        if let Err(source) = result {
            let _ = fs::remove_file(&temp);
            return Err(ApplicationError::Io {
                operation: "publish edited score",
                path: path.to_path_buf(),
                source,
            });
        }
        return Ok(());
    }
    Err(ApplicationError::InvalidSource(
        "could not reserve a temporary score filename".to_owned(),
    ))
}

#[derive(Debug)]
pub enum ApplicationError {
    Project(Vec<Diagnostic>),
    Diagnostics(Vec<Diagnostic>),
    RevisionConflict {
        expected: u64,
        actual: u64,
    },
    MissingEntity(String),
    NotEditable(String),
    EmptyTrack(String),
    UnsupportedPitch(String),
    MaterializationNameExhausted,
    InvalidValue(String),
    InvalidSource(String),
    ExternalChange(PathBuf),
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for ApplicationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(diagnostics) => {
                write!(formatter, "project has {} diagnostic(s)", diagnostics.len())
            }
            Self::Diagnostics(diagnostics) => {
                let first = diagnostics
                    .first()
                    .map(|item| item.message.as_str())
                    .unwrap_or("unknown error");
                write!(
                    formatter,
                    "edit rejected by {} diagnostic(s): {first}",
                    diagnostics.len()
                )
            }
            Self::RevisionConflict { expected, actual } => write!(
                formatter,
                "editor revision conflict: client has {expected}, current revision is {actual}"
            ),
            Self::MissingEntity(id) => write!(formatter, "document has no entity {id:?}"),
            Self::NotEditable(id) => write!(
                formatter,
                "event {id:?} is procedural; materialize its track before direct editing"
            ),
            Self::EmptyTrack(id) => write!(formatter, "track {id:?} has no events to materialize"),
            Self::UnsupportedPitch(id) => write!(
                formatter,
                "track {id:?} cannot be materialized because its events do not share one degree tuning"
            ),
            Self::MaterializationNameExhausted => {
                write!(formatter, "materialized track name space exhausted")
            }
            Self::InvalidValue(message) | Self::InvalidSource(message) => {
                formatter.write_str(message)
            }
            Self::ExternalChange(path) => write!(
                formatter,
                "score changed outside the editor since it was opened: {}",
                path.display()
            ),
            Self::Io {
                operation,
                path,
                source,
            } => {
                write!(formatter, "cannot {operation} {}: {source}", path.display())
            }
        }
    }
}

impl Error for ApplicationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Application, ApplicationCommand};
    use mcore_domain::Rational;
    use mcore_project::load_project;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let unique = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir()
                .join(format!("mcore-application-{}-{unique}", std::process::id()));
            fs::create_dir_all(root.join("score")).expect("create fixture");
            fs::write(
                root.join("mcore.toml"),
                "format = \"mcore-project\"\nformat_version = 0\nproject_id = \"project:app-test\"\ntitle = \"Application Test\"\nentry = \"score/main.mcore\"\ndeterministic_seed = 7\n",
            )
            .expect("write manifest");
            fs::write(
                root.join("score/main.mcore"),
                "tuning twelve = edo(12, period: 2 / 1, reference: 440 Hz)\nclock main = tempo(120 bpm) * meter(4 / 4)\ninstrument sine = builtin.sine()\nbus master = master(gain: 1, pan: 0)\ntrack pulse(clock: main, tuning: twelve, instrument: sine) -> master {\n    play note(0, duration: 1 / 2).repeat(2)\n}\n",
            )
            .expect("write score");
            Self(root)
        }

        fn root(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bus_edit_round_trips_through_the_cli_project_loader() {
        let fixture = Fixture::new();
        let mut app = Application::open(fixture.root()).expect("open");
        app.execute(
            0,
            ApplicationCommand::SetBusGain {
                bus_id: "bus:master".to_owned(),
                gain: Rational::new(3, 4).expect("fraction"),
            },
        )
        .expect("edit");
        app.execute(1, ApplicationCommand::Save).expect("save");

        let loaded = load_project(fixture.root()).expect("CLI loader accepts saved project");
        assert_eq!(
            loaded.document().buses[0].gain().get(),
            Rational::new(3, 4).expect("fraction")
        );
    }

    #[test]
    fn materialized_notes_are_editable_and_history_is_exact() {
        let fixture = Fixture::new();
        let mut app = Application::open(fixture.root()).expect("open");
        let original = app.document().clone();
        let result = app
            .execute(
                0,
                ApplicationCommand::MaterializeTrack {
                    track_id: "track:pulse".to_owned(),
                },
            )
            .expect("materialize");
        assert_eq!(
            result.created_track_id.as_deref(),
            Some("track:pulse-materialized-01")
        );
        assert_eq!(app.document().tracks.len(), 2);
        let event_id = app.document().tracks[1].notes()[0].id().as_str().to_owned();
        app.execute(
            1,
            ApplicationCommand::SetEventDegree {
                event_id,
                degree: 7,
            },
        )
        .expect("edit materialized note");
        assert!(matches!(
            app.document().tracks[1].notes()[0].pitch(),
            mcore_domain::Pitch::Degree { degree: 7, .. }
        ));
        app.execute(2, ApplicationCommand::Undo)
            .expect("undo degree");
        app.execute(3, ApplicationCommand::Undo)
            .expect("undo materialization");
        assert_eq!(app.document(), &original);
        app.execute(4, ApplicationCommand::Redo)
            .expect("redo materialization");
        app.execute(5, ApplicationCommand::Redo)
            .expect("redo degree");
        assert!(matches!(
            app.document().tracks[1].notes()[0].pitch(),
            mcore_domain::Pitch::Degree { degree: 7, .. }
        ));
    }

    #[test]
    fn materialization_preserves_performance_gesture() {
        let fixture = Fixture::new();
        let path = fixture.root().join("score/main.mcore");
        let source = fs::read_to_string(&path)
            .expect("score")
            .replace("builtin.sine()", "builtin.synth(physical_voice: 1)")
            .replace(
                "duration: 1 / 2",
                "duration: 1 / 2, pressure_start: 28, pressure_end: 83, articulation: legato, gate_delay_ms: 10, vibrato_depth: (0, 0, 500, 15, 1000, 10)",
            );
        fs::write(path, source).expect("write performance fixture");
        let mut app = Application::open(fixture.root()).expect("open");
        let original = app.document().tracks[0].notes()[0].performance();
        app.execute(
            0,
            ApplicationCommand::MaterializeTrack {
                track_id: "track:pulse".to_owned(),
            },
        )
        .expect("materialize performance");
        assert_eq!(app.document().tracks[1].notes()[0].performance(), original);
        assert_eq!(app.document().tracks[1].notes()[1].performance(), original);
    }

    #[test]
    fn materialized_note_geometry_can_be_edited_through_one_application_api() {
        let fixture = Fixture::new();
        let mut app = Application::open(fixture.root()).expect("open");
        app.execute(
            0,
            ApplicationCommand::MaterializeTrack {
                track_id: "track:pulse".to_owned(),
            },
        )
        .expect("materialize");
        let event_id = app.document().tracks[1].notes()[0].id().as_str().to_owned();

        app.execute(
            1,
            ApplicationCommand::SetEventPosition {
                event_id: event_id.clone(),
                position: Rational::new(1, 3).expect("position"),
            },
        )
        .expect("position");
        app.execute(
            2,
            ApplicationCommand::SetEventDuration {
                event_id: event_id.clone(),
                duration: Rational::new(3, 8).expect("duration"),
            },
        )
        .expect("duration");
        app.execute(
            3,
            ApplicationCommand::SetEventVelocity {
                event_id: event_id.clone(),
                velocity: Rational::new(3, 5).expect("velocity"),
            },
        )
        .expect("velocity");
        app.execute(
            4,
            ApplicationCommand::SetEventPan {
                event_id,
                pan: Rational::new(1, 4).expect("pan"),
            },
        )
        .expect("pan");

        let note = &app.document().tracks[1].notes()[0];
        assert_eq!(note.start().value(), Rational::new(1, 3).expect("position"));
        assert_eq!(
            note.duration().value(),
            Rational::new(3, 8).expect("duration")
        );
        assert_eq!(
            note.velocity().get(),
            Rational::new(3, 5).expect("velocity")
        );
        assert_eq!(note.pan().get(), Rational::new(1, 4).expect("pan"));
    }

    #[test]
    fn application_snapshot_exposes_the_single_document_arrangement_graph() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/nonlinear-pulse");
        let app = Application::open(root).expect("open nonlinear example");
        let graph = app.snapshot().arrangement.expect("arrangement view");

        assert_eq!(graph.default_route, "full");
        assert_eq!(graph.sections.len(), 4);
        assert_eq!(graph.transitions.len(), 5);
        assert_eq!(graph.transitions[0].route.as_deref(), Some("full"));
        assert_eq!(graph.transitions[2].repeat, Some(1));
    }
}
