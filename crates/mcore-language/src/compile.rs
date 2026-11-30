use crate::{
    ArrangementDeclaration, ArrangementTransitionKindSyntax, AutomationDeclaration, BusKindSyntax,
    ClockDeclaration, ClockDefinition, Declaration, Diagnostic, Expression, Generator,
    InstrumentKindSyntax, ParameterKindSyntax, RationalLiteral, SendDeclaration, SyntaxTree,
    TextSpan, TrackDeclaration, TrackStatement, Transform,
};
use mcore_domain::{
    ArrangementGraph, ArrangementId, ArrangementSection, ArrangementTransition,
    ArrangementTransitionKind, AudioAsset, AudioAssetId, AutomationId, AutomationLane,
    AutomationPoint, BipolarValue, Bus, BusId, BusKind, BusSend, Clock, ClockId, ClockRelation,
    EventId, Frequency, Instrument, InstrumentId, InstrumentKind, Meter, MusicalDuration,
    MusicalTime, ParameterKind, ParameterTarget, Pitch, ProjectDocument, ProjectMetadata, Rational,
    SectionId, SendId, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId, TuningReference,
    UnitValue,
};
use std::collections::{HashMap, HashSet};

use crate::contract::{MAX_AUTOMATION_POINTS, MAX_EVENTS_PER_TRACK, MAX_REPEAT_COUNT};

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
    let (audio_assets, audio_asset_ids) = compiler.compile_audio_assets();
    let (instruments, instrument_ids) = compiler.compile_instruments(&audio_asset_ids);
    let (buses, bus_ids) = compiler.compile_buses();
    let sends = compiler.compile_sends(&bus_ids, &clock_ids);
    let automation = compiler.compile_automation(&bus_ids, &clock_ids);
    let tracks = compiler.compile_tracks(&clock_ids, &tuning_ids, &instrument_ids, &bus_ids);
    let arrangement = compiler.compile_arrangement(&clock_ids, &tracks);

    let document = ProjectDocument {
        metadata,
        clocks,
        tunings,
        audio_assets,
        instruments,
        buses,
        sends,
        automation,
        tracks,
        arrangement,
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
    fn compile_arrangement(
        &mut self,
        clock_ids: &HashMap<String, ClockId>,
        tracks: &[Track],
    ) -> Option<ArrangementGraph> {
        let declarations = self
            .syntax
            .declarations()
            .iter()
            .filter_map(|item| {
                if let Declaration::Arrangement(declaration) = item {
                    Some(declaration)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if declarations.len() > 1 {
            for declaration in declarations.iter().skip(1) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    "v0 supports one arrangement graph per project",
                );
            }
            return None;
        }
        let declaration = declarations.first().copied()?;
        self.compile_arrangement_declaration(declaration, clock_ids, tracks)
    }

    fn compile_arrangement_declaration(
        &mut self,
        declaration: &ArrangementDeclaration,
        clock_ids: &HashMap<String, ClockId>,
        tracks: &[Track],
    ) -> Option<ArrangementGraph> {
        let id = match ArrangementId::parse(format!("arrangement:{}", declaration.name.text)) {
            Ok(id) => id,
            Err(error) => {
                self.error(
                    declaration.name.span,
                    "MCL202",
                    format!("invalid arrangement identifier: {error}"),
                );
                return None;
            }
        };
        let clock_name = declaration.clock.as_ref()?;
        let clock = match clock_ids.get(&clock_name.text) {
            Some(clock) => clock.clone(),
            None => {
                self.error(
                    clock_name.span,
                    "MCL205",
                    format!("unknown arrangement clock {:?}", clock_name.text),
                );
                return None;
            }
        };
        let track_ids = tracks
            .iter()
            .map(|track| {
                (
                    track
                        .id()
                        .as_str()
                        .strip_prefix("track:")
                        .unwrap_or(track.id().as_str())
                        .to_owned(),
                    track.id().clone(),
                )
            })
            .collect::<HashMap<_, _>>();

        let mut section_ids = HashMap::new();
        for section in &declaration.sections {
            if section_ids.contains_key(&section.name.text) {
                self.error(
                    section.name.span,
                    "MCL201",
                    format!("duplicate arrangement section {:?}", section.name.text),
                );
                continue;
            }
            match SectionId::parse(format!(
                "section:{}.{}",
                declaration.name.text, section.name.text
            )) {
                Ok(section_id) => {
                    section_ids.insert(section.name.text.clone(), section_id);
                }
                Err(error) => self.error(
                    section.name.span,
                    "MCL202",
                    format!("invalid arrangement section identifier: {error}"),
                ),
            }
        }

        let mut sections = Vec::new();
        for section in &declaration.sections {
            let Some(section_id) = section_ids.get(&section.name.text).cloned() else {
                continue;
            };
            let duration_literal = section.duration?;
            let duration = self.rational(duration_literal)?;
            if !duration.is_positive() {
                self.error(
                    duration_literal.span,
                    "MCL208",
                    "arrangement section duration must be positive",
                );
                continue;
            }
            let mut resolved_tracks = Vec::with_capacity(section.tracks.len());
            for track in &section.tracks {
                match track_ids.get(&track.text) {
                    Some(track_id) => resolved_tracks.push(track_id.clone()),
                    None => self.error(
                        track.span,
                        "MCL205",
                        format!("unknown arrangement track {:?}", track.text),
                    ),
                }
            }
            sections.push(ArrangementSection::new(
                section_id,
                duration,
                resolved_tracks,
            ));
        }

        let start_name = declaration.start.as_ref()?;
        let start = match section_ids.get(&start_name.text) {
            Some(section) => section.clone(),
            None => {
                self.error(
                    start_name.span,
                    "MCL205",
                    format!("unknown arrangement start section {:?}", start_name.text),
                );
                return None;
            }
        };
        let default_route = declaration.default_route.as_ref()?.text.clone();
        let mut transitions = Vec::with_capacity(declaration.transitions.len());
        for transition in &declaration.transitions {
            let Some(source) = section_ids.get(&transition.source.text).cloned() else {
                self.error(
                    transition.source.span,
                    "MCL205",
                    format!(
                        "unknown arrangement transition source {:?}",
                        transition.source.text
                    ),
                );
                continue;
            };
            let Some(destination) = section_ids.get(&transition.destination.text).cloned() else {
                self.error(
                    transition.destination.span,
                    "MCL205",
                    format!(
                        "unknown arrangement transition destination {:?}",
                        transition.destination.text
                    ),
                );
                continue;
            };
            let kind = match &transition.kind {
                ArrangementTransitionKindSyntax::Always => ArrangementTransitionKind::Always,
                ArrangementTransitionKindSyntax::Route(route) => {
                    ArrangementTransitionKind::Route(route.text.clone())
                }
                ArrangementTransitionKindSyntax::Repeat { times, span } => {
                    if *times == 0 || *times > MAX_REPEAT_COUNT {
                        self.error(
                            *span,
                            "MCL207",
                            format!(
                                "arrangement repeat count must be in 1..={MAX_REPEAT_COUNT}, got {times}"
                            ),
                        );
                        continue;
                    }
                    ArrangementTransitionKind::Repeat { times: *times }
                }
            };
            transitions.push(ArrangementTransition::new(source, destination, kind));
        }

        Some(ArrangementGraph::new(
            id,
            clock,
            start,
            default_route,
            sections,
            transitions,
        ))
    }

    fn compile_audio_assets(&mut self) -> (Vec<AudioAsset>, HashMap<String, AudioAssetId>) {
        let mut assets = Vec::new();
        let mut ids = HashMap::new();
        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::AudioAsset(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if ids.contains_key(&declaration.name.text) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate audio asset name {:?}", declaration.name.text),
                );
                continue;
            }
            let id = match AudioAssetId::parse(format!("asset:{}", declaration.name.text)) {
                Ok(id) => id,
                Err(error) => {
                    self.error(
                        declaration.name.span,
                        "MCL202",
                        format!("invalid audio asset identifier: {error}"),
                    );
                    continue;
                }
            };
            if declaration.relative_path.value.trim().is_empty() {
                self.error(
                    declaration.relative_path.span,
                    "MCL204",
                    "audio asset path must not be empty",
                );
                continue;
            }
            assets.push(AudioAsset::new(
                id.clone(),
                declaration.relative_path.value.clone(),
            ));
            ids.insert(declaration.name.text.clone(), id);
        }
        (assets, ids)
    }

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

    fn compile_instruments(
        &mut self,
        audio_asset_ids: &HashMap<String, AudioAssetId>,
    ) -> (Vec<Instrument>, HashMap<String, InstrumentId>) {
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
            let instrument = match &declaration.kind {
                InstrumentKindSyntax::Graph(spec) => Instrument::new(
                    id.clone(),
                    InstrumentKind::Graph(std::sync::Arc::new(*spec)),
                ),
                InstrumentKindSyntax::Pulse(spec) => {
                    Instrument::new(id.clone(), InstrumentKind::Pulse(*spec))
                }
                InstrumentKindSyntax::BuiltinSine => {
                    Instrument::new(id.clone(), InstrumentKind::BuiltinSine)
                }
                InstrumentKindSyntax::BuiltinGuitar => {
                    Instrument::new(id.clone(), InstrumentKind::BuiltinGuitar)
                }
                InstrumentKindSyntax::BuiltinPhysics => {
                    Instrument::new(id.clone(), InstrumentKind::BuiltinPhysics)
                }
                InstrumentKindSyntax::Synth(t) => {
                    Instrument::new(id.clone(), InstrumentKind::Synth(*t))
                }
                InstrumentKindSyntax::BuiltinSampler { asset, root_hz } => {
                    let Some(asset_id) = audio_asset_ids.get(&asset.text) else {
                        self.error(
                            asset.span,
                            "MCL205",
                            format!("unknown audio asset {:?}", asset.text),
                        );
                        continue;
                    };
                    let mut sampler = Instrument::sampler(id.clone(), asset_id.clone());
                    sampler.root_hz = *root_hz;
                    sampler
                }
            };
            instruments.push(instrument);
            ids.insert(declaration.name.text.clone(), id);
        }

        (instruments, ids)
    }

    fn compile_buses(&mut self) -> (Vec<Bus>, HashMap<String, BusId>) {
        let declarations = self
            .syntax
            .declarations()
            .iter()
            .filter_map(|item| {
                if let Declaration::Bus(declaration) = item {
                    Some(declaration)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if declarations.is_empty() {
            let master_id = BusId::parse("bus:master").expect("constant master id is valid");
            return (
                vec![Bus::new(master_id.clone(), None)],
                HashMap::from([("master".to_owned(), master_id)]),
            );
        }

        let mut ids = HashMap::new();
        for declaration in &declarations {
            if ids.contains_key(&declaration.name.text) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate bus name {:?}", declaration.name.text),
                );
                continue;
            }
            match BusId::parse(format!("bus:{}", declaration.name.text)) {
                Ok(id) => {
                    ids.insert(declaration.name.text.clone(), id);
                }
                Err(error) => self.error(
                    declaration.name.span,
                    "MCL202",
                    format!("invalid bus identifier: {error}"),
                ),
            }
        }

        let mut buses = Vec::new();
        for declaration in &declarations {
            let Some(id) = ids.get(&declaration.name.text).cloned() else {
                continue;
            };
            let kind = match declaration.kind {
                BusKindSyntax::Master => BusKind::Master,
                BusKindSyntax::Channel => BusKind::Channel,
                BusKindSyntax::Group => BusKind::Group,
                BusKindSyntax::Aux => BusKind::Aux,
            };
            let output = match &declaration.output {
                Some(output) => match ids.get(&output.text) {
                    Some(id) => Some(id.clone()),
                    None => {
                        self.error(
                            output.span,
                            "MCL205",
                            format!("unknown output bus {:?}", output.text),
                        );
                        None
                    }
                },
                None => None,
            };
            if let (BusKind::Master, Some(output)) = (&kind, &declaration.output) {
                self.error(
                    output.span,
                    "MCL214",
                    "master bus must not declare an output",
                );
            }
            if kind != BusKind::Master && declaration.output.is_none() {
                self.error(
                    declaration.name.span,
                    "MCL104",
                    "channel, group, and aux buses require an output field",
                );
            }

            let gain = match declaration.gain {
                Some(literal) => {
                    let Some(value) = self.rational(literal) else {
                        continue;
                    };
                    match UnitValue::new(value) {
                        Ok(value) => value,
                        Err(error) => {
                            self.error(literal.span, "MCL209", error.to_string());
                            continue;
                        }
                    }
                }
                None => UnitValue::new(Rational::ONE).expect("constant unit gain"),
            };
            let pan = match declaration.pan {
                Some(literal) => {
                    let Some(value) = self.rational(literal) else {
                        continue;
                    };
                    match BipolarValue::new(value) {
                        Ok(value) => value,
                        Err(error) => {
                            self.error(literal.span, "MCL209", error.to_string());
                            continue;
                        }
                    }
                }
                None => BipolarValue::new(Rational::ZERO).expect("constant center pan"),
            };
            buses
                .push(Bus::with_mixer(id, kind, output, gain, pan).with_reverb(declaration.reverb));
        }

        let master_count = buses
            .iter()
            .filter(|bus| bus.kind() == BusKind::Master)
            .count();
        if master_count != 1 {
            let span = declarations
                .first()
                .map_or(TextSpan::empty(0), |declaration| declaration.span);
            self.error(
                span,
                "MCL214",
                format!("mixer requires exactly one master bus, got {master_count}"),
            );
        }

        (buses, ids)
    }

    fn compile_sends(
        &mut self,
        bus_ids: &HashMap<String, BusId>,
        clock_ids: &HashMap<String, ClockId>,
    ) -> Vec<BusSend> {
        let mut sends = Vec::new();
        let mut names = HashSet::new();
        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Send(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if !names.insert(declaration.name.text.clone()) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate send name {:?}", declaration.name.text),
                );
                continue;
            }
            if let Some(send) = self.compile_send(declaration, bus_ids, clock_ids) {
                sends.push(send);
            }
        }
        sends
    }

    fn compile_send(
        &mut self,
        declaration: &SendDeclaration,
        bus_ids: &HashMap<String, BusId>,
        clock_ids: &HashMap<String, ClockId>,
    ) -> Option<BusSend> {
        let id = match SendId::parse(format!("send:{}", declaration.name.text)) {
            Ok(id) => id,
            Err(error) => {
                self.error(
                    declaration.name.span,
                    "MCL202",
                    format!("invalid send identifier: {error}"),
                );
                return None;
            }
        };
        let source = match bus_ids.get(&declaration.source.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    declaration.source.span,
                    "MCL205",
                    format!("unknown send source bus {:?}", declaration.source.text),
                );
                return None;
            }
        };
        let destination = match bus_ids.get(&declaration.destination.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    declaration.destination.span,
                    "MCL205",
                    format!(
                        "unknown send destination bus {:?}",
                        declaration.destination.text
                    ),
                );
                return None;
            }
        };
        let gain_literal = declaration.gain?;
        let gain = match UnitValue::new(self.rational(gain_literal)?) {
            Ok(value) => value,
            Err(error) => {
                self.error(gain_literal.span, "MCL209", error.to_string());
                return None;
            }
        };
        if (declaration.delay_blocks > 0 || declaration.musical_delay.is_some())
            && gain.get() >= Rational::ONE
        {
            self.error(
                gain_literal.span,
                "MCL215",
                "delayed feedback send gain must be below 1",
            );
            return None;
        }
        let mut send = BusSend::new(id, source, destination, gain, declaration.delay_blocks);
        if let Some((clock, lit)) = &declaration.musical_delay {
            let Some(id) = clock_ids.get(&clock.text) else {
                self.error(clock.span, "MCL205", "unknown send delay clock");
                return None;
            };
            let Ok(d) = MusicalDuration::new(self.rational(*lit)?, TimeUnit::Beats) else {
                self.error(lit.span, "MCL209", "delay must be positive");
                return None;
            };
            send.musical_delay = Some((id.clone(), d));
        }
        Some(send)
    }

    fn compile_automation(
        &mut self,
        bus_ids: &HashMap<String, BusId>,
        clock_ids: &HashMap<String, ClockId>,
    ) -> Vec<AutomationLane> {
        let mut lanes = Vec::new();
        let mut names = HashSet::new();
        for declaration in self.syntax.declarations().iter().filter_map(|item| {
            if let Declaration::Automation(declaration) = item {
                Some(declaration)
            } else {
                None
            }
        }) {
            if !names.insert(declaration.name.text.clone()) {
                self.error(
                    declaration.name.span,
                    "MCL201",
                    format!("duplicate automation lane name {:?}", declaration.name.text),
                );
                continue;
            }
            if let Some(lane) = self.compile_automation_lane(declaration, bus_ids, clock_ids) {
                lanes.push(lane);
            }
        }
        lanes
    }

    fn compile_automation_lane(
        &mut self,
        declaration: &AutomationDeclaration,
        bus_ids: &HashMap<String, BusId>,
        clock_ids: &HashMap<String, ClockId>,
    ) -> Option<AutomationLane> {
        if declaration.points.len() > MAX_AUTOMATION_POINTS {
            self.error(
                declaration.span,
                "MCL207",
                format!(
                    "automation lane exceeds the safety limit of {MAX_AUTOMATION_POINTS} points"
                ),
            );
            return None;
        }
        let id = match AutomationId::parse(format!("automation:{}", declaration.name.text)) {
            Ok(id) => id,
            Err(error) => {
                self.error(
                    declaration.name.span,
                    "MCL202",
                    format!("invalid automation identifier: {error}"),
                );
                return None;
            }
        };
        let target = declaration.target.as_ref()?;
        let bus = match bus_ids.get(&target.bus.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    target.bus.span,
                    "MCL205",
                    format!("unknown automation target bus {:?}", target.bus.text),
                );
                return None;
            }
        };
        let kind = match target.kind {
            ParameterKindSyntax::Gain => ParameterKind::Gain,
            ParameterKindSyntax::Pan => ParameterKind::Pan,
        };
        let clock_name = declaration.clock.as_ref()?;
        let clock = match clock_ids.get(&clock_name.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    clock_name.span,
                    "MCL205",
                    format!("unknown automation clock {:?}", clock_name.text),
                );
                return None;
            }
        };
        let depth = match declaration.depth {
            Some(literal) => {
                let value = self.rational(literal)?;
                match BipolarValue::new(value) {
                    Ok(value) => value,
                    Err(error) => {
                        self.error(literal.span, "MCL209", error.to_string());
                        return None;
                    }
                }
            }
            None => BipolarValue::new(Rational::ONE).expect("constant unit depth"),
        };

        let mut points = Vec::with_capacity(declaration.points.len());
        let mut previous = None;
        for point in &declaration.points {
            let position = self.rational(point.position)?;
            if position.is_negative() {
                self.error(
                    point.position.span,
                    "MCL216",
                    "automation point position must not be negative",
                );
                continue;
            }
            if previous.is_some_and(|value| position <= value) {
                self.error(
                    point.position.span,
                    "MCL216",
                    "automation points must be strictly increasing",
                );
                continue;
            }
            previous = Some(position);
            let value = match BipolarValue::new(self.rational(point.value)?) {
                Ok(value) => value,
                Err(error) => {
                    self.error(point.value.span, "MCL209", error.to_string());
                    continue;
                }
            };
            points.push(AutomationPoint::new(position, value));
        }
        if points.is_empty() {
            self.error(
                declaration.span,
                "MCL216",
                "automation lane requires at least one valid point",
            );
            return None;
        }

        Some(AutomationLane::new(
            id,
            ParameterTarget::new(bus, kind),
            clock,
            depth,
            points,
        ))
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
        bus_ids: &HashMap<String, BusId>,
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
            if let Some(track) =
                self.compile_track(declaration, clock_ids, tuning_ids, instrument_ids, bus_ids)
            {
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
        bus_ids: &HashMap<String, BusId>,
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
        let output_id = match bus_ids.get(&declaration.output.text) {
            Some(id) => id.clone(),
            None => {
                self.error(
                    declaration.output.span,
                    "MCL205",
                    format!("unknown track output bus {:?}", declaration.output.text),
                );
                return None;
            }
        };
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
        let mut explicit = Vec::new();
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
                TrackStatement::Event { .. } => explicit.push(statement),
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
            notes.push(
                mcore_domain::NoteEvent::new(
                    event_id,
                    MusicalTime::new(clock_id.clone(), event.offset, TimeUnit::Beats),
                    duration,
                    Pitch::Degree {
                        tuning: tuning_id.clone(),
                        degree: event.degree,
                    },
                    velocity,
                    pan,
                )
                .with_performance(event.performance),
            );
        }

        let mut explicit_names = HashSet::new();
        for statement in explicit {
            let TrackStatement::Event {
                name,
                position,
                source_event,
                expression,
                span,
            } = statement
            else {
                unreachable!("explicit list only contains event statements");
            };
            if !explicit_names.insert(name.text.clone()) {
                self.error(
                    name.span,
                    "MCL201",
                    format!("duplicate event name {:?}", name.text),
                );
                continue;
            }
            let Expression::Note {
                degree,
                duration,
                velocity,
                pan,
                performance,
                ..
            } = expression
            else {
                self.error(
                    *span,
                    "MCL212",
                    "materialized event must contain one note(...) expression",
                );
                continue;
            };
            let position_span = position.span;
            let Some(position_value) = self.rational(*position) else {
                continue;
            };
            if position_value.is_negative() {
                self.error(
                    position_span,
                    "MCL208",
                    "event position must not be negative",
                );
                continue;
            }
            let Some(duration_value) = self.rational(*duration) else {
                continue;
            };
            let Ok(duration) = MusicalDuration::new(duration_value, TimeUnit::Beats) else {
                self.error(duration.span, "MCL208", "event duration must be positive");
                continue;
            };
            let velocity_value = match velocity {
                Some(value) => self.rational(*value),
                None => Some(Rational::ONE),
            };
            let pan_value = match pan {
                Some(value) => self.rational(*value),
                None => Some(Rational::ZERO),
            };
            let (Some(velocity_value), Some(pan_value)) = (velocity_value, pan_value) else {
                continue;
            };
            let Ok(velocity) = UnitValue::new(velocity_value) else {
                self.error(*span, "MCL209", "event velocity must be in 0..=1");
                continue;
            };
            let Ok(pan) = BipolarValue::new(pan_value) else {
                self.error(*span, "MCL209", "event pan must be in -1..=1");
                continue;
            };
            let event_id =
                match EventId::parse(format!("event:{}.{}", declaration.name.text, name.text)) {
                    Ok(id) => id,
                    Err(error) => {
                        self.error(
                            name.span,
                            "MCL202",
                            format!("invalid event identifier: {error}"),
                        );
                        continue;
                    }
                };
            let source_id = match EventId::parse(source_event.value.clone()) {
                Ok(id) => id,
                Err(error) => {
                    self.error(
                        source_event.span,
                        "MCL202",
                        format!("invalid materialization source event: {error}"),
                    );
                    continue;
                }
            };
            notes.push(
                mcore_domain::NoteEvent::materialized(
                    event_id,
                    MusicalTime::new(clock_id.clone(), position_value, TimeUnit::Beats),
                    duration,
                    Pitch::Degree {
                        tuning: tuning_id.clone(),
                        degree: *degree,
                    },
                    velocity,
                    pan,
                    source_id,
                )
                .with_performance(*performance),
            );
        }

        Some(Track::new(
            track_id,
            clock_id,
            instrument_id,
            output_id,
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
                performance,
                span,
                ..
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
                        performance: *performance,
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
            Expression::Parallel { items, span } => {
                let mut result = Pattern {
                    events: Vec::new(),
                    duration: Rational::ZERO,
                };
                for item in items {
                    let part = self.evaluate(item, bindings)?;
                    if result.events.len().saturating_add(part.events.len()) > MAX_EVENTS_PER_TRACK
                    {
                        self.error(*span, "MCL207", "parallel pattern exceeds event limit");
                        return None;
                    }
                    result.duration = result.duration.max(part.duration);
                    result.events.extend(part.events);
                }
                Some(result)
            }
            Expression::Loop { runs, span } => {
                let mut result = Pattern {
                    events: Vec::new(),
                    duration: Rational::ZERO,
                };
                for run in runs {
                    // Evaluate each distinct run body once. Append statements in
                    // the original flattened order, not a grouped time sum:
                    // exact intermediate arithmetic and event IDs must agree.
                    let mut parts = Vec::new();
                    for item in &run.items {
                        let part = self.evaluate(item, bindings)?;
                        self.append_pattern(&mut result, &part, *span)?;
                        if run.count > 1 {
                            parts.push(part);
                        }
                    }
                    for _ in 1..run.count {
                        for part in &parts {
                            self.append_pattern(&mut result, part, *span)?;
                        }
                    }
                }
                Some(result)
            }
            Expression::Generated { generator, span } => {
                self.evaluate_generator(generator, *span, bindings)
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
                        Transform::Transpose { steps, span }
                        | Transform::Invert { axis: steps, span } => {
                            for event in &mut pattern.events {
                                let value = if matches!(transform, Transform::Invert { .. }) {
                                    i128::from(*steps) * 2 - i128::from(event.degree)
                                } else {
                                    i128::from(event.degree) + i128::from(*steps)
                                };
                                let Ok(degree) = i64::try_from(value) else {
                                    self.error(*span, "MCL211", "pitch transform overflow");
                                    return None;
                                };
                                event.degree = degree;
                            }
                            pattern
                        }
                        Transform::Reverse { span } => {
                            for event in &mut pattern.events {
                                let end = self.checked_add(event.offset, event.duration, *span)?;
                                event.offset = self.checked_sub(pattern.duration, end, *span)?;
                            }
                            pattern.events.reverse();
                            pattern.events.sort_by_key(|event| event.offset);
                            pattern
                        }
                        Transform::Offset { amount, span } => {
                            let amount = self.rational(*amount)?;
                            if amount.is_negative() {
                                self.error(*span, "MCL208", "offset must be nonnegative");
                                return None;
                            }
                            for event in &mut pattern.events {
                                event.offset = self.checked_add(event.offset, amount, *span)?;
                            }
                            pattern.duration = self.checked_add(pattern.duration, amount, *span)?;
                            pattern
                        }
                        Transform::Velocity { factor, span } => {
                            let factor = self.rational(*factor)?;
                            if UnitValue::new(factor).is_err() {
                                self.error(*span, "MCL209", "velocity multiplier must be in 0..=1");
                                return None;
                            }
                            for event in &mut pattern.events {
                                event.velocity = self.checked_mul(event.velocity, factor, *span)?;
                            }
                            pattern
                        }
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

    fn evaluate_generator(
        &mut self,
        generator: &Generator,
        span: TextSpan,
        bindings: &HashMap<String, Pattern>,
    ) -> Option<Pattern> {
        let mut result = Pattern {
            events: Vec::new(),
            duration: Rational::ZERO,
        };
        match generator {
            Generator::Euclidean {
                hits,
                steps,
                degree,
                duration,
                rotation,
            } => {
                let duration = self.generator_slot(*duration)?;
                let rotation = rotation.rem_euclid(i64::from(*steps)) as u32;
                for i in 0..*steps {
                    let slot = (i + *steps - rotation) % *steps;
                    if (slot * *hits) % *steps < *hits {
                        result.events.push(Self::generated_note(
                            result.duration,
                            duration,
                            *degree,
                            span,
                        ));
                    }
                    result.duration = self.checked_add(result.duration, duration, span)?;
                }
            }
            Generator::Walk {
                seed,
                count,
                root,
                step,
                low,
                high,
                duration,
            } => {
                let duration = self.generator_slot(*duration)?;
                let mut rng = GeneratorRng(*seed as u64);
                let mut degree = *root;
                for _ in 0..*count {
                    result.events.push(Self::generated_note(
                        result.duration,
                        duration,
                        degree,
                        span,
                    ));
                    result.duration = self.checked_add(result.duration, duration, span)?;
                    let delta = if rng.below(2) == 0 {
                        -i128::from(*step)
                    } else {
                        i128::from(*step)
                    };
                    degree = (i128::from(degree) + delta).clamp(i128::from(*low), i128::from(*high))
                        as i64;
                }
            }
            Generator::Choice {
                seed,
                count,
                start,
                states,
                weights,
            } => {
                let mut candidates = Vec::with_capacity(states.len());
                let mut total = 0usize;
                for state in states {
                    let part = self.evaluate(state, bindings)?;
                    total = total.saturating_add(part.events.len());
                    if total > MAX_EVENTS_PER_TRACK {
                        self.error(span, "MCL207", "generator candidates exceed event limit");
                        return None;
                    }
                    candidates.push(part);
                }
                let mut rng = GeneratorRng(*seed as u64);
                let mut state = *start;
                for _ in 0..*count {
                    if weights.is_none() {
                        state = rng.below(candidates.len() as u64) as usize;
                    }
                    let part = &candidates[state];
                    self.append_pattern(&mut result, part, span)?;
                    if let Some(rows) = weights {
                        let row = &rows[state];
                        let mut draw = rng.below(row.iter().map(|w| u64::from(*w)).sum());
                        for (next, weight) in row.iter().enumerate() {
                            if draw < u64::from(*weight) {
                                state = next;
                                break;
                            }
                            draw -= u64::from(*weight);
                        }
                    }
                }
            }
        }
        Some(result)
    }

    fn generator_slot(&mut self, literal: RationalLiteral) -> Option<Rational> {
        let duration = self.rational(literal)?;
        if !duration.is_positive() {
            self.error(literal.span, "MCL208", "generator slot must be positive");
            return None;
        }
        Some(duration)
    }

    fn generated_note(
        offset: Rational,
        duration: Rational,
        degree: i64,
        span: TextSpan,
    ) -> PatternEvent {
        PatternEvent {
            offset,
            duration,
            degree,
            velocity: Rational::ONE,
            pan: Rational::ZERO,
            performance: mcore_domain::PerformanceGesture::DEFAULT,
            span,
        }
    }

    fn append_pattern(
        &mut self,
        result: &mut Pattern,
        part: &Pattern,
        span: TextSpan,
    ) -> Option<()> {
        if result.events.len().saturating_add(part.events.len()) > MAX_EVENTS_PER_TRACK {
            self.error(
                span,
                "MCL207",
                "sequence expands past the v0 safety limit of 100000 note events",
            );
            return None;
        }
        for event in &part.events {
            let offset = self.checked_add(result.duration, event.offset, event.span)?;
            result.events.push(PatternEvent {
                offset,
                ..event.clone()
            });
        }
        result.duration = self.checked_add(result.duration, part.duration, span)?;
        Some(())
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

        // Reuse the first iteration's event allocation. Preserve order and
        // checked offset arithmetic for subsequent iterations.
        let mut events = pattern.events;
        let original_len = events.len();
        events.reserve_exact(event_count.expect("count checked") - original_len);
        for repetition in 1..count {
            let base = self.checked_mul(
                pattern.duration,
                Rational::from_integer(i64::from(repetition)),
                span,
            )?;
            for index in 0..original_len {
                let event = events[index].clone();
                let offset = self.checked_add(base, event.offset, event.span)?;
                events.push(PatternEvent { offset, ..event });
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

    fn checked_sub(&mut self, left: Rational, right: Rational, span: TextSpan) -> Option<Rational> {
        match left.checked_sub(right) {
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

/// SplitMix64 with a fixed, platform-independent integer stream. Rejection avoids modulo bias.
struct GeneratorRng(u64);
impl GeneratorRng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, bound: u64) -> u64 {
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let value = self.next();
            if value >= threshold {
                return value % bound;
            }
        }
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
    performance: mcore_domain::PerformanceGesture,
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
    use mcore_domain::{BusKind, ParameterKind, ProjectId, ProjectMetadata, Rational};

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

    const MIXER_SCORE: &str = r#"
tuning edo12 = edo(12, period: 2/1, reference: 440 Hz)
clock main = tempo(60 bpm) * meter(4/4)
instrument sine = builtin.sine()
bus master = master(gain: 3/4, pan: 0)
bus lead = channel(output: master, gain: 1/2, pan: -1/4)
bus echo = aux(output: master, gain: 1/4, pan: 1/4)
send echo-in = lead -> echo(gain: 1/2)
send echo-back = echo -> lead(gain: 1/4, delay: 1 block)
automation slow(target: lead.gain, clock: main, depth: 1/4) {
    point(0, -1)
    point(4, 1)
}
automation fast(target: lead.gain, clock: main, depth: 1/8) {
    point(0, 0)
    point(1, 1)
}
track notes(clock: main, tuning: edo12, instrument: sine) -> lead {
    play note(0, duration: 4)
}
"#;

    const CYCLIC_ARRANGEMENT_SCORE: &str = r#"
tuning edo12 = edo(12, period: 2/1, reference: 440 Hz)
clock main = tempo(120 bpm) * meter(4/4)
instrument sine = builtin.sine()
bus master = master(gain: 1, pan: 0)
track pulse(clock: main, tuning: edo12, instrument: sine) -> master {
    play note(0, duration: 1)
}
arrangement form(clock: main, start: first, default: full) {
    section first(duration: 1, tracks: (pulse))
    section second(duration: 1, tracks: (pulse))
    transition first -> second
    transition second -> first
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
    fn expressive_articulation_survives_pattern_expansion() {
        let source = SCORE
            .replace("builtin.sine()", "builtin.synth(human_seed: 15)")
            .replace("velocity: 4/5", "velocity: 4/5, articulation: staccato");
        let parsed = parse("score/main.mcore", source);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
        let compiled = compile(&parsed.syntax, metadata());
        let document = compiled.document.expect("valid expressive score");
        for group in document.tracks[0].notes().chunks(3) {
            assert_eq!(
                group[1].articulation(),
                mcore_domain::Articulation::Staccato
            );
        }
    }

    #[test]
    fn pressure_survives_pattern_expansion() {
        let source = SCORE
            .replace("builtin.sine()", "builtin.synth(physical_voice: 1)")
            .replace(
                "velocity: 4/5",
                "velocity: 4/5, pressure_start: 35, pressure_end: 90",
            );
        let parsed = parse("score/main.mcore", source);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
        let compiled = compile(&parsed.syntax, metadata());
        let document = compiled.document.expect("valid performance score");
        for group in document.tracks[0].notes().chunks(3) {
            assert_eq!(group[1].performance().pressure_start, 35);
            assert_eq!(group[1].performance().pressure_end, 90);
        }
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

    #[test]
    fn mixer_routes_and_multiple_modulators_compile_to_domain_entities() {
        let parsed = parse("score/mixer.mcore", MIXER_SCORE);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
        let compiled = compile(&parsed.syntax, metadata());
        assert!(
            compiled.diagnostics.is_empty(),
            "{:#?}",
            compiled.diagnostics
        );
        let document = compiled.document.expect("valid mixer document");

        assert_eq!(document.buses.len(), 3);
        assert_eq!(document.sends.len(), 2);
        assert_eq!(document.automation.len(), 2);
        assert_eq!(document.tracks[0].output().as_str(), "bus:lead");
        assert_eq!(
            document
                .buses
                .iter()
                .find(|bus| bus.id().as_str() == "bus:echo")
                .expect("echo")
                .kind(),
            BusKind::Aux
        );
        assert_eq!(document.automation[0].target().kind(), ParameterKind::Gain);
        assert_eq!(
            document.automation[0].target(),
            document.automation[1].target()
        );
        assert_eq!(document.sends[1].delay_blocks(), 1);
    }

    #[test]
    fn non_repeat_arrangement_cycle_is_rejected_before_scheduling() {
        let parsed = parse("score/cyclic.mcore", CYCLIC_ARRANGEMENT_SCORE);
        assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
        let compiled = compile(&parsed.syntax, metadata());

        assert!(compiled.document.is_none());
        assert!(compiled.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "MCL299" && diagnostic.message.contains("cycle")
        }));
    }
}
