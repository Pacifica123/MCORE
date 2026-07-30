use crate::{
    ClockDeclaration, ClockDefinition, Declaration, Diagnostic, Expression, InstrumentKindSyntax,
    RationalLiteral, SyntaxTree, TextSpan, TrackDeclaration, TrackStatement, Transform,
};
use mcore_domain::{
    BipolarValue, Bus, BusId, Clock, ClockId, ClockRelation, EventId, Frequency, Instrument,
    InstrumentId, InstrumentKind, Meter, MusicalDuration, MusicalTime, Pitch, ProjectDocument,
    ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId, TuningReference,
    UnitValue,
};
use std::collections::{HashMap, HashSet};

const MAX_REPEAT_COUNT: u32 = 10_000;
const MAX_EVENTS_PER_TRACK: usize = 100_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompilationOutput {
    pub document: Option<ProjectDocument>,
    pub diagnostics: Vec<Diagnostic>,
}

impl CompilationOutput {
    pub fn is_valid(&self) -> bool {
        self.document.is_some() && self.diagnostics.is_empty()
    }
}

pub fn compile(syntax: &SyntaxTree, metadata: ProjectMetadata) -> CompilationOutput {
    let mut compiler = Compiler {
        syntax,
        diagnostics: Vec::new(),
    };

    let (tunings, tuning_ids) = compiler.compile_tunings();
    let (clocks, clock_ids) = compiler.compile_clocks();
    let (instruments, instrument_ids) = compiler.compile_instruments();
    let master_id = BusId::parse("bus:master").expect("constant master id is valid");
    let tracks = compiler.compile_tracks(&clock_ids, &tuning_ids, &instrument_ids, &master_id);

    let document = ProjectDocument {
        metadata,
        clocks,
        tunings,
        instruments,
        buses: vec![Bus::new(master_id, None)],
        tracks,
    };

    if compiler.diagnostics.is_empty() {
        if let Err(error) = document.validate() {
            compiler.error(
                TextSpan::new(0, syntax.source().len()),
                "MCL299",
                format!("compiled document violates a domain contract: {error}"),
            );
        }
    }

    CompilationOutput {
        document: compiler.diagnostics.is_empty().then_some(document),
        diagnostics: compiler.diagnostics,
    }
}

struct Compiler<'a> {
    syntax: &'a SyntaxTree,
    diagnostics: Vec<Diagnostic>,
}

