use crate::contract::{
    MAX_GENERATED_STEPS, MAX_GENERATOR_STATES, MAX_PATTERN_DEPTH, MAX_REPEAT_COUNT,
};
use crate::lexer::lex;
use crate::scalar::{Dimension, Quantity};
use crate::{
    ArrangementDeclaration, ArrangementSectionSyntax, ArrangementTransitionKindSyntax,
    ArrangementTransitionSyntax, AudioAssetDeclaration, AutomationDeclaration,
    AutomationPointSyntax, BusDeclaration, BusKindSyntax, ClockDeclaration, ClockDefinition,
    Declaration, Diagnostic, Expression, Generator, InstrumentDeclaration, InstrumentKindSyntax,
    LoopRun, Name, ParameterKindSyntax, ParameterTargetSyntax, RationalLiteral, SendDeclaration,
    StringLiteral, SyntaxToken, SyntaxTokenKind, SyntaxTree, TextSpan, TrackDeclaration,
    TrackStatement, Transform, TuningDeclaration,
};
use mcore_domain::Rational;
use std::collections::HashMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParseOutput {
    pub syntax: SyntaxTree,
    pub diagnostics: Vec<Diagnostic>,
}

impl ParseOutput {
    pub fn is_valid(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

pub fn parse(path: impl Into<String>, source: impl Into<String>) -> ParseOutput {
    let path = path.into();
    let source = source.into();
    let (tokens, diagnostics) = lex(&path, &source);
    let (declarations, diagnostics) = {
        let mut parser = Parser {
            path: &path,
            source: &source,
            tokens: &tokens,
            cursor: 0,
            constants: HashMap::new(),
            curves: HashMap::new(),
            scalar_depth: 0,
            patterns: HashMap::new(),
            active_patterns: Vec::new(),
            expression_depth: 0,
            loop_depth: 0,
            generated_steps: 0,
            diagnostics,
        };
        let declarations = parser.parse_document();
        (declarations, parser.diagnostics)
    };

    ParseOutput {
        syntax: SyntaxTree::new(path, source, tokens, declarations),
        diagnostics,
    }
}

#[derive(Clone)]
struct PatternDefinition {
    parameters: Vec<Name>,
    start: usize,
    end: usize,
    constants: HashMap<String, Quantity>,
}

struct Parser<'a> {
    path: &'a str,
    source: &'a str,
    tokens: &'a [SyntaxToken],
    cursor: usize,
    constants: HashMap<String, Quantity>,
    curves: HashMap<String, (Dimension, mcore_domain::ControlCurve)>,
    scalar_depth: usize,
    patterns: HashMap<String, PatternDefinition>,
    active_patterns: Vec<String>,
    expression_depth: usize,
    loop_depth: usize,
    generated_steps: usize,
    diagnostics: Vec<Diagnostic>,
}

impl Parser<'_> {
    fn parse_document(&mut self) -> Vec<Declaration> {
        let mut declarations = Vec::new();
        while !self.at(SyntaxTokenKind::EndOfFile) {
            let before = self.cursor;
            let declaration = if self.at_keyword("const") {
                self.parse_constant();
                None
            } else if self.at_keyword("curve") {
                self.parse_curve_definition();
                None
            } else if self.at_keyword("pattern") {
                self.parse_pattern_definition();
                None
            } else if self.at_keyword("audio") {
                self.parse_audio_asset().map(Declaration::AudioAsset)
            } else if self.at_keyword("tuning") {
                self.parse_tuning().map(Declaration::Tuning)
            } else if self.at_keyword("clock") {
                self.parse_clock().map(Declaration::Clock)
            } else if self.at_keyword("instrument") {
                self.parse_instrument().map(Declaration::Instrument)
            } else if self.at_keyword("bus") {
                self.parse_bus().map(Declaration::Bus)
            } else if self.at_keyword("send") {
                self.parse_send().map(Declaration::Send)
            } else if self.at_keyword("automation") {
                self.parse_automation().map(Declaration::Automation)
            } else if self.at_keyword("track") {
                self.parse_track().map(Declaration::Track)
            } else if self.at_keyword("arrangement") {
                self.parse_arrangement().map(Declaration::Arrangement)
            } else {
                self.error_current(
                    "MCL100",
                    "expected a top-level declaration: audio, tuning, clock, instrument, bus, send, automation, track, or arrangement",
                );
                self.recover_top_level();
                None
            };

            if let Some(declaration) = declaration {
                declarations.push(declaration);
            }
            if self.cursor == before {
                self.bump();
            }
        }
        declarations
    }