impl Compiler<'_> {
    fn compile_tunings(&mut self) -> (Vec<Tuning>, HashMap<String, TuningId>) {
        let mut tunings = Vec::new();
        let mut ids = HashMap::new();

        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Tuning(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if ids.contains_key(&declaration.name.text) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate tuning name {:?}", declaration.name.text),
                );
                continue;
            }

            let id = match TuningId::parse(format!("tuning:{}", declaration.name.text)) {
                Ok(id) => id,
                Err(error) => {
                    self.error(
                        declaration.name.span,
                        "MCL202",
                        format!("invalid tuning identifier: {error}"),
                    );
                    continue;
                }
            };
            let Some(period) = self.rational(declaration.period) else {
                continue;
            };
            let octave = Rational::new(2, 1).expect("constant fraction is valid");
            if period != octave {
                self.error(
                    declaration.period.span,
                    "MCL203",
                    "v0 edo currently supports the exact octave period 2/1; other exact ratio periods need the generalized tuning representation",
                );
                continue;
            }
            let Some(reference_hz) = self.rational(declaration.reference_hz) else {
                continue;
            };
            let reference = match Frequency::new(reference_hz) {
                Ok(frequency) => TuningReference::new(0, frequency),
                Err(error) => {
                    self.error(declaration.reference_hz.span, "MCL204", error.to_string());
                    continue;
                }
            };
            let tuning = match Tuning::equal_division(
                id.clone(),
                declaration.divisions,
                Rational::from_integer(1200),
                reference,
            ) {
                Ok(tuning) => tuning,
                Err(error) => {
                    self.error(declaration.span, "MCL204", error.to_string());
                    continue;
                }
            };

            ids.insert(declaration.name.text.clone(), id);
            tunings.push(tuning);
        }

        (tunings, ids)
    }

    fn compile_instruments(&mut self) -> (Vec<Instrument>, HashMap<String, InstrumentId>) {
        let mut instruments = Vec::new();
        let mut ids = HashMap::new();

        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Instrument(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if ids.contains_key(&declaration.name.text) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate instrument name {:?}", declaration.name.text),
                );
                continue;
            }
            let id = match InstrumentId::parse(format!("instrument:{}", declaration.name.text)) {
                Ok(id) => id,
                Err(error) => {
                    self.error(
                        declaration.name.span,
                        "MCL202",
                        format!("invalid instrument identifier: {error}"),
                    );
                    continue;
                }
            };
            let kind = match declaration.kind {
                InstrumentKindSyntax::BuiltinSine => InstrumentKind::BuiltinSine,
            };
            instruments.push(Instrument::new(id.clone(), kind));
            ids.insert(declaration.name.text.clone(), id);
        }

        (instruments, ids)
    }

    fn compile_clocks(&mut self) -> (Vec<Clock>, HashMap<String, ClockId>) {
        let mut declarations = HashMap::new();
        let mut order = Vec::new();
        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Clock(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if declarations.contains_key(&declaration.name.text) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate clock name {:?}", declaration.name.text),
                );
                continue;
            }
            order.push(declaration.name.text.clone());
            declarations.insert(declaration.name.text.clone(), declaration);
        }

        let mut states = HashMap::new();
        let mut resolved = HashMap::new();
        for name in &order {
            resolve_clock(
                name,
                &declarations,
                &mut states,
                &mut resolved,
                &mut self.diagnostics,
                self.syntax.path(),
                self.syntax.source(),
            );
        }

        let mut clocks = Vec::new();
        let mut ids = HashMap::new();
        for name in order {
            if let Some(clock) = resolved.get(&name) {
                clocks.push(clock.clone());
                ids.insert(name, clock.id().clone());
            }
        }
        (clocks, ids)
    }

    fn compile_tracks(
        &mut self,
        clock_ids: &HashMap<String, ClockId>,
        tuning_ids: &HashMap<String, TuningId>,
        instrument_ids: &HashMap<String, InstrumentId>,
        master_id: &BusId,
    ) -> Vec<Track> {
        let mut tracks = Vec::new();
        let mut names = HashSet::new();

        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Track(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if !names.insert(declaration.name.text.clone()) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate track name {:?}", declaration.name.text),
                );
                continue;
            }
            if let Some(track) = self.compile_track(
                declaration,
                clock_ids,
                tuning_ids,
                instrument_ids,
                master_id,
            ) {
                tracks.push(track);
            }
        }

        tracks
    }

    fn compile_track(
        &mut self,
        declaration: &TrackDeclaration,
        clock_ids: &HashMap<String, ClockId>,
        tuning_ids: &HashMap<String, TuningId>,
        instrument_ids: &HashMap<String, InstrumentId>,
        master_id: &BusId,
    ) -> Option<Track> {
        let clock_name = declaration.clock.as_ref()?;
        let tuning_name = declaration.tuning.as_ref()?;
        let instrument_name = declaration.instrument.as_ref()?;

        let clock_id = match clock_ids.get(&clock_name.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    clock_name.span,
                    "MCL205",
                    format!("unknown clock {:?}", clock_name.text),
                );
                return None;
            }
        };
        let tuning_id = match tuning_ids.get(&tuning_name.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    tuning_name.span,
                    "MCL205",
                    format!("unknown tuning {:?}", tuning_name.text),
                );
                return None;
            }
        };
        let instrument_id = match instrument_ids.get(&instrument_name.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    instrument_name.span,
                    "MCL205",
                    format!("unknown instrument {:?}", instrument_name.text),
                );
                return None;
            }
        };
        if declaration.output.text != "master" {
            self.error(
                declaration.output.span,
                "MCL206",
                "v0 exposes only the implicit 'master' bus",
            );
            return None;
        }
        let track_id = match TrackId::parse(format!("track:{}", declaration.name.text)) {
            Ok(id) => id,
            Err(error) => {
                self.error(
                    declaration.name.span,
                    "MCL202",
                    format!("invalid track identifier: {error}"),
                );
                return None;
            }
        };

        let mut bindings = HashMap::new();
        let mut played = Vec::new();
        let mut play_cursor = Rational::ZERO;
        for statement in &declaration.statements {
            match statement {
                TrackStatement::Let {
                    name, expression, ..
                } => {
                    if bindings.contains_key(&name.text) {
                        self.error(
                            name.span,
                            "MCL201",
                            format!("duplicate local pattern name {:?}", name.text),
                        );
                        continue;
                    }
                    if let Some(pattern) = self.evaluate(expression, &bindings) {
                        bindings.insert(name.text.clone(), pattern);
                    }
                }
                TrackStatement::Play { expression, span } => {
                    let Some(pattern) = self.evaluate(expression, &bindings) else {
                        continue;
                    };
                    if played.len().saturating_add(pattern.events.len()) > MAX_EVENTS_PER_TRACK {
                        self.error(
                            *span,
                            "MCL207",
                            format!(
                                "track expands past the v0 safety limit of {MAX_EVENTS_PER_TRACK} note events"
                            ),
                        );
                        continue;
                    }
                    for event in pattern.events {
                        let Some(offset) = self.checked_add(play_cursor, event.offset, event.span)
                        else {
                            continue;
                        };
                        played.push(PatternEvent { offset, ..event });
                    }
                    if let Some(next) = self.checked_add(play_cursor, pattern.duration, *span) {
                        play_cursor = next;
                    }
                }
            }
        }

        let mut notes = Vec::with_capacity(played.len());
        for (index, event) in played.into_iter().enumerate() {
            let event_id =
                match EventId::parse(format!("event:{}.{index:05}", declaration.name.text)) {
                    Ok(id) => id,
                    Err(error) => {
                        self.error(
                            declaration.name.span,
                            "MCL202",
                            format!("generated event identifier is invalid: {error}"),
                        );
                        continue;
                    }
                };
            let duration = match MusicalDuration::new(event.duration, TimeUnit::Beats) {
                Ok(duration) => duration,
                Err(error) => {
                    self.error(event.span, "MCL208", error.to_string());
                    continue;
                }
            };
            let velocity = match UnitValue::new(event.velocity) {
                Ok(value) => value,
                Err(error) => {
                    self.error(event.span, "MCL209", error.to_string());
                    continue;
                }
            };
            let pan = match BipolarValue::new(event.pan) {
                Ok(value) => value,
                Err(error) => {
                    self.error(event.span, "MCL209", error.to_string());
                    continue;
                }
            };
            notes.push(mcore_domain::NoteEvent::new(
                event_id,
                MusicalTime::new(clock_id.clone(), event.offset, TimeUnit::Beats),
                duration,
                Pitch::Degree {
                    tuning: tuning_id.clone(),
                    degree: event.degree,
                },
                velocity,
                pan,
            ));
        }

        Some(Track::new(
            track_id,
            clock_id,
            instrument_id,
            master_id.clone(),
            notes,
        ))
    }

    fn evaluate(
        &mut self,
        expression: &Expression,
        bindings: &HashMap<String, Pattern>,
    ) -> Option<Pattern> {
        match expression {
            Expression::Note {
                degree,
                duration,
                velocity,
                pan,
                span,
            } => {
                let duration = self.rational(*duration)?;
                if !duration.is_positive() {
                    self.error(*span, "MCL208", "note duration must be positive");
                    return None;
                }
                let velocity = match velocity {
                    Some(value) => self.rational(*value)?,
                    None => Rational::ONE,
                };
                let pan = match pan {
                    Some(value) => self.rational(*value)?,
                    None => Rational::ZERO,
                };
                if let Err(error) = UnitValue::new(velocity) {
                    self.error(*span, "MCL209", error.to_string());
                    return None;
                }
                if let Err(error) = BipolarValue::new(pan) {
                    self.error(*span, "MCL209", error.to_string());
                    return None;
                }
                Some(Pattern {
                    events: vec![PatternEvent {
                        offset: Rational::ZERO,
                        duration,
                        degree: *degree,
                        velocity,
                        pan,
                        span: *span,
                    }],
                    duration,
                })
            }
            Expression::Rest { duration, span } => {
                let duration = self.rational(*duration)?;
                if !duration.is_positive() {
                    self.error(*span, "MCL208", "rest duration must be positive");
                    return None;
                }
                Some(Pattern {
                    events: Vec::new(),
                    duration,
                })
            }
            Expression::Sequence { items, span } => {
                let mut events = Vec::new();
                let mut cursor = Rational::ZERO;
                for item in items {
                    let pattern = self.evaluate(item, bindings)?;
                    if events.len().saturating_add(pattern.events.len()) > MAX_EVENTS_PER_TRACK {
                        self.error(
                            *span,
                            "MCL207",
                            format!(
                                "sequence expands past the v0 safety limit of {MAX_EVENTS_PER_TRACK} note events"
                            ),
                        );
                        return None;
                    }
                    for event in pattern.events {
                        let offset = self.checked_add(cursor, event.offset, event.span)?;
                        events.push(PatternEvent { offset, ..event });
                    }
                    cursor = self.checked_add(cursor, pattern.duration, *span)?;
                }
                Some(Pattern {
                    events,
                    duration: cursor,
                })
            }
            Expression::Reference(name) => match bindings.get(&name.text) {
                Some(pattern) => Some(pattern.clone()),
                None => {
                    self.error(
                        name.span,
                        "MCL210",
                        format!(
                            "unknown local pattern {:?}; declarations must appear before use",
                            name.text
                        ),
                    );
                    None
                }
            },
            Expression::Transformed {
                source, transforms, ..
            } => {
                let mut pattern = self.evaluate(source, bindings)?;
                for transform in transforms {
                    pattern = match transform {
                        Transform::Repeat { count, span } => {
                            self.repeat_pattern(pattern, *count, *span)?
                        }
                        Transform::Stretch { factor, span } => {
                            self.stretch_pattern(pattern, *factor, *span)?
                        }
                    };
                }
                Some(pattern)
            }
            Expression::Invalid { .. } => None,
        }
    }

    fn repeat_pattern(&mut self, pattern: Pattern, count: u32, span: TextSpan) -> Option<Pattern> {
        if count == 0 || count > MAX_REPEAT_COUNT {
            self.error(
                span,
                "MCL207",
                format!("repeat count must be in 1..={MAX_REPEAT_COUNT}, got {count}"),
            );
            return None;
        }
        let event_count = pattern.events.len().checked_mul(count as usize);
        if event_count.is_none_or(|count| count > MAX_EVENTS_PER_TRACK) {
            self.error(
                span,
                "MCL207",
                format!(
                    "repeat expands past the v0 safety limit of {MAX_EVENTS_PER_TRACK} note events"
                ),
            );
            return None;
        }

        let mut events = Vec::with_capacity(event_count.expect("count checked"));
        for repetition in 0..count {
            let base = self.checked_mul(
                pattern.duration,
                Rational::from_integer(i64::from(repetition)),
                span,
            )?;
            for event in &pattern.events {
                let offset = self.checked_add(base, event.offset, event.span)?;
                events.push(PatternEvent {
                    offset,
                    duration: event.duration,
                    degree: event.degree,
                    velocity: event.velocity,
                    pan: event.pan,
                    span: event.span,
                });
            }
        }
        let duration = self.checked_mul(
            pattern.duration,
            Rational::from_integer(i64::from(count)),
            span,
        )?;
        Some(Pattern { events, duration })
    }

    fn stretch_pattern(
        &mut self,
        mut pattern: Pattern,
        factor: RationalLiteral,
        span: TextSpan,
    ) -> Option<Pattern> {
        let factor = self.rational(factor)?;
        if !factor.is_positive() {
            self.error(span, "MCL208", "stretch factor must be positive");
            return None;
        }
        for event in &mut pattern.events {
            event.offset = self.checked_mul(event.offset, factor, event.span)?;
            event.duration = self.checked_mul(event.duration, factor, event.span)?;
        }
        pattern.duration = self.checked_mul(pattern.duration, factor, span)?;
        Some(pattern)
    }

    fn rational(&mut self, literal: RationalLiteral) -> Option<Rational> {
        match Rational::new(literal.numerator, literal.denominator) {
            Ok(value) => Some(value),
            Err(error) => {
                self.error(literal.span, "MCL211", error.to_string());
                None
            }
        }
    }

    fn checked_add(&mut self, left: Rational, right: Rational, span: TextSpan) -> Option<Rational> {
        match left.checked_add(right) {
            Ok(value) => Some(value),
            Err(error) => {
                self.error(span, "MCL211", error.to_string());
                None
            }
        }
    }

    fn checked_mul(&mut self, left: Rational, right: Rational, span: TextSpan) -> Option<Rational> {
        match left.checked_mul(right) {
            Ok(value) => Some(value),
            Err(error) => {
                self.error(span, "MCL211", error.to_string());
                None
            }
        }
    }

    fn error(&mut self, span: TextSpan, code: &'static str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(
            self.syntax.path(),
            self.syntax.source(),
            span,
            code,
            message,
        ));
    }
}