    fn parse_curve_definition(&mut self) -> Option<()> {
        self.expect_keyword("curve")?;
        let name = self.expect_name("expected curve name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after curve name")?;
        self.expect_keyword("linear")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after linear",
        )?;
        let mut points = Vec::new();
        let mut dimension = None;
        loop {
            let (pos, span) = self.parse_quantity()?;
            self.expect(
                SyntaxTokenKind::Comma,
                "expected ',' between position and value",
            )?;
            let (value, _) = self.parse_quantity()?;
            if pos.dimension != Dimension::SCALAR
                || dimension.is_some_and(|d| d != value.dimension)
                || points.len() >= mcore_domain::MAX_CONTROL_POINTS
            {
                self.error(
                    span,
                    "MCL226",
                    "curve needs 2..8 dimensionless positions and consistent value dimensions",
                );
                return None;
            }
            dimension = Some(value.dimension);
            points.push((pos.value, value.value));
            if !self.at(SyntaxTokenKind::Comma) {
                break;
            }
            self.bump();
        }
        self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after curve",
        )?;
        let Some(curve) = mcore_domain::ControlCurve::linear(&points) else {
            self.error(
                name.span,
                "MCL226",
                "curve positions must strictly increase from 0 to 1",
            );
            return None;
        };
        if self.curves.len() >= 256 || self.curves.contains_key(&name.text) {
            self.error(
                name.span,
                "MCL226",
                "duplicate curve or more than 256 definitions",
            );
            return None;
        }
        self.curves.insert(name.text, (dimension?, curve));
        Some(())
    }

    fn parse_control(&mut self, dimension: Dimension) -> Option<mcore_domain::ControlCurve> {
        if self.at_keyword("curve") {
            self.bump();
            self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after curve")?;
            let name = self.expect_name("expected curve name")?;
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after curve name",
            )?;
            if let Some((d, curve)) = self.curves.get(&name.text).copied() {
                if d == dimension || d == Dimension::SCALAR {
                    return Some(curve);
                }
            }
            self.error(
                name.span,
                "MCL226",
                "unknown curve or incompatible dimension",
            );
            None
        } else {
            let value = self.parse_as(dimension, 1, true)?;
            Some(mcore_domain::ControlCurve::constant(
                Rational::new(value.numerator, value.denominator).ok()?,
            ))
        }
    }

    fn parse_audio_asset(&mut self) -> Option<AudioAssetDeclaration> {
        let start = self.expect_keyword("audio")?.span;
        let name = self.expect_name("expected audio asset name")?;
        self.expect(
            SyntaxTokenKind::Equals,
            "expected '=' after audio asset name",
        )?;
        self.expect_keyword("wav")?;
        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after wav")?;
        let relative_path = self.parse_string_literal("expected quoted WAV path")?;
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after WAV path",
            )?
            .span;
        Some(AudioAssetDeclaration {
            name,
            relative_path,
            span: start.cover(end),
        })
    }

    fn parse_tuning(&mut self) -> Option<TuningDeclaration> {
        let start = self.expect_keyword("tuning")?.span;
        let name = self.expect_name("expected tuning name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after tuning name")?;
        self.expect_keyword("edo")?;
        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after edo")?;
        let divisions_token = self.expect(
            SyntaxTokenKind::Integer,
            "expected the equal-division step count",
        )?;
        let divisions = self.parse_u16_token(
            &divisions_token,
            "MCL101",
            "equal-division step count must fit 1..65535",
        )?;
        if divisions == 0 {
            self.error(
                divisions_token.span,
                "MCL101",
                "equal-division step count must be positive",
            );
        }
        self.expect(
            SyntaxTokenKind::Comma,
            "expected ',' after equal-division step count",
        )?;
        self.expect_keyword("period")?;
        self.expect(SyntaxTokenKind::Colon, "expected ':' after period field")?;
        let period = self.parse_rational()?;
        self.expect(SyntaxTokenKind::Comma, "expected ',' after tuning period")?;
        self.expect_keyword("reference")?;
        self.expect(SyntaxTokenKind::Colon, "expected ':' after reference field")?;
        let reference_hz = self.parse_as(Dimension::HZ, 1, false)?;
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after tuning declaration",
            )?
            .span;

        Some(TuningDeclaration {
            name,
            divisions,
            period,
            reference_hz,
            span: start.cover(end),
        })
    }

    fn parse_clock(&mut self) -> Option<ClockDeclaration> {
        let start = self.expect_keyword("clock")?.span;
        let name = self.expect_name("expected clock name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after clock name")?;

        let definition = if self.at_keyword("tempo") {
            self.expect_keyword("tempo")?;
            self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after tempo")?;
            let tempo_bpm = self.parse_as(Dimension::BPM, 60, false)?;
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after tempo",
            )?;
            self.expect(
                SyntaxTokenKind::Star,
                "expected '*' between tempo and meter",
            )?;
            self.expect_keyword("meter")?;
            self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after meter")?;
            let beats_token =
                self.expect(SyntaxTokenKind::Integer, "expected beats per bar in meter")?;
            let beats_per_bar =
                self.parse_u16_token(&beats_token, "MCL101", "beats per bar must fit 1..65535")?;
            self.expect(SyntaxTokenKind::Slash, "expected '/' in meter")?;
            let unit_token =
                self.expect(SyntaxTokenKind::Integer, "expected beat unit in meter")?;
            let beat_unit =
                self.parse_u16_token(&unit_token, "MCL101", "beat unit must fit 1..65535")?;
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after meter",
            )?;
            ClockDefinition::Root {
                tempo_bpm,
                beats_per_bar,
                beat_unit,
            }
        } else {
            let parent = self.expect_name("expected parent clock or tempo(...)")?;
            self.expect(
                SyntaxTokenKind::Dot,
                "expected '.rate(...)' after parent clock",
            )?;
            self.expect_keyword("rate")?;
            self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after rate")?;
            let rate = self.parse_rational()?;
            self.expect(SyntaxTokenKind::RightParenthesis, "expected ')' after rate")?;
            let phase = if self.at(SyntaxTokenKind::Dot) {
                self.bump();
                self.expect_keyword("phase")?;
                self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after phase")?;
                let phase = self.parse_as(Dimension::BEATS, 1, true)?;
                self.expect(
                    SyntaxTokenKind::RightParenthesis,
                    "expected ')' after phase",
                )?;
                Some(phase)
            } else {
                None
            };
            ClockDefinition::Derived {
                parent,
                rate,
                phase,
            }
        };

        let end = self.previous_significant_span().unwrap_or(name.span);
        Some(ClockDeclaration {
            name,
            definition,
            span: start.cover(end),
        })
    }

    fn parse_timbre(&mut self) -> Option<mcore_domain::Timbre> {
        let mut t = mcore_domain::Timbre::default();
        let mut seen = std::collections::HashSet::new();
        let mut preset = false;
        while !self.at(SyntaxTokenKind::RightParenthesis) {
            let key = self.expect_name("expected timbre parameter")?;
            self.expect(
                SyntaxTokenKind::Colon,
                "expected ':' before parameter value",
            )?;
            if !seen.insert(key.text.clone()) {
                self.error(key.span, "MCL102", "duplicate timbre parameter");
            }
            let indexed = |prefix: &str| {
                key.text
                    .strip_prefix(prefix)
                    .filter(|s| !s.starts_with('0'))
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| i.checked_sub(1))
                    .filter(|i| *i < 32)
            };
            if let Some(i) = indexed("mode").or_else(|| indexed("partial")) {
                self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(a,b,c)'")?;
                let (a, _) = self.parse_signed_integer()?;
                self.expect(SyntaxTokenKind::Comma, "expected ','")?;
                let (b, _) = self.parse_signed_integer()?;
                self.expect(SyntaxTokenKind::Comma, "expected ','")?;
                let (c, _) = self.parse_signed_integer()?;
                self.expect(SyntaxTokenKind::RightParenthesis, "expected ')'")?;
                if key.text.starts_with("mode") {
                    if (20..=20000).contains(&a)
                        && (1..=5000).contains(&b)
                        && (-1000..=1000).contains(&c)
                    {
                        t.acoustic_body.enabled = true;
                        t.acoustic_body.modes[i] = mcore_domain::BodyMode {
                            frequency_hz: a as u32,
                            t60_ms: b as u32,
                            signed_gain: c as i16,
                        };
                    } else {
                        self.error(key.span, "MCL103", "mode requires (20..=20000 Hz, 1..=5000 ms, -1000..=1000 gain permille)");
                    }
                } else if (-1000..=1000).contains(&a)
                    && (-1000..=1000).contains(&b)
                    && (-6284..=6284).contains(&c)
                {
                    t.partials[i] = Some(mcore_domain::PartialTarget {
                        start: a as i16,
                        end: b as i16,
                        phase_mrad: c as i16,
                    });
                } else {
                    self.error(key.span, "MCL103", "partial requires (-1000..=1000 start/end permille, -6284..=6284 phase mrad)");
                }
                if !self.at(SyntaxTokenKind::Comma) {
                    break;
                }
                self.bump();
                continue;
            }
            let (value, span) = if key.text.ends_with("_mhz") {
                self.parse_integer_as(Dimension::HZ, 1000)?
            } else if key.text.ends_with("_hz") {
                self.parse_integer_as(Dimension::HZ, 1)?
            } else if key.text.ends_with("_ms") {
                self.parse_integer_as(Dimension::TIME, 1000)?
            } else if key.text.ends_with("_cents") {
                self.parse_integer_as(Dimension::CENTS, 1)?
            } else {
                self.parse_signed_integer()?
            };
            if matches!(key.text.as_str(), "pitch_start_cents" | "pitch_end_cents") {
                if !(-1200..=1200).contains(&value) {
                    self.error(span, "MCL103", "pitch offset must be in -1200..=1200 cents");
                } else if key.text == "pitch_start_cents" {
                    t.pitch_start_cents = value as i16;
                } else {
                    t.pitch_end_cents = value as i16;
                }
                if !self.at(SyntaxTokenKind::Comma) {
                    break;
                }
                self.bump();
                continue;
            }
            let n = match u32::try_from(value) {
                Ok(n) => n,
                Err(_) => {
                    self.error(span, "MCL103", "expected unsigned timbre parameter");
                    return None;
                }
            };
            match key.text.as_str() {
                "string1_mhz" if (20000..=20000000).contains(&n) => t.strings_mhz[0] = n,
                "string2_mhz" if (20000..=20000000).contains(&n) => t.strings_mhz[1] = n,
                "string3_mhz" if (20000..=20000000).contains(&n) => t.strings_mhz[2] = n,
                "string4_mhz" if (20000..=20000000).contains(&n) => t.strings_mhz[3] = n,
                "acoustic_body" if n <= 1 => preset = n == 1,
                "body_dry" if n <= 100 => t.acoustic_body.dry_pct = n as u8,
                "body_coupling" if n <= 100 => t.acoustic_body.coupling_pct = n as u8,
                "harmonics" if (1..=32).contains(&n) => t.harmonics = n as u8,
                "body_hz" if n <= 20000 => t.body_hz = n,
                "brightness" if n <= 100 => t.brightness = n as u8,
                "attack_ms" if n <= 60000 => t.attack_ms = n,
                "release_ms" if n <= 60000 => t.release_ms = n,
                "decay_ms" if n <= 60000 => t.decay_ms = n,
                "vibrato_cents" if n <= 100 => t.vibrato_cents = n as u8,
                "stiffness" if n <= 100 => t.stiffness = n as u8,
                "pick" if n <= 100 => t.pick = n as u8,
                "human_attack_pct" if n <= 100 => t.human_attack_pct = n as u8,
                "human_pitch_cents" if n <= 100 => t.human_pitch_cents = n as u8,
                "human_velocity_pct" if n <= 100 => t.human_velocity_pct = n as u8,
                "phase_spread" if n <= 100 => t.phase_spread = n as u8,
                "human_seed" => t.human_seed = n,
                "physical_voice" if n <= 1 => t.physical_voice = n == 1,
                "control_ms" if (1..=200).contains(&n) => t.control_ms = n,
                "body_drive" if n <= 100 => t.body_drive = n as u8,
                "legato" if n <= 1 => t.legato = n == 1,
                "glide_ms" if n <= 2000 => t.glide_ms = n,
                "harmonic_mix" if n <= 100 => t.harmonic_mix = n as u8,
                "noise_mix" if n <= 100 => t.noise_mix = n as u8,
                "noise_color" if n <= 100 => t.noise_color = n as u8,
                "transient_mix" if n <= 100 => t.transient_mix = n as u8,
                "transient_ms" if (1..=1000).contains(&n) => t.transient_ms = n,
                "resonance_mix" if n <= 100 => t.resonance_mix = n as u8,
                "resonator1_hz" if n <= 20000 => t.resonator1_hz = n,
                "resonator2_hz" if n <= 20000 => t.resonator2_hz = n,
                "resonator_decay_ms" if (1..=5000).contains(&n) => t.resonator_decay_ms = n,
                "brightness_end" if n <= 100 => t.brightness_end = Some(n as u8),
                "body_end" if n <= 100 => t.body_end = n as u8,
                "excitation_start" if n <= 100 => t.excitation_start = n as u8,
                "excitation_end" if n <= 100 => t.excitation_end = n as u8,
                "vibrato_start_cents" if n <= 100 => t.vibrato_start_cents = Some(n as u8),
                "vibrato_rate_mhz" if (100..=20000).contains(&n) => t.vibrato_rate_mhz = n as u32,
                _ => self.error(
                    key.span,
                    "MCL103",
                    format!("unknown or out-of-range timbre parameter {}", key.text),
                ),
            }
            if !self.at(SyntaxTokenKind::Comma) {
                break;
            }
            self.bump();
        }
        if preset {
            let defaults = mcore_domain::BodyModel::synthetic_violin();
            t.acoustic_body.enabled = true;
            for (i, mode) in t.acoustic_body.modes.iter_mut().enumerate() {
                if *mode == mcore_domain::BodyMode::default() {
                    *mode = defaults.modes[i];
                }
            }
        }
        Some(t)
    }

    // Positional signature deliberately shared with graph pulse nodes.
    fn parse_pulse_spec(&mut self, heterodyne: bool) -> Option<mcore_domain::PulseSpec> {
        let start = self.current().span;
        let (rate, carriers) = if heterodyne {
            let a = self.parse_as(Dimension::HZ, 1, true)?;
            self.expect(SyntaxTokenKind::Comma, "expected second carrier")?;
            let b = self.parse_as(Dimension::HZ, 1, true)?;
            (
                None,
                Some((
                    Rational::new(a.numerator, a.denominator).ok()?,
                    Rational::new(b.numerator, b.denominator).ok()?,
                )),
            )
        } else {
            (Some(self.parse_control(Dimension::HZ)?), None)
        };
        self.expect(SyntaxTokenKind::Comma, "expected duty")?;
        let duty = self.parse_rational()?;
        let duty = Rational::new(duty.numerator, duty.denominator).ok()?;
        self.expect(SyntaxTokenKind::Comma, "expected amplitude")?;
        let amplitude = self.parse_control(Dimension::SCALAR)?;
        self.expect(SyntaxTokenKind::Comma, "expected harmonics")?;
        let (harmonics, _) = self.parse_signed_integer()?;
        let result = u8::try_from(harmonics)
            .ok()
            .and_then(|n| match (rate, carriers) {
                (Some(rate), None) => mcore_domain::PulseSpec::new(rate, duty, amplitude, n),
                (None, Some((a, b))) => {
                    mcore_domain::PulseSpec::heterodyne(a, b, duty, amplitude, n)
                }
                _ => None,
            });
        if result.is_none() {
            self.error(start,"MCL227","invalid pulse: rate 0.01..20000 Hz, duty (0,1), amplitude 0..1, harmonics 1..32; carriers 20000..96000 Hz with nonzero difference <=20000 Hz");
        }
        result
    }

    fn dsp_input(&mut self) -> Option<u8> {
        let (value, span) = self.parse_signed_integer()?;
        if let Ok(index) = u8::try_from(value) {
            Some(index)
        } else {
            self.error(span, "MCL228", "DSP input must be a nonnegative node index");
            None
        }
    }

    fn parse_dsp_graph(&mut self) -> Option<mcore_domain::GraphSpec> {
        use mcore_domain::DspNode;
        let start = self.current().span;
        let mut nodes = Vec::new();
        loop {
            let name = self.expect_name("expected DSP node name")?;
            self.expect(
                SyntaxTokenKind::LeftParenthesis,
                "expected '(' after DSP node",
            )?;
            let node = match name.text.as_str() {
                "pitch" => DspNode::Pitch,
                "noise" => DspNode::Noise,
                "sine" => DspNode::Sine(self.parse_control(Dimension::HZ)?),
                "pulse" | "heterodyne" => {
                    DspNode::Pulse(self.parse_pulse_spec(name.text == "heterodyne")?)
                }
                "mix" | "multiply" => {
                    let a = self.dsp_input()?;
                    self.expect(SyntaxTokenKind::Comma, "expected second input")?;
                    let b = self.dsp_input()?;
                    if name.text == "mix" {
                        DspNode::Mix { a, b }
                    } else {
                        DspNode::Multiply { a, b }
                    }
                }
                "gain" | "lowpass" | "highpass" | "resonator" | "saturate" => {
                    let input = self.dsp_input()?;
                    self.expect(SyntaxTokenKind::Comma, "expected DSP parameter")?;
                    let control =
                        self.parse_control(if matches!(name.text.as_str(), "gain" | "saturate") {
                            Dimension::SCALAR
                        } else {
                            Dimension::HZ
                        })?;
                    match name.text.as_str() {
                        "gain" => DspNode::Gain {
                            input,
                            amount: control,
                        },
                        "lowpass" => DspNode::Lowpass {
                            input,
                            cutoff: control,
                        },
                        "highpass" => DspNode::Highpass {
                            input,
                            cutoff: control,
                        },
                        "saturate" => DspNode::Saturate {
                            input,
                            drive: control,
                        },
                        _ => {
                            self.expect(SyntaxTokenKind::Comma, "expected decay in ms")?;
                            let (decay, span) = self.parse_integer_as(Dimension::TIME, 1000)?;
                            let Ok(decay_ms) = u32::try_from(decay) else {
                                self.error(span, "MCL228", "invalid resonator decay");
                                return None;
                            };
                            DspNode::Resonator {
                                input,
                                frequency: control,
                                decay_ms,
                            }
                        }
                    }
                }
                _ => {
                    self.error(
                        name.span,
                        "MCL228",
                        "unknown DSP node; use mcore describe builtin.graph",
                    );
                    return None;
                }
            };
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after DSP node",
            )?;
            nodes.push(node);
            if nodes.len() > mcore_domain::MAX_DSP_NODES {
                self.error(start, "MCL228", "graph exceeds 8 nodes");
                return None;
            }
            if !self.at(SyntaxTokenKind::Comma) {
                break;
            }
            self.bump();
            if self.at(SyntaxTokenKind::RightParenthesis) {
                break;
            }
        }
        let graph = mcore_domain::GraphSpec::new(&nodes);
        if graph.is_none() {
            self.error(start,"MCL228","invalid graph: inputs must reference earlier zero-based nodes; check parameter ranges in describe builtin.graph");
        }
        graph
    }

    fn parse_instrument(&mut self) -> Option<InstrumentDeclaration> {
        let start = self.expect_keyword("instrument")?.span;
        let name = self.expect_name("expected instrument name")?;
        self.expect(
            SyntaxTokenKind::Equals,
            "expected '=' after instrument name",
        )?;
        self.expect_keyword("builtin")?;
        self.expect(SyntaxTokenKind::Dot, "expected '.' after builtin namespace")?;
        let kind_name = self.expect_name("expected builtin instrument kind")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after builtin instrument kind",
        )?;
        let kind = match kind_name.text.as_str() {
            "graph" => InstrumentKindSyntax::Graph(self.parse_dsp_graph()?),
            "pulse" | "heterodyne" => {
                InstrumentKindSyntax::Pulse(self.parse_pulse_spec(kind_name.text == "heterodyne")?)
            }
            "sine" => InstrumentKindSyntax::BuiltinSine,
            "physics" => InstrumentKindSyntax::BuiltinPhysics,
            "guitar" => InstrumentKindSyntax::BuiltinGuitar,
            "synth" => InstrumentKindSyntax::Synth(self.parse_timbre()?),
            "sampler" => {
                let field = self.expect_name("expected sampler field 'asset'")?;
                if field.text != "asset" {
                    self.error(
                        field.span,
                        "MCL103",
                        "expected asset as the first sampler field",
                    );
                }
                self.expect(SyntaxTokenKind::Colon, "expected ':' after sampler asset")?;
                let asset = self.expect_name("expected audio asset name")?;
                let mut root_hz = None;
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                    self.expect_keyword("root_hz")?;
                    self.expect(
                        SyntaxTokenKind::Colon,
                        "expected ':' before sample root frequency",
                    )?;
                    let (frequency, span) = self.parse_integer_as(Dimension::HZ, 1)?;
                    root_hz = u32::try_from(frequency)
                        .ok()
                        .and_then(std::num::NonZeroU32::new);
                    if root_hz.is_none() {
                        self.error(span, "MCL103", "root_hz must be a positive u32");
                    }
                }
                InstrumentKindSyntax::BuiltinSampler { asset, root_hz }
            }
            unknown => {
                self.error(
                    kind_name.span,
                    "MCL103",
                    format!(
                        "unknown builtin instrument {unknown:?}; expected sine, synth, physics, guitar, sampler, pulse, heterodyne or graph"
                    ),
                );
                InstrumentKindSyntax::BuiltinSine
            }
        };
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after builtin instrument",
            )?
            .span;

        Some(InstrumentDeclaration {
            name,
            kind,
            span: start.cover(end),
        })
    }

    fn parse_bus(&mut self) -> Option<BusDeclaration> {
        let start = self.expect_keyword("bus")?.span;
        let name = self.expect_name("expected bus name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after bus name")?;
        let kind_name = self.expect_name("expected bus kind")?;
        let kind = match kind_name.text.as_str() {
            "master" => BusKindSyntax::Master,
            "channel" => BusKindSyntax::Channel,
            "group" => BusKindSyntax::Group,
            "aux" => BusKindSyntax::Aux,
            unknown => {
                self.error(
                    kind_name.span,
                    "MCL103",
                    format!(
                        "unknown bus kind {unknown:?}; expected master, channel, group, or aux"
                    ),
                );
                BusKindSyntax::Group
            }
        };
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after bus kind",
        )?;

        let mut output = None;
        let mut gain = None;
        let mut pan = None;
        let mut reverb = mcore_domain::Reverb::default();
        let mut reverb_seen = std::collections::HashSet::new();
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected bus field name")?;
            self.expect(SyntaxTokenKind::Colon, "expected ':' after bus field")?;
            match field.text.as_str() {
                "output" => {
                    let value = self.expect_name("expected output bus name")?;
                    self.set_name_field(&mut output, field.span, value, "output");
                }
                "gain" => {
                    let value = self.parse_rational()?;
                    self.set_literal_field(&mut gain, field.span, value, "gain");
                }
                "pan" => {
                    let value = self.parse_rational()?;
                    self.set_literal_field(&mut pan, field.span, value, "pan");
                }
                "reverb_mix" | "reverb_decay_ms" | "reverb_damping" | "reverb_diffusion" => {
                    if !reverb_seen.insert(field.text.clone()) {
                        self.error(field.span, "MCL102", "duplicate reverb parameter");
                    }
                    let (value, span) = self.parse_signed_integer()?;
                    match field.text.as_str() {
                        "reverb_mix" if (0..=100).contains(&value) => reverb.mix = value as u8,
                        "reverb_decay_ms" if (100..=12000).contains(&value) => {
                            reverb.decay_ms = value as u32
                        }
                        "reverb_damping" if (0..=100).contains(&value) => {
                            reverb.damping = value as u8
                        }
                        "reverb_diffusion" if (0..=100).contains(&value) => {
                            reverb.diffusion = value as u8
                        }
                        _ => self.error(span, "MCL103", "reverb parameter outside allowed range"),
                    }
                }
                unknown => {
                    self.error(
                        field.span,
                        "MCL103",
                        format!("unknown bus field {unknown:?}; expected output, gain, pan, or reverb parameter"),
                    );
                    self.recover_until(&[
                        SyntaxTokenKind::Comma,
                        SyntaxTokenKind::RightParenthesis,
                    ]);
                }
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between bus fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after bus declaration",
            )?
            .span;

        Some(BusDeclaration {
            name,
            kind,
            output,
            gain,
            pan,
            reverb,
            span: start.cover(end),
        })
    }

    fn parse_send(&mut self) -> Option<SendDeclaration> {
        let start = self.expect_keyword("send")?.span;
        let name = self.expect_name("expected send name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after send name")?;
        let source = self.expect_name("expected send source bus")?;
        self.expect(SyntaxTokenKind::Arrow, "expected '->' in send route")?;
        let destination = self.expect_name("expected send destination bus")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after send destination",
        )?;

        let mut gain = None;
        let mut musical_delay = None;
        let mut delay_blocks = None;
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected send field name")?;
            self.expect(SyntaxTokenKind::Colon, "expected ':' after send field")?;
            match field.text.as_str() {
                "gain" => {
                    let value = self.parse_rational()?;
                    self.set_literal_field(&mut gain, field.span, value, "gain");
                }
                "delay" => {
                    let (quantity, span) = self.parse_quantity()?;
                    let literal = Self::literal(quantity.value, span);
                    let value = if quantity.dimension == Dimension::BEATS {
                        self.expect_keyword("on")?;
                        let clock = self.expect_name("expected delay clock after on")?;
                        musical_delay = Some((clock, literal));
                        0
                    } else if quantity.dimension == Dimension::BLOCKS
                        && literal.denominator == 1
                        && u32::try_from(literal.numerator).is_ok()
                    {
                        literal.numerator as u32
                    } else {
                        self.error(
                            span,
                            "MCL103",
                            "use an unsigned block count or positive beats on CLOCK",
                        );
                        0
                    };
                    if delay_blocks.replace(value).is_some() {
                        self.error(field.span, "MCL102", "duplicate send field 'delay'");
                    }
                }
                unknown => {
                    self.error(
                        field.span,
                        "MCL103",
                        format!("unknown send field {unknown:?}; expected gain or delay"),
                    );
                    self.recover_until(&[
                        SyntaxTokenKind::Comma,
                        SyntaxTokenKind::RightParenthesis,
                    ]);
                }
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between send fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after send declaration",
            )?
            .span;
        if gain.is_none() {
            self.error(name.span, "MCL104", "send is missing required field 'gain'");
        }

        Some(SendDeclaration {
            name,
            source,
            destination,
            gain,
            musical_delay,
            delay_blocks: delay_blocks.unwrap_or(0),
            span: start.cover(end),
        })
    }

    fn parse_automation(&mut self) -> Option<AutomationDeclaration> {
        let start = self.expect_keyword("automation")?.span;
        let name = self.expect_name("expected automation lane name")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after automation lane name",
        )?;

        let mut target = None;
        let mut clock = None;
        let mut depth = None;
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected automation field name")?;
            self.expect(
                SyntaxTokenKind::Colon,
                "expected ':' after automation field",
            )?;
            match field.text.as_str() {
                "target" => {
                    let bus = self.expect_name("expected target bus name")?;
                    self.expect(
                        SyntaxTokenKind::Dot,
                        "expected '.' between target bus and parameter",
                    )?;
                    let parameter = self.expect_name("expected target parameter name")?;
                    let kind = match parameter.text.as_str() {
                        "gain" => ParameterKindSyntax::Gain,
                        "pan" => ParameterKindSyntax::Pan,
                        unknown => {
                            self.error(
                                parameter.span,
                                "MCL103",
                                format!(
                                    "unknown automatable parameter {unknown:?}; expected gain or pan"
                                ),
                            );
                            ParameterKindSyntax::Gain
                        }
                    };
                    let value = ParameterTargetSyntax {
                        span: bus.span.cover(parameter.span),
                        bus,
                        kind,
                    };
                    if target.replace(value).is_some() {
                        self.error(field.span, "MCL102", "duplicate automation field 'target'");
                    }
                }
                "clock" => {
                    let value = self.expect_name("expected automation clock name")?;
                    self.set_name_field(&mut clock, field.span, value, "clock");
                }
                "depth" => {
                    let value = self.parse_rational()?;
                    self.set_literal_field(&mut depth, field.span, value, "depth");
                }
                unknown => {
                    self.error(
                        field.span,
                        "MCL103",
                        format!(
                            "unknown automation field {unknown:?}; expected target, clock, or depth"
                        ),
                    );
                    self.recover_until(&[
                        SyntaxTokenKind::Comma,
                        SyntaxTokenKind::RightParenthesis,
                    ]);
                }
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between automation fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after automation fields",
        )?;
        self.expect(
            SyntaxTokenKind::LeftBrace,
            "expected '{' before automation points",
        )?;

        let mut points = Vec::new();
        while !self.at(SyntaxTokenKind::RightBrace) && !self.at(SyntaxTokenKind::EndOfFile) {
            if self.at_keyword("use_curve") {
                let start = self.bump().span;
                self.expect(
                    SyntaxTokenKind::LeftParenthesis,
                    "expected '(' after use_curve",
                )?;
                let curve = self.parse_control(Dimension::SCALAR)?;
                self.expect(SyntaxTokenKind::Comma, "expected duration in beats")?;
                let duration = self.parse_as(Dimension::BEATS, 1, true)?;
                self.expect(
                    SyntaxTokenKind::RightParenthesis,
                    "expected ')' after use_curve",
                )?;
                let duration = Rational::new(duration.numerator, duration.denominator).ok()?;
                if !duration.is_positive()
                    || !points.is_empty()
                    || !self.at(SyntaxTokenKind::RightBrace)
                {
                    self.error(
                        start,
                        "MCL226",
                        "use_curve must be sole automation body and duration must be positive",
                    );
                    return None;
                }
                for (pos, value) in curve.points() {
                    let Ok(position) = pos.checked_mul(duration) else {
                        self.error(start, "MCL222", "curve position overflow");
                        return None;
                    };
                    points.push(AutomationPointSyntax {
                        position: Self::literal(position, start),
                        value: Self::literal(*value, start),
                        span: start,
                    });
                }
                break;
            }
            if !self.at_keyword("point") {
                self.error_current("MCL100", "expected point(POSITION, VALUE)");
                self.recover_until(&[SyntaxTokenKind::RightBrace]);
                break;
            }
            let point_start = self.expect_keyword("point")?.span;
            self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after point")?;
            let position = self.parse_as(Dimension::BEATS, 1, true)?;
            self.expect(
                SyntaxTokenKind::Comma,
                "expected ',' between point position and value",
            )?;
            let value = self.parse_rational()?;
            let point_end = self
                .expect(
                    SyntaxTokenKind::RightParenthesis,
                    "expected ')' after automation point",
                )?
                .span;
            points.push(AutomationPointSyntax {
                position,
                value,
                span: point_start.cover(point_end),
            });
        }
        let end = self
            .expect(
                SyntaxTokenKind::RightBrace,
                "expected '}' after automation points",
            )?
            .span;

        if target.is_none() {
            self.error(
                name.span,
                "MCL104",
                "automation is missing required field 'target'",
            );
        }
        if clock.is_none() {
            self.error(
                name.span,
                "MCL104",
                "automation is missing required field 'clock'",
            );
        }

        Some(AutomationDeclaration {
            name,
            target,
            clock,
            depth,
            points,
            span: start.cover(end),
        })
    }

    fn parse_arrangement(&mut self) -> Option<ArrangementDeclaration> {
        let start = self.expect_keyword("arrangement")?.span;
        let name = self.expect_name("expected arrangement name")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after arrangement name",
        )?;
        let mut clock = None;
        let mut start_section = None;
        let mut default_route = None;
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected arrangement field name")?;
            self.expect(
                SyntaxTokenKind::Colon,
                "expected ':' after arrangement field",
            )?;
            let value = self.expect_name("expected arrangement field value")?;
            match field.text.as_str() {
                "clock" => self.set_name_field(&mut clock, field.span, value, "clock"),
                "start" => self.set_name_field(&mut start_section, field.span, value, "start"),
                "default" => self.set_name_field(&mut default_route, field.span, value, "default"),
                unknown => self.error(
                    field.span,
                    "MCL103",
                    format!(
                        "unknown arrangement field {unknown:?}; expected clock, start, or default"
                    ),
                ),
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between arrangement fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after arrangement fields",
        )?;
        self.expect(
            SyntaxTokenKind::LeftBrace,
            "expected '{' before arrangement graph",
        )?;

        let mut sections = Vec::new();
        let mut transitions = Vec::new();
        while !self.at(SyntaxTokenKind::RightBrace) && !self.at(SyntaxTokenKind::EndOfFile) {
            let before = self.cursor;
            if self.at_keyword("section") {
                if let Some(section) = self.parse_arrangement_section() {
                    sections.push(section);
                }
            } else if self.at_keyword("transition") {
                if let Some(transition) = self.parse_arrangement_transition() {
                    transitions.push(transition);
                }
            } else {
                self.error_current(
                    "MCL100",
                    "expected 'section' or 'transition' inside arrangement",
                );
                self.recover_arrangement_statement();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self
            .expect(
                SyntaxTokenKind::RightBrace,
                "expected '}' after arrangement graph",
            )?
            .span;

        if clock.is_none() {
            self.error(
                name.span,
                "MCL104",
                "arrangement is missing required field 'clock'",
            );
        }
        if start_section.is_none() {
            self.error(
                name.span,
                "MCL104",
                "arrangement is missing required field 'start'",
            );
        }
        if default_route.is_none() {
            self.error(
                name.span,
                "MCL104",
                "arrangement is missing required field 'default'",
            );
        }
        Some(ArrangementDeclaration {
            name,
            clock,
            start: start_section,
            default_route,
            sections,
            transitions,
            span: start.cover(end),
        })
    }

    fn parse_arrangement_section(&mut self) -> Option<ArrangementSectionSyntax> {
        let start = self.expect_keyword("section")?.span;
        let name = self.expect_name("expected section name")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after section name",
        )?;
        let mut duration = None;
        let mut tracks = Vec::new();
        let mut tracks_seen = false;
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected section field name")?;
            self.expect(SyntaxTokenKind::Colon, "expected ':' after section field")?;
            match field.text.as_str() {
                "duration" => {
                    let value = self.parse_as(Dimension::BEATS, 1, true)?;
                    self.set_literal_field(&mut duration, field.span, value, "duration");
                }
                "tracks" => {
                    if tracks_seen {
                        self.error(field.span, "MCL102", "duplicate field 'tracks'");
                    }
                    tracks_seen = true;
                    self.expect(
                        SyntaxTokenKind::LeftParenthesis,
                        "expected '(' before section track list",
                    )?;
                    while !self.at(SyntaxTokenKind::RightParenthesis)
                        && !self.at(SyntaxTokenKind::EndOfFile)
                    {
                        tracks.push(self.expect_name("expected track name in section")?);
                        if self.at(SyntaxTokenKind::Comma) {
                            self.bump();
                        } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                            self.error_current("MCL100", "expected ',' between section tracks");
                            self.recover_until(&[
                                SyntaxTokenKind::Comma,
                                SyntaxTokenKind::RightParenthesis,
                            ]);
                            if self.at(SyntaxTokenKind::Comma) {
                                self.bump();
                            }
                        }
                    }
                    self.expect(
                        SyntaxTokenKind::RightParenthesis,
                        "expected ')' after section track list",
                    )?;
                }
                unknown => {
                    self.error(
                        field.span,
                        "MCL103",
                        format!("unknown section field {unknown:?}; expected duration or tracks"),
                    );
                    self.recover_until(&[
                        SyntaxTokenKind::Comma,
                        SyntaxTokenKind::RightParenthesis,
                    ]);
                }
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between section fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after section declaration",
            )?
            .span;
        if duration.is_none() {
            self.error(
                name.span,
                "MCL104",
                "section is missing required field 'duration'",
            );
        }
        if !tracks_seen {
            self.error(
                name.span,
                "MCL104",
                "section is missing required field 'tracks'",
            );
        } else if tracks.is_empty() {
            self.error(name.span, "MCL104", "section track list must not be empty");
        }
        Some(ArrangementSectionSyntax {
            name,
            duration,
            tracks,
            span: start.cover(end),
        })
    }

    fn parse_arrangement_transition(&mut self) -> Option<ArrangementTransitionSyntax> {
        let start = self.expect_keyword("transition")?.span;
        let source = self.expect_name("expected transition source section")?;
        self.expect(
            SyntaxTokenKind::Arrow,
            "expected '->' in arrangement transition",
        )?;
        let destination = self.expect_name("expected transition destination section")?;
        let kind = if self.at_keyword("when") {
            self.bump();
            ArrangementTransitionKindSyntax::Route(
                self.expect_name("expected route name after 'when'")?,
            )
        } else if self.at_keyword("repeat") {
            self.bump();
            let token = self.expect(
                SyntaxTokenKind::Integer,
                "expected repeat count after 'repeat'",
            )?;
            let times =
                self.parse_u32_token(&token, "MCL101", "repeat count must fit 1..4294967295")?;
            if times == 0 {
                self.error(token.span, "MCL101", "repeat count must be positive");
            }
            ArrangementTransitionKindSyntax::Repeat {
                times,
                span: token.span,
            }
        } else {
            ArrangementTransitionKindSyntax::Always
        };
        let end = self.previous_significant_span().unwrap_or(destination.span);
        Some(ArrangementTransitionSyntax {
            source,
            destination,
            kind,
            span: start.cover(end),
        })
    }

    fn parse_track(&mut self) -> Option<TrackDeclaration> {
        let outer = self.constants.clone();
        let patterns = self.patterns.clone();
        let result = self.parse_track_inner();
        self.constants = outer;
        self.patterns = patterns;
        result
    }

    fn parse_track_inner(&mut self) -> Option<TrackDeclaration> {
        let start = self.expect_keyword("track")?.span;
        let name = self.expect_name("expected track name")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after track name",
        )?;

        let mut clock = None;
        let mut tuning = None;
        let mut instrument = None;
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let Some(field) = self.expect_name("expected track field name") else {
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
                continue;
            };
            self.expect(
                SyntaxTokenKind::Colon,
                "expected ':' after track field name",
            );
            let value = self.expect_name("expected referenced declaration name");
            match (field.text.as_str(), value) {
                ("clock", Some(value)) => {
                    self.set_track_field(&mut clock, field.span, value, "clock")
                }
                ("tuning", Some(value)) => {
                    self.set_track_field(&mut tuning, field.span, value, "tuning")
                }
                ("instrument", Some(value)) => {
                    self.set_track_field(&mut instrument, field.span, value, "instrument")
                }
                (unknown, _) => self.error(
                    field.span,
                    "MCL103",
                    format!(
                        "unknown track field {unknown:?}; expected clock, tuning, or instrument"
                    ),
                ),
            }

            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between track fields");
                self.recover_until(&[SyntaxTokenKind::Comma, SyntaxTokenKind::RightParenthesis]);
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                }
            }
        }
        self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after track fields",
        )?;
        self.expect(SyntaxTokenKind::Arrow, "expected '->' before track output")?;
        let output = self.expect_name("expected output bus name")?;
        self.expect(SyntaxTokenKind::LeftBrace, "expected '{' before track body")?;

        let mut statements = Vec::new();
        while !self.at(SyntaxTokenKind::RightBrace) && !self.at(SyntaxTokenKind::EndOfFile) {
            let before = self.cursor;
            if self.at_keyword("const") {
                self.parse_constant();
            } else if self.at_keyword("pattern") {
                self.parse_pattern_definition();
            } else if self.at_keyword("for") {
                if let Some(expression) = self.parse_loop() {
                    statements.push(TrackStatement::Play {
                        span: expression.span(),
                        expression,
                    });
                }
            } else if self.at_keyword("let") {
                if let Some(statement) = self.parse_let_statement() {
                    statements.push(statement);
                }
            } else if self.at_keyword("play") {
                if let Some(statement) = self.parse_play_statement() {
                    statements.push(statement);
                }
            } else if self.at_keyword("event") {
                if let Some(statement) = self.parse_event_statement() {
                    statements.push(statement);
                }
            } else {
                self.error_current(
                    "MCL100",
                    "expected 'let', 'play', or 'event' inside track body",
                );
                self.recover_track_statement();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self
            .expect(SyntaxTokenKind::RightBrace, "expected '}' after track body")?
            .span;

        if clock.is_none() {
            self.error(
                name.span,
                "MCL104",
                "track is missing required field 'clock'",
            );
        }
        if tuning.is_none() {
            self.error(
                name.span,
                "MCL104",
                "track is missing required field 'tuning'",
            );
        }
        if instrument.is_none() {
            self.error(
                name.span,
                "MCL104",
                "track is missing required field 'instrument'",
            );
        }

        Some(TrackDeclaration {
            name,
            clock,
            tuning,
            instrument,
            output,
            statements,
            span: start.cover(end),
        })
    }

    fn parse_let_statement(&mut self) -> Option<TrackStatement> {
        let start = self.expect_keyword("let")?.span;
        let name = self.expect_name("expected local pattern name")?;
        self.expect(
            SyntaxTokenKind::Equals,
            "expected '=' after local pattern name",
        )?;
        let expression = self.parse_expression()?;
        let span = start.cover(expression.span());
        Some(TrackStatement::Let {
            name,
            expression,
            span,
        })
    }

    fn parse_play_statement(&mut self) -> Option<TrackStatement> {
        let start = self.expect_keyword("play")?.span;
        let expression = self.parse_expression()?;
        let span = start.cover(expression.span());
        Some(TrackStatement::Play { expression, span })
    }

    fn parse_event_statement(&mut self) -> Option<TrackStatement> {
        let start = self.expect_keyword("event")?.span;
        let name = self.expect_name("expected materialized event name")?;
        self.expect_keyword("at")?;
        let position = self.parse_as(Dimension::BEATS, 1, true)?;
        self.expect_keyword("from")?;
        let source_event = self.parse_string_literal("expected quoted source event id")?;
        self.expect(
            SyntaxTokenKind::Equals,
            "expected '=' before materialized note",
        )?;
        let expression = self.parse_primary_expression()?;
        let span = start.cover(expression.span());
        Some(TrackStatement::Event {
            name,
            position,
            source_event,
            expression,
            span,
        })
    }

    fn parse_expression(&mut self) -> Option<Expression> {
        if self.expression_depth >= MAX_PATTERN_DEPTH {
            self.error_current("MCL224", "pattern nesting limit exceeded");
            return None;
        }
        if (self.loop_depth > 0 || !self.active_patterns.is_empty()) && !self.charge_expansion() {
            return None;
        }
        self.expression_depth += 1;
        let result = self.parse_expression_inner();
        self.expression_depth -= 1;
        result
    }

    fn parse_expression_inner(&mut self) -> Option<Expression> {
        let source = self.parse_primary_expression()?;
        let start = source.span();
        let mut transforms = Vec::new();
        let mut end = start;

        while self.at(SyntaxTokenKind::Dot) {
            let dot = self.bump();
            let Some(method) = self.expect_name("expected transform name after '.'") else {
                return Some(Expression::Invalid { span: dot.span });
            };
            self.expect(
                SyntaxTokenKind::LeftParenthesis,
                "expected '(' after transform name",
            )?;
            match method.text.as_str() {
                "repeat" => {
                    let (value, span) = self.parse_signed_integer()?;
                    let count = match u32::try_from(value) {
                        Ok(count) if count > 0 => count,
                        _ => {
                            self.error(span, "MCL101", "repeat count must be a positive u32");
                            return None;
                        }
                    };
                    let closing = self.expect(
                        SyntaxTokenKind::RightParenthesis,
                        "expected ')' after repeat count",
                    )?;
                    end = closing.span;
                    transforms.push(Transform::Repeat {
                        count,
                        span: method.span.cover(closing.span),
                    });
                }
                "stretch" => {
                    let factor = self.parse_rational()?;
                    let closing = self.expect(
                        SyntaxTokenKind::RightParenthesis,
                        "expected ')' after stretch factor",
                    )?;
                    end = closing.span;
                    transforms.push(Transform::Stretch {
                        factor,
                        span: method.span.cover(closing.span),
                    });
                }
                "transpose" | "invert" => {
                    let (value, _) = self.parse_signed_integer()?;
                    end = self
                        .expect(
                            SyntaxTokenKind::RightParenthesis,
                            "expected ')' after transform",
                        )?
                        .span;
                    let span = method.span.cover(end);
                    transforms.push(if method.text == "transpose" {
                        Transform::Transpose { steps: value, span }
                    } else {
                        Transform::Invert { axis: value, span }
                    });
                }
                "reverse" => {
                    end = self
                        .expect(
                            SyntaxTokenKind::RightParenthesis,
                            "expected ')' after reverse",
                        )?
                        .span;
                    transforms.push(Transform::Reverse {
                        span: method.span.cover(end),
                    });
                }
                "offset" | "velocity" => {
                    let value = if method.text == "offset" {
                        self.parse_as(Dimension::BEATS, 1, true)?
                    } else {
                        self.parse_rational()?
                    };
                    end = self
                        .expect(
                            SyntaxTokenKind::RightParenthesis,
                            "expected ')' after transform",
                        )?
                        .span;
                    let span = method.span.cover(end);
                    transforms.push(if method.text == "offset" {
                        Transform::Offset {
                            amount: value,
                            span,
                        }
                    } else {
                        Transform::Velocity {
                            factor: value,
                            span,
                        }
                    });
                }
                unknown => {
                    self.error(
                        method.span,
                        "MCL103",
                        format!("unknown transform {unknown:?}; use mcore describe for supported transforms"),
                    );
                    self.recover_until(&[SyntaxTokenKind::RightParenthesis]);
                    if self.at(SyntaxTokenKind::RightParenthesis) {
                        end = self.bump().span;
                    }
                }
            }
        }

        if transforms.is_empty() {
            Some(source)
        } else {
            Some(Expression::Transformed {
                source: Box::new(source),
                transforms,
                span: start.cover(end),
            })
        }
    }

    fn parse_primary_expression(&mut self) -> Option<Expression> {
        if self.at(SyntaxTokenKind::LeftParenthesis) {
            self.bump();
            let expression = self.parse_expression();
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after grouped expression",
            );
            return expression;
        }

        let name = self.expect_name("expected pattern expression")?;
        match name.text.as_str() {
            "note" => self.parse_note(name.span),
            "rest" => self.parse_rest(name.span),
            "seq" => self.parse_sequence(name.span, false),
            "par" => self.parse_sequence(name.span, true),
            "euclidean" | "walk" | "choose" | "markov"
                if self.at(SyntaxTokenKind::LeftParenthesis)
                    && !self.patterns.contains_key(&name.text) =>
            {
                self.parse_generator(name)
            }
            "for" if self.at(SyntaxTokenKind::Identifier) => {
                self.parse_loop_after_keyword(name.span)
            }
            _ if self.at(SyntaxTokenKind::LeftParenthesis) => self.parse_pattern_call(name),
            _ => Some(Expression::Reference(name)),
        }
    }

    fn generator_integer(&mut self) -> Option<i64> {
        let value = self.parse_signed_integer()?.0;
        self.expect(
            SyntaxTokenKind::Comma,
            "expected ',' between generator arguments",
        )?;
        Some(value)
    }

    fn generator_count(&mut self, count: i64, span: TextSpan) -> Option<u32> {
        if !(1..=i64::from(MAX_REPEAT_COUNT)).contains(&count) {
            self.error(span, "MCL224", "generator count must be in 1..=10000");
            return None;
        }
        let count = count as u32;
        let Some(total) = self.generated_steps.checked_add(count as usize) else {
            self.error(span, "MCL224", "generated expansion work limit exceeded");
            return None;
        };
        if total > MAX_GENERATED_STEPS {
            self.error(span, "MCL224", "generated expansion work limit exceeded");
            return None;
        }
        self.generated_steps = total;
        Some(count)
    }

    fn parse_generator(&mut self, name: Name) -> Option<Expression> {
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after generator",
        )?;
        let generator = match name.text.as_str() {
            "euclidean" => {
                let hits = self.generator_integer()?;
                let steps = self.generator_integer()?;
                let degree = self.generator_integer()?;
                let duration = self.parse_as(Dimension::BEATS, 1, true)?;
                let rotation = if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                    self.parse_signed_integer()?.0
                } else {
                    0
                };
                let steps = self.generator_count(steps, name.span)?;
                if !(0..=i64::from(steps)).contains(&hits) {
                    self.error(name.span, "MCL225", "euclidean hits must be in 0..=steps");
                    return None;
                }
                Generator::Euclidean {
                    hits: hits as u32,
                    steps,
                    degree,
                    duration,
                    rotation,
                }
            }
            "walk" => {
                let seed = self.generator_integer()?;
                let count = self.generator_integer()?;
                let count = self.generator_count(count, name.span)?;
                let root = self.generator_integer()?;
                let step = self.generator_integer()?;
                let low = self.generator_integer()?;
                let high = self.generator_integer()?;
                let duration = self.parse_as(Dimension::BEATS, 1, true)?;
                if step <= 0 || low > root || root > high {
                    self.error(
                        name.span,
                        "MCL225",
                        "walk needs step > 0 and low <= root <= high",
                    );
                    return None;
                }
                Generator::Walk {
                    seed,
                    count,
                    root,
                    step,
                    low,
                    high,
                    duration,
                }
            }
            "choose" | "markov" => {
                let seed = self.generator_integer()?;
                let count = self.generator_integer()?;
                let count = self.generator_count(count, name.span)?;
                let markov = name.text == "markov";
                let start = if markov { self.generator_integer()? } else { 0 };
                let mut states = Vec::new();
                let mut rows = Vec::new();
                loop {
                    if states.len() >= MAX_GENERATOR_STATES {
                        self.error(name.span, "MCL224", "too many generator states (max 16)");
                        return None;
                    }
                    if markov {
                        self.expect_keyword("state")?;
                        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after state")?;
                    }
                    states.push(self.parse_expression()?);
                    if markov {
                        let mut row = Vec::new();
                        while self.at(SyntaxTokenKind::Comma) {
                            self.bump();
                            let (weight, span) = self.parse_signed_integer()?;
                            let Ok(weight) = u32::try_from(weight) else {
                                self.error(
                                    span,
                                    "MCL225",
                                    "markov weights must be nonnegative u32",
                                );
                                return None;
                            };
                            if row.len() >= MAX_GENERATOR_STATES {
                                self.error(span, "MCL224", "too many transition weights");
                                return None;
                            }
                            row.push(weight);
                        }
                        self.expect(
                            SyntaxTokenKind::RightParenthesis,
                            "expected ')' after state",
                        )?;
                        rows.push(row);
                    }
                    if !self.at(SyntaxTokenKind::Comma) {
                        break;
                    }
                    self.bump();
                }
                if start < 0
                    || start as u64 >= states.len() as u64
                    || (markov
                        && rows
                            .iter()
                            .any(|row| row.len() != states.len() || row.iter().all(|w| *w == 0)))
                {
                    self.error(
                        name.span,
                        "MCL225",
                        "markov needs valid start and one positive-sum weight row per state",
                    );
                    return None;
                }
                Generator::Choice {
                    seed,
                    count,
                    start: start as usize,
                    states,
                    weights: markov.then_some(rows),
                }
            }
            _ => unreachable!(),
        };
        let end = self
            .expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after generator",
            )?
            .span;
        Some(Expression::Generated {
            generator: Box::new(generator),
            span: name.span.cover(end),
        })
    }

    fn parse_note(&mut self, start: TextSpan) -> Option<Expression> {
        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after note")?;
        let (degree, degree_span) = self.parse_signed_integer()?;
        let mut duration = None;
        let mut velocity = None;
        let mut pan = None;
        let mut articulation = None;
        let mut pressure_start = None;
        let mut pressure_end = None;
        let mut gesture = mcore_domain::PerformanceGesture::DEFAULT;
        let mut extra_seen = std::collections::HashSet::new();

        if self.at(SyntaxTokenKind::Comma) {
            self.bump();
        }
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let field = self.expect_name("expected note field name")?;
            self.expect(SyntaxTokenKind::Colon, "expected ':' after note field name")?;
            if field.text == "articulation" {
                let name = self.expect_name("expected articulation name")?;
                let value = match name.text.as_str() {
                    "normal" => mcore_domain::Articulation::Normal,
                    "accent" => mcore_domain::Articulation::Accent,
                    "staccato" => mcore_domain::Articulation::Staccato,
                    "tenuto" => mcore_domain::Articulation::Tenuto,
                    "legato" => mcore_domain::Articulation::Legato,
                    _ => {
                        self.error(name.span, "MCL103", "unknown articulation");
                        mcore_domain::Articulation::Normal
                    }
                };
                if articulation.replace(value).is_some() {
                    self.error(field.span, "MCL102", "duplicate articulation");
                }
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                    self.error_current("MCL100", "expected ',' between note fields");
                    break;
                }
                continue;
            }
            if let Some(index) = mcore_domain::GESTURE_LANES
                .iter()
                .position(|(name, _, _)| *name == field.text.as_str())
            {
                if !extra_seen.insert(field.text.clone()) {
                    self.error(field.span, "MCL102", "duplicate gesture lane");
                }
                let (_, min, max) = mcore_domain::GESTURE_LANES[index];
                if self.at_keyword("curve") {
                    let curve = self.parse_control(Dimension::SCALAR)?;
                    let mut lane = mcore_domain::GestureLane::default();
                    for (pos, val) in curve.points() {
                        let Ok(pos) = pos.checked_mul(Rational::from_integer(1000)) else {
                            self.error(field.span, "MCL226", "gesture position overflow");
                            return None;
                        };
                        if pos.denominator() != 1
                            || val.denominator() != 1
                            || !(i64::from(min)..=i64::from(max)).contains(&val.numerator())
                        {
                            self.error(
                                field.span,
                                "MCL226",
                                "gesture curve needs integer values and positions on 1/1000 grid",
                            );
                            return None;
                        }
                        lane.points[usize::from(lane.len)] = mcore_domain::GesturePoint {
                            position: pos.numerator() as u16,
                            value: val.numerator() as i16,
                        };
                        lane.len += 1;
                    }
                    if !lane.valid(min, max) {
                        self.error(field.span, "MCL226", "invalid gesture curve");
                        return None;
                    }
                    gesture.lanes[index] = lane;
                    if self.at(SyntaxTokenKind::Comma) {
                        self.bump();
                    } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                        self.error_current("MCL100", "expected ',' between note fields");
                        return None;
                    }
                    continue;
                }
                self.expect(
                    SyntaxTokenKind::LeftParenthesis,
                    "expected curve (position,value,...)",
                )?;
                let mut lane = mcore_domain::GestureLane::default();
                loop {
                    let (pos, span) = self.parse_signed_integer()?;
                    self.expect(
                        SyntaxTokenKind::Comma,
                        "expected ',' between curve position and value",
                    )?;
                    let (val, _) = self.parse_signed_integer()?;
                    if !(0..=1000).contains(&pos)
                        || !(i64::from(min)..=i64::from(max)).contains(&val)
                        || lane.len >= 8
                    {
                        self.error(span, "MCL103", format!("{} requires 2..=8 points, positions 0..=1000 and values {min}..={max}", field.text));
                        return None;
                    }
                    lane.points[usize::from(lane.len)] = mcore_domain::GesturePoint {
                        position: pos as u16,
                        value: val as i16,
                    };
                    lane.len += 1;
                    if !self.at(SyntaxTokenKind::Comma) {
                        break;
                    }
                    self.bump();
                }
                self.expect(
                    SyntaxTokenKind::RightParenthesis,
                    "expected ')' after curve",
                )?;
                if !lane.valid(min, max) {
                    self.error(
                        field.span,
                        "MCL103",
                        "curve must start at 0, end at 1000, and strictly increase in position",
                    );
                }
                gesture.lanes[index] = lane;
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                    self.error_current("MCL100", "expected ',' between note fields");
                    break;
                }
                continue;
            }
            if matches!(
                field.text.as_str(),
                "string_id" | "gate_delay_ms" | "gate_trim_ms"
            ) {
                let (n, span) = self.parse_signed_integer()?;
                if !extra_seen.insert(field.text.clone()) {
                    self.error(field.span, "MCL102", "duplicate gesture field");
                }
                match field.text.as_str() {
                    "string_id" if (1..=4).contains(&n) => gesture.string_id = n as u8,
                    "gate_delay_ms" if (0..=2000).contains(&n) => gesture.gate_delay_ms = n as u16,
                    "gate_trim_ms" if (0..=2000).contains(&n) => gesture.gate_trim_ms = n as u16,
                    _ => self.error(
                        span,
                        "MCL103",
                        "string_id must be 1..=4, gate delay/trim 0..=2000 ms",
                    ),
                }
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                    self.error_current("MCL100", "expected ',' between note fields");
                    break;
                }
                continue;
            }
            if matches!(field.text.as_str(), "pressure_start" | "pressure_end") {
                let (n, span) = self.parse_signed_integer()?;
                if !(0..=100).contains(&n) {
                    self.error(span, "MCL103", "pressure must be in 0..=100");
                } else {
                    let slot = if field.text == "pressure_start" {
                        &mut pressure_start
                    } else {
                        &mut pressure_end
                    };
                    if slot.replace(n as u8).is_some() {
                        self.error(field.span, "MCL102", "duplicate pressure field");
                    }
                }
                if self.at(SyntaxTokenKind::Comma) {
                    self.bump();
                } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                    self.error_current("MCL100", "expected ',' between note fields");
                    break;
                }
                continue;
            }
            let value = if field.text == "duration" {
                self.parse_as(Dimension::BEATS, 1, true)?
            } else {
                self.parse_rational()?
            };
            match field.text.as_str() {
                "duration" => self.set_literal_field(&mut duration, field.span, value, "duration"),
                "velocity" => self.set_literal_field(&mut velocity, field.span, value, "velocity"),
                "pan" => self.set_literal_field(&mut pan, field.span, value, "pan"),
                unknown => self.error(
                    field.span,
                    "MCL103",
                    format!("unknown note field {unknown:?}; expected duration, velocity, pan, articulation, pressure_start, or pressure_end"),
                ),
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between note fields");
                break;
            }
        }
        let closing = self.expect(SyntaxTokenKind::RightParenthesis, "expected ')' after note")?;
        let duration = duration.unwrap_or_else(|| {
            self.error(
                degree_span,
                "MCL104",
                "note is missing required field 'duration'",
            );
            RationalLiteral {
                numerator: 1,
                denominator: 1,
                span: degree_span,
            }
        });

        Some(Expression::Note {
            degree,
            degree_span,
            duration,
            velocity,
            pan,
            performance: mcore_domain::PerformanceGesture {
                articulation: articulation.unwrap_or_default(),
                pressure_start: pressure_start.unwrap_or(100),
                pressure_end: pressure_end.or(pressure_start).unwrap_or(100),
                ..gesture
            },
            span: start.cover(closing.span),
        })
    }

    fn parse_rest(&mut self, start: TextSpan) -> Option<Expression> {
        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after rest")?;
        let field = self.expect_name("expected rest field 'duration'")?;
        if field.text != "duration" {
            self.error(
                field.span,
                "MCL103",
                "rest accepts only the 'duration' field",
            );
        }
        self.expect(SyntaxTokenKind::Colon, "expected ':' after rest duration")?;
        let duration = self.parse_as(Dimension::BEATS, 1, true)?;
        if self.at(SyntaxTokenKind::Comma) {
            self.bump();
        }
        let closing = self.expect(SyntaxTokenKind::RightParenthesis, "expected ')' after rest")?;

        Some(Expression::Rest {
            duration,
            span: start.cover(closing.span),
        })
    }

    fn parse_sequence(&mut self, start: TextSpan, parallel: bool) -> Option<Expression> {
        self.expect(SyntaxTokenKind::LeftParenthesis, "expected '(' after seq")?;
        let mut items = Vec::new();
        while !self.at(SyntaxTokenKind::RightParenthesis) && !self.at(SyntaxTokenKind::EndOfFile) {
            let before = self.cursor;
            if let Some(item) = self.parse_expression() {
                items.push(item);
            }
            if self.at(SyntaxTokenKind::Comma) {
                self.bump();
            } else if !self.at(SyntaxTokenKind::RightParenthesis) {
                self.error_current("MCL100", "expected ',' between seq items");
                if self.cursor == before {
                    self.bump();
                }
            }
        }
        let closing = self.expect(SyntaxTokenKind::RightParenthesis, "expected ')' after seq")?;
        Some(if parallel {
            Expression::Parallel {
                items,
                span: start.cover(closing.span),
            }
        } else {
            Expression::Sequence {
                items,
                span: start.cover(closing.span),
            }
        })
    }

    fn charge_expansion(&mut self) -> bool {
        if self.generated_steps >= MAX_GENERATED_STEPS {
            self.error_current("MCL224", "generated expansion work limit exceeded");
            false
        } else {
            self.generated_steps += 1;
            true
        }
    }

    // Capture the original token range, leaving CST tokens untouched. Return the closing token.
    fn capture_body(&mut self) -> Option<(usize, usize, TextSpan)> {
        self.expect(SyntaxTokenKind::LeftBrace, "expected '{' before body")?;
        let start = self.cursor;
        let mut depth = 1usize;
        while !self.at(SyntaxTokenKind::EndOfFile) {
            let index = self.significant_index();
            let token = self.bump();
            match token.kind {
                SyntaxTokenKind::LeftBrace => depth += 1,
                SyntaxTokenKind::RightBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((start, index, token.span));
                    }
                }
                _ => {}
            }
        }
        self.error_current("MCL100", "unterminated body");
        None
    }

    fn parse_pattern_definition(&mut self) -> Option<()> {
        self.expect_keyword("pattern")?;
        let name = self.expect_name("expected pattern name")?;
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after pattern name",
        )?;
        let mut parameters: Vec<Name> = Vec::new();
        while !self.at(SyntaxTokenKind::RightParenthesis) {
            let parameter = self.expect_name("expected scalar parameter name")?;
            if parameters.len() >= 32
                || parameters.iter().any(|item| item.text == parameter.text)
                || self.constants.contains_key(&parameter.text)
            {
                self.error(
                    parameter.span,
                    "MCL225",
                    "duplicate/shadowed parameter or more than 32 parameters",
                );
                return None;
            }
            parameters.push(parameter);
            if !self.at(SyntaxTokenKind::Comma) {
                break;
            }
            self.bump();
        }
        self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after parameters",
        )?;
        let (start, end, _) = self.capture_body()?;
        if self.patterns.len() >= 256
            || self.patterns.contains_key(&name.text)
            || matches!(name.text.as_str(), "note" | "rest" | "seq" | "par" | "for")
        {
            self.error(
                name.span,
                "MCL225",
                "duplicate/reserved pattern name or too many definitions",
            );
            return None;
        }
        self.patterns.insert(
            name.text,
            PatternDefinition {
                parameters,
                start,
                end,
                constants: self.constants.clone(),
            },
        );
        Some(())
    }

    fn parse_pattern_call(&mut self, name: Name) -> Option<Expression> {
        let Some(definition) = self.patterns.get(&name.text).cloned() else {
            self.error(
                name.span,
                "MCL225",
                format!("unknown parameterized pattern {:?}", name.text),
            );
            return None;
        };
        self.expect(
            SyntaxTokenKind::LeftParenthesis,
            "expected '(' after pattern name",
        )?;
        let mut arguments = Vec::new();
        while !self.at(SyntaxTokenKind::RightParenthesis) {
            if arguments.len() >= definition.parameters.len() {
                self.error_current("MCL225", "too many pattern arguments");
                return None;
            }
            arguments.push(self.parse_quantity()?.0);
            if !self.at(SyntaxTokenKind::Comma) {
                break;
            }
            self.bump();
        }
        let closing = self.expect(
            SyntaxTokenKind::RightParenthesis,
            "expected ')' after pattern arguments",
        )?;
        let span = name.span.cover(closing.span);
        if arguments.len() != definition.parameters.len() {
            self.error(span, "MCL225", "wrong number of pattern arguments");
            return None;
        }
        if self.active_patterns.contains(&name.text) {
            self.error(span, "MCL225", "recursive pattern call is not allowed");
            return None;
        }
        if !self.charge_expansion() {
            return None;
        }
        let return_cursor = self.cursor;
        let caller = std::mem::replace(&mut self.constants, definition.constants);
        for (parameter, value) in definition.parameters.iter().zip(arguments) {
            self.constants.insert(parameter.text.clone(), value);
        }
        self.cursor = definition.start;
        self.active_patterns.push(name.text);
        let result = self.parse_expression();
        let complete = self.significant_index() == definition.end;
        self.active_patterns.pop();
        self.cursor = return_cursor;
        self.constants = caller;
        if !complete {
            self.error(
                span,
                "MCL225",
                "pattern body must contain exactly one expression",
            );
            return None;
        }
        // The wrapper has the call-site range; children retain definition ranges.
        Some(Expression::Sequence {
            items: vec![result?],
            span,
        })
    }

    fn parse_loop(&mut self) -> Option<Expression> {
        let start = self.expect_keyword("for")?.span;
        self.parse_loop_after_keyword(start)
    }

    fn parse_loop_after_keyword(&mut self, start: TextSpan) -> Option<Expression> {
        if self.expression_depth >= MAX_PATTERN_DEPTH {
            self.error(start, "MCL224", "loop nesting limit exceeded");
            return None;
        }
        self.expression_depth += 1;
        self.loop_depth += 1;
        let result = self.parse_loop_inner(start);
        self.loop_depth -= 1;
        self.expression_depth -= 1;
        result
    }

    fn parse_loop_inner(&mut self, start: TextSpan) -> Option<Expression> {
        let variable = self.expect_name("expected loop index name")?;
        self.expect_keyword("in")?;
        let (first, _) = self.parse_signed_integer()?;
        self.expect(SyntaxTokenKind::Dot, "expected '..' in loop range")?;
        self.expect(SyntaxTokenKind::Dot, "expected '..' in loop range")?;
        let (last, _) = self.parse_signed_integer()?;
        let (body_start, body_end, closing) = self.capture_body()?;
        let span = start.cover(closing);
        let return_cursor = self.cursor;
        if self.constants.contains_key(&variable.text) {
            self.error(
                variable.span,
                "MCL225",
                "loop index must not shadow a scalar",
            );
            return None;
        }
        if !last
            .checked_sub(first)
            .is_some_and(|n| (1..=i64::from(MAX_REPEAT_COUNT)).contains(&n))
        {
            self.error(
                span,
                "MCL224",
                format!("loop needs 1..={MAX_REPEAT_COUNT} iterations"),
            );
            return None;
        }
        // The loop index is a scalar, visible only through an identifier token in the
        // body. Pattern calls replace the scalar environment with their definition's
        // captured environment plus explicit arguments, so they cannot implicitly
        // read this index. Be conservative: even an unrelated matching identifier
        // disables the fast path.
        let invariant = !self.tokens[body_start..body_end]
            .iter()
            .any(|token| token.kind == SyntaxTokenKind::Identifier && token.text == variable.text);
        let iterations = (last - first) as u32; // range validated above
        let parsed_last = if invariant { first + 1 } else { last };
        let before_steps = self.generated_steps;
        let mut runs: Vec<LoopRun> = Vec::new();
        let result = (|| {
            for index in first..parsed_last {
                self.cursor = body_start;
                if !self.charge_expansion() {
                    return None;
                }
                self.constants.insert(
                    variable.text.clone(),
                    Quantity::scalar(Rational::from_integer(index)),
                );
                let mut items = Vec::new();
                while self.significant_index() < body_end {
                    if !self.charge_expansion() {
                        return None;
                    }
                    if self.at_keyword("play") {
                        self.bump();
                        items.push(self.parse_expression()?);
                    } else if self.at_keyword("for") {
                        items.push(self.parse_loop()?);
                    } else {
                        self.error_current("MCL225", "loop body accepts only play or nested for");
                        return None;
                    }
                }
                if self.significant_index() != body_end || items.is_empty() {
                    self.error(
                        span,
                        "MCL225",
                        "loop body must contain complete nonempty statements",
                    );
                    return None;
                }
                // Include spans and all resolved values in equality. Never merge
                // merely because two source fragments sound similar.
                if let Some(run) = runs.last_mut().filter(|run| run.items == items) {
                    run.count += 1;
                } else {
                    runs.push(LoopRun { items, count: 1 });
                }
            }
            if invariant {
                let per_iteration = self.generated_steps - before_steps;
                let total = per_iteration
                    .checked_mul(iterations as usize)
                    .and_then(|work| before_steps.checked_add(work));
                if !total.is_some_and(|work| work <= MAX_GENERATED_STEPS) {
                    self.error(span, "MCL224", "generated expansion work limit exceeded");
                    return None;
                }
                self.generated_steps = total.expect("validated work");
                runs[0].count = iterations;
            }
            Some(())
        })();
        self.cursor = return_cursor;
        self.constants.remove(&variable.text);
        result?;
        Some(Expression::Loop { runs, span })
    }

    fn parse_constant(&mut self) -> Option<()> {
        self.expect_keyword("const")?;
        let name = self.expect_name("expected constant name")?;
        self.expect(SyntaxTokenKind::Equals, "expected '=' after constant name")?;
        let (value, _) = self.parse_quantity()?;
        if self.constants.len() >= 256 || self.constants.contains_key(&name.text) {
            self.error(
                name.span,
                "MCL220",
                "duplicate/shadowed constant or too many constants",
            );
            return None;
        }
        self.constants.insert(name.text, value);
        Some(())
    }

    fn literal(value: Rational, span: TextSpan) -> RationalLiteral {
        RationalLiteral {
            numerator: value.numerator(),
            denominator: value.denominator(),
            span,
        }
    }

    fn parse_as(
        &mut self,
        dimension: Dimension,
        scale: i64,
        allow_bare: bool,
    ) -> Option<RationalLiteral> {
        let (quantity, span) = self.parse_quantity()?;
        if allow_bare && quantity.dimension == Dimension::SCALAR {
            return Some(Self::literal(quantity.value, span));
        }
        if quantity.dimension != dimension {
            self.error(
                span,
                "MCL221",
                "quantity has the wrong dimension for this field",
            );
            return None;
        }
        match quantity.value.checked_mul(Rational::from_integer(scale)) {
            Ok(value) => Some(Self::literal(value, span)),
            Err(error) => {
                self.error(span, "MCL222", error.to_string());
                None
            }
        }
    }

    fn parse_rational(&mut self) -> Option<RationalLiteral> {
        self.parse_as(Dimension::SCALAR, 1, true)
    }

    fn parse_signed_integer(&mut self) -> Option<(i64, TextSpan)> {
        self.parse_integer_as(Dimension::SCALAR, 1)
    }

    fn parse_integer_as(&mut self, dimension: Dimension, scale: i64) -> Option<(i64, TextSpan)> {
        let literal = self.parse_as(dimension, scale, true)?;
        if literal.denominator != 1 {
            self.error(literal.span, "MCL221", "expected an exact integer");
            return None;
        }
        Some((literal.numerator, literal.span))
    }

    fn parse_quantity(&mut self) -> Option<(Quantity, TextSpan)> {
        if self.scalar_depth >= 64 {
            self.error_current("MCL223", "scalar nesting exceeds 64");
            return None;
        }
        self.scalar_depth += 1;
        let start = self.current().span;
        let result = self.parse_quantity_inner().map(|value| {
            (
                value,
                start.cover(self.previous_significant_span().unwrap_or(start)),
            )
        });
        self.scalar_depth -= 1;
        result
    }

    fn parse_quantity_inner(&mut self) -> Option<Quantity> {
        let value = self.parse_binary(0)?;
        if matches!(
            self.current().text.as_str(),
            "Hz" | "s" | "ms" | "beat" | "beats" | "bpm" | "cent" | "cents" | "block" | "blocks"
        ) {
            let unit = self.bump();
            if let Some(value) = value.unit(&unit.text) {
                return Some(value);
            }
            self.error(
                unit.span,
                "MCL221",
                "unit suffix requires a dimensionless value",
            );
            return None;
        }
        Some(value)
    }

    fn parse_binary(&mut self, minimum: u8) -> Option<Quantity> {
        let mut left = self.parse_scalar_atom()?;
        loop {
            let precedence = match self.current().kind {
                SyntaxTokenKind::Plus | SyntaxTokenKind::Minus => 1,
                SyntaxTokenKind::Star | SyntaxTokenKind::Slash | SyntaxTokenKind::Percent => 2,
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            let op = self.bump();
            // The legacy rational denominator is u64 (not i64). Preserve its full range.
            let large_denominator =
                if op.kind == SyntaxTokenKind::Slash && self.at(SyntaxTokenKind::Integer) {
                    self.current()
                        .text
                        .parse::<u64>()
                        .ok()
                        .filter(|value| *value > i64::MAX as u64)
                } else {
                    None
                };
            let (operator, right) = if let Some(denominator) = large_denominator {
                self.bump();
                ("*", Quantity::scalar(Rational::new(1, denominator).ok()?))
            } else {
                (op.text.as_str(), self.parse_binary(precedence + 1)?)
            };
            match left.binary(operator, right) {
                Some(value) => left = value,
                None => {
                    self.error(op.span, "MCL222", "invalid arithmetic: dimension mismatch, division by zero, noninteger remainder, or overflow");
                    return None;
                }
            }
        }
        Some(left)
    }

    fn parse_scalar_atom(&mut self) -> Option<Quantity> {
        if self.at(SyntaxTokenKind::LeftParenthesis) {
            self.bump();
            let (value, _) = self.parse_quantity()?;
            self.expect(
                SyntaxTokenKind::RightParenthesis,
                "expected ')' after scalar expression",
            )?;
            return Some(value);
        }
        if self.at(SyntaxTokenKind::Identifier) {
            let name = self.bump();
            if let Some(value) = self.constants.get(&name.text) {
                return Some(*value);
            }
            self.error(
                name.span,
                "MCL220",
                format!("unknown scalar {:?}", name.text),
            );
            return None;
        }
        if self.at(SyntaxTokenKind::Minus) {
            let next = self.tokens[self.significant_index() + 1..]
                .iter()
                .find(|token| !token.kind.is_trivia());
            if next.is_some_and(|token| token.kind != SyntaxTokenKind::Integer) {
                let minus = self.bump();
                // Use the same bounded atom recursion as parenthesized expressions.
                if self.scalar_depth >= 64 {
                    self.error(minus.span, "MCL223", "scalar nesting exceeds 64");
                    return None;
                }
                self.scalar_depth += 1;
                let value = self.parse_scalar_atom();
                self.scalar_depth -= 1;
                let mut value = value?;
                value.value = match Rational::ZERO.checked_sub(value.value) {
                    Ok(value) => value,
                    Err(error) => {
                        self.error(minus.span, "MCL222", error.to_string());
                        return None;
                    }
                };
                return Some(value);
            }
        }
        // Preserve the legacy signed literal, including i64::MIN.
        let (value, _) = self.parse_integer_literal()?;
        Some(Quantity::scalar(Rational::from_integer(value)))
    }

    fn parse_integer_literal(&mut self) -> Option<(i64, TextSpan)> {
        let minus = if self.at(SyntaxTokenKind::Minus) {
            Some(self.bump())
        } else {
            None
        };
        let token = self.expect(SyntaxTokenKind::Integer, "expected integer")?;
        let text = if minus.is_some() {
            format!("-{}", token.text)
        } else {
            token.text.clone()
        };
        let span = minus
            .as_ref()
            .map_or(token.span, |minus| minus.span.cover(token.span));
        match text.parse::<i64>() {
            Ok(value) => Some((value, span)),
            Err(_) => {
                self.error(span, "MCL101", "integer is outside the signed 64-bit range");
                None
            }
        }
    }

    fn parse_string_literal(&mut self, message: &str) -> Option<StringLiteral> {
        let token = self.expect(SyntaxTokenKind::String, message)?;
        let inner = token
            .text
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or_default();
        let mut value = String::new();
        let mut escaped = false;
        for character in inner.chars() {
            if escaped {
                match character {
                    '"' | '\\' => value.push(character),
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    unknown => {
                        self.error(
                            token.span,
                            "MCL003",
                            format!("unsupported string escape \\\\{unknown}"),
                        );
                        value.push(unknown);
                    }
                }
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else {
                value.push(character);
            }
        }
        Some(StringLiteral {
            value,
            span: token.span,
        })
    }

    fn set_track_field(
        &mut self,
        slot: &mut Option<Name>,
        field_span: TextSpan,
        value: Name,
        field_name: &str,
    ) {
        self.set_name_field(slot, field_span, value, field_name);
    }

    fn set_name_field(
        &mut self,
        slot: &mut Option<Name>,
        field_span: TextSpan,
        value: Name,
        field_name: &str,
    ) {
        if slot.is_some() {
            self.error(
                field_span,
                "MCL102",
                format!("duplicate field {field_name:?}"),
            );
        } else {
            *slot = Some(value);
        }
    }

    fn set_literal_field(
        &mut self,
        slot: &mut Option<RationalLiteral>,
        field_span: TextSpan,
        value: RationalLiteral,
        field_name: &str,
    ) {
        if slot.is_some() {
            self.error(
                field_span,
                "MCL102",
                format!("duplicate field {field_name:?}"),
            );
        } else {
            *slot = Some(value);
        }
    }

    fn parse_u16_token(
        &mut self,
        token: &SyntaxToken,
        code: &'static str,
        message: &str,
    ) -> Option<u16> {
        match token.text.parse() {
            Ok(value) => Some(value),
            Err(_) => {
                self.error(token.span, code, message);
                None
            }
        }
    }

    fn parse_u32_token(
        &mut self,
        token: &SyntaxToken,
        code: &'static str,
        message: &str,
    ) -> Option<u32> {
        match token.text.parse() {
            Ok(value) => Some(value),
            Err(_) => {
                self.error(token.span, code, message);
                None
            }
        }
    }

    fn expect_name(&mut self, message: &str) -> Option<Name> {
        self.expect(SyntaxTokenKind::Identifier, message)
            .map(|token| Name {
                text: token.text,
                span: token.span,
            })
    }

    fn expect_keyword(&mut self, keyword: &str) -> Option<SyntaxToken> {
        if self.at_keyword(keyword) {
            Some(self.bump())
        } else {
            self.error_current("MCL100", format!("expected {keyword:?}"));
            None
        }
    }

    fn expect(&mut self, kind: SyntaxTokenKind, message: &str) -> Option<SyntaxToken> {
        if self.at(kind) {
            Some(self.bump())
        } else {
            self.error_current("MCL100", message);
            None
        }
    }

    fn at_keyword(&self, keyword: &str) -> bool {
        let token = self.current();
        token.kind == SyntaxTokenKind::Identifier && token.text == keyword
    }

    fn at(&self, kind: SyntaxTokenKind) -> bool {
        self.current().kind == kind
    }

    fn current(&self) -> &SyntaxToken {
        &self.tokens[self.significant_index()]
    }

    fn significant_index(&self) -> usize {
        let mut index = self.cursor.min(self.tokens.len().saturating_sub(1));
        while self.tokens[index].kind.is_trivia() {
            index += 1;
        }
        index
    }

    fn bump(&mut self) -> SyntaxToken {
        let index = self.significant_index();
        let token = self.tokens[index].clone();
        self.cursor = (index + 1).min(self.tokens.len());
        token
    }

    fn previous_significant_span(&self) -> Option<TextSpan> {
        self.tokens[..self.cursor.min(self.tokens.len())]
            .iter()
            .rev()
            .find(|token| !token.kind.is_trivia())
            .map(|token| token.span)
    }

    fn error_current(&mut self, code: &'static str, message: impl Into<String>) {
        self.error(self.current().span, code, message);
    }

    fn error(&mut self, span: TextSpan, code: &'static str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(
            self.path,
            self.source,
            span,
            code,
            message,
        ));
    }

    fn recover_top_level(&mut self) {
        while !self.at(SyntaxTokenKind::EndOfFile) {
            if self.at_keyword("const")
                || self.at_keyword("curve")
                || self.at_keyword("pattern")
                || self.at_keyword("audio")
                || self.at_keyword("tuning")
                || self.at_keyword("clock")
                || self.at_keyword("instrument")
                || self.at_keyword("bus")
                || self.at_keyword("send")
                || self.at_keyword("automation")
                || self.at_keyword("track")
                || self.at_keyword("arrangement")
            {
                break;
            }
            self.bump();
        }
    }

    fn recover_track_statement(&mut self) {
        while !self.at(SyntaxTokenKind::EndOfFile)
            && !self.at(SyntaxTokenKind::RightBrace)
            && !self.at_keyword("const")
            && !self.at_keyword("pattern")
            && !self.at_keyword("for")
            && !self.at_keyword("let")
            && !self.at_keyword("play")
            && !self.at_keyword("event")
        {
            self.bump();
        }
    }

    fn recover_arrangement_statement(&mut self) {
        while !self.at(SyntaxTokenKind::EndOfFile)
            && !self.at(SyntaxTokenKind::RightBrace)
            && !self.at_keyword("section")
            && !self.at_keyword("transition")
        {
            self.bump();
        }
    }

    fn recover_until(&mut self, kinds: &[SyntaxTokenKind]) {
        while !self.at(SyntaxTokenKind::EndOfFile) && !kinds.iter().any(|kind| self.at(*kind)) {
            self.bump();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::{Declaration, SyntaxTokenKind};

    const SCORE: &str = r#"// retained
tuning nineteen = edo(19, period: 2/1, reference: 440 Hz)
clock main = tempo(120 bpm) * meter(7/8)
clock five = main.rate(5/7).phase(1/3)
instrument pulse = builtin.sine()
track glass(clock: five, tuning: nineteen, instrument: pulse) -> master {
    let cell = seq(
        note(0, duration: 1/5),
        rest(duration: 1/5),
    )
    play cell.repeat(7).stretch(5/4)
}
"#;

    #[test]
    fn complete_v0_score_parses_and_round_trips() {
        let output = parse("score/main.mcore", SCORE);

        assert!(output.diagnostics.is_empty(), "{:#?}", output.diagnostics);
        assert_eq!(output.syntax.declarations().len(), 5);
        assert_eq!(output.syntax.reconstructed_source(), SCORE);
        assert_eq!(output.syntax.comments().count(), 1);
        assert!(output.syntax.tokens().iter().any(|token| {
            token.kind == SyntaxTokenKind::LineComment && token.text == "// retained"
        }));
        assert!(matches!(
            output.syntax.declarations().last(),
            Some(Declaration::Track(_))
        ));
    }

    #[test]
    fn syntax_error_has_exact_source_location() {
        let source = "clock main = tempo(120 bpm) * meter(7/)\n";
        let output = parse("broken.mcore", source);

        assert!(!output.diagnostics.is_empty());
        let diagnostic = &output.diagnostics[0];
        assert_eq!(diagnostic.range.path, "broken.mcore");
        assert_eq!(diagnostic.range.start.line, 1);
        assert!(diagnostic.range.start.column > 1);
    }
}