#[derive(Clone, Debug)]
struct Pattern {
    events: Vec<PatternEvent>,
    duration: Rational,
}

#[derive(Clone, Debug)]
struct PatternEvent {
    offset: Rational,
    duration: Rational,
    degree: i64,
    velocity: Rational,
    pan: Rational,
    span: TextSpan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClockVisitState {
    Visiting,
    Complete,
    Failed,
}

fn resolve_clock(
    name: &str,
    declarations: &HashMap<String, &ClockDeclaration>,
    states: &mut HashMap<String, ClockVisitState>,
    resolved: &mut HashMap<String, Clock>,
    diagnostics: &mut Vec<Diagnostic>,
    path: &str,
    source: &str,
) -> Option<Clock> {
    if let Some(clock) = resolved.get(name) {
        return Some(clock.clone());
    }
    match states.get(name) {
        Some(ClockVisitState::Visiting) => {
            let declaration = declarations.get(name)?;
            diagnostics.push(Diagnostic::error(
                path,
                source,
                declaration.name.span,
                "MCL212",
                format!("clock relation cycle reaches {name:?}"),
            ));
            states.insert(name.to_owned(), ClockVisitState::Failed);
            return None;
        }
        Some(ClockVisitState::Failed) => return None,
        Some(ClockVisitState::Complete) | None => {}
    }

    let declaration = *declarations.get(name)?;
    states.insert(name.to_owned(), ClockVisitState::Visiting);
    let id = match ClockId::parse(format!("clock:{}", declaration.name.text)) {
        Ok(id) => id,
        Err(error) => {
            diagnostics.push(Diagnostic::error(
                path,
                source,
                declaration.name.span,
                "MCL202",
                format!("invalid clock identifier: {error}"),
            ));
            states.insert(name.to_owned(), ClockVisitState::Failed);
            return None;
        }
    };

    let clock = match &declaration.definition {
        ClockDefinition::Root {
            tempo_bpm,
            beats_per_bar,
            beat_unit,
        } => {
            let tempo_value = rational_for_clock(*tempo_bpm, diagnostics, path, source)?;
            let tempo = match Tempo::new(tempo_value) {
                Ok(tempo) => tempo,
                Err(error) => {
                    diagnostics.push(Diagnostic::error(
                        path,
                        source,
                        tempo_bpm.span,
                        "MCL213",
                        error.to_string(),
                    ));
                    states.insert(name.to_owned(), ClockVisitState::Failed);
                    return None;
                }
            };
            let meter = match Meter::new(*beats_per_bar, *beat_unit) {
                Ok(meter) => meter,
                Err(error) => {
                    diagnostics.push(Diagnostic::error(
                        path,
                        source,
                        declaration.span,
                        "MCL213",
                        error.to_string(),
                    ));
                    states.insert(name.to_owned(), ClockVisitState::Failed);
                    return None;
                }
            };
            Clock::new(id, tempo, meter, None)
        }
        ClockDefinition::Derived {
            parent,
            rate,
            phase,
        } => {
            if !declarations.contains_key(&parent.text) {
                diagnostics.push(Diagnostic::error(
                    path,
                    source,
                    parent.span,
                    "MCL205",
                    format!("unknown parent clock {:?}", parent.text),
                ));
                states.insert(name.to_owned(), ClockVisitState::Failed);
                return None;
            }
            let parent_clock = resolve_clock(
                &parent.text,
                declarations,
                states,
                resolved,
                diagnostics,
                path,
                source,
            )?;
            let rate = rational_for_clock(*rate, diagnostics, path, source)?;
            let phase = match phase {
                Some(phase) => rational_for_clock(*phase, diagnostics, path, source)?,
                None => Rational::ZERO,
            };
            let relation = match ClockRelation::new(parent_clock.id().clone(), rate, phase) {
                Ok(relation) => relation,
                Err(error) => {
                    diagnostics.push(Diagnostic::error(
                        path,
                        source,
                        declaration.span,
                        "MCL213",
                        error.to_string(),
                    ));
                    states.insert(name.to_owned(), ClockVisitState::Failed);
                    return None;
                }
            };
            Clock::new(
                id,
                parent_clock.tempo(),
                parent_clock.meter(),
                Some(relation),
            )
        }
    };

    states.insert(name.to_owned(), ClockVisitState::Complete);
    resolved.insert(name.to_owned(), clock.clone());
    Some(clock)
}

fn rational_for_clock(
    literal: RationalLiteral,
    diagnostics: &mut Vec<Diagnostic>,
    path: &str,
    source: &str,
) -> Option<Rational> {
    match Rational::new(literal.numerator, literal.denominator) {
        Ok(value) => Some(value),
        Err(error) => {
            diagnostics.push(Diagnostic::error(
                path,
                source,
                literal.span,
                "MCL211",
                error.to_string(),
            ));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::compile;
    use crate::parse;
    use mcore_domain::{ProjectId, ProjectMetadata, Rational};

    const SCORE: &str = r#"
tuning nineteen = edo(19, period: 2/1, reference: 440 Hz)
clock main = tempo(120 bpm) * meter(7/8)
clock five = main.rate(5/7)
instrument pulse = builtin.sine()
track glass(clock: five, tuning: nineteen, instrument: pulse) -> master {
    let cell = seq(
        note(0, duration: 1/5),
        note(7, duration: 1/5, velocity: 4/5, pan: -1/2),
        rest(duration: 1/5),
        note(11, duration: 2/5),
    )
    play cell.repeat(7).stretch(5/4)
}
"#;

    fn metadata() -> ProjectMetadata {
        ProjectMetadata::new(
            ProjectId::parse("project:compile-test").expect("valid id"),
            "Compile test",
            42,
        )
    }

    #[test]
    fn hybrid_score_compiles_to_exact_domain_document() {
        let parsed = parse("score/main.mcore", SCORE);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);

        let compiled = compile(&parsed.syntax, metadata());
        assert!(
            compiled.diagnostics.is_empty(),
            "{:#?}",
            compiled.diagnostics
        );
        let document = compiled.document.expect("valid document");
        assert_eq!(document.tunings[0].steps().len(), 19);
        assert_eq!(
            document.clocks[1].relation().expect("derived").rate(),
            Rational::new(5, 7).expect("valid")
        );
        assert_eq!(document.tracks[0].notes().len(), 21);
        assert_eq!(
            document.tracks[0].notes()[1].duration().value(),
            Rational::new(1, 4).expect("1/5 stretched by 5/4")
        );
        assert_eq!(
            document.tracks[0].notes()[1].pan().get(),
            Rational::new(-1, 2).expect("valid")
        );
    }

    #[test]
    fn unknown_reference_is_a_source_diagnostic() {
        let broken = SCORE.replace("clock: five", "clock: missing");
        let parsed = parse("score/main.mcore", broken);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);

        let compiled = compile(&parsed.syntax, metadata());
        assert!(compiled.document.is_none());
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "MCL205")
        );
    }

    #[test]
    fn invalid_repeated_note_value_reports_the_source_once() {
        let broken = SCORE.replace("velocity: 4/5", "velocity: 6/5");
        let parsed = parse("score/main.mcore", broken);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);

        let compiled = compile(&parsed.syntax, metadata());
        assert!(compiled.document.is_none());
        assert_eq!(
            compiled
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "MCL209")
                .count(),
            1
        );
    }
}
