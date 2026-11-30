use crate::TextSpan;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxTokenKind {
    Identifier,
    Integer,
    String,
    Whitespace,
    Newline,
    LineComment,
    LeftParenthesis,
    RightParenthesis,
    LeftBrace,
    RightBrace,
    Comma,
    Colon,
    Equals,
    Slash,
    Star,
    Arrow,
    Dot,
    Minus,
    Plus,
    Percent,
    Unknown,
    EndOfFile,
}

impl SyntaxTokenKind {
    pub const fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Newline | Self::LineComment)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyntaxToken {
    pub kind: SyntaxTokenKind,
    pub text: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Name {
    pub text: String,
    pub span: TextSpan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RationalLiteral {
    pub numerator: i64,
    pub denominator: u64,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StringLiteral {
    pub value: String,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioAssetDeclaration {
    pub name: Name,
    pub relative_path: StringLiteral,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TuningDeclaration {
    pub name: Name,
    pub divisions: u16,
    pub period: RationalLiteral,
    pub reference_hz: RationalLiteral,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClockDefinition {
    Root {
        tempo_bpm: RationalLiteral,
        beats_per_bar: u16,
        beat_unit: u16,
    },
    Derived {
        parent: Name,
        rate: RationalLiteral,
        phase: Option<RationalLiteral>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClockDeclaration {
    pub name: Name,
    pub definition: ClockDefinition,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstrumentKindSyntax {
    Graph(mcore_domain::GraphSpec),
    Pulse(mcore_domain::PulseSpec),
    BuiltinSine,
    BuiltinPhysics,
    BuiltinGuitar,
    Synth(mcore_domain::Timbre),
    BuiltinSampler {
        asset: Name,
        root_hz: Option<std::num::NonZeroU32>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstrumentDeclaration {
    pub name: Name,
    pub kind: InstrumentKindSyntax,
    pub span: TextSpan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BusKindSyntax {
    Master,
    Channel,
    Group,
    Aux,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BusDeclaration {
    pub name: Name,
    pub kind: BusKindSyntax,
    pub output: Option<Name>,
    pub gain: Option<RationalLiteral>,
    pub pan: Option<RationalLiteral>,
    pub reverb: mcore_domain::Reverb,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SendDeclaration {
    pub name: Name,
    pub source: Name,
    pub destination: Name,
    pub gain: Option<RationalLiteral>,
    pub delay_blocks: u32,
    pub musical_delay: Option<(Name, RationalLiteral)>,
    pub span: TextSpan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParameterKindSyntax {
    Gain,
    Pan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParameterTargetSyntax {
    pub bus: Name,
    pub kind: ParameterKindSyntax,
    pub span: TextSpan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomationPointSyntax {
    pub position: RationalLiteral,
    pub value: RationalLiteral,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutomationDeclaration {
    pub name: Name,
    pub target: Option<ParameterTargetSyntax>,
    pub clock: Option<Name>,
    pub depth: Option<RationalLiteral>,
    pub points: Vec<AutomationPointSyntax>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Expression {
    Note {
        degree: i64,
        degree_span: TextSpan,
        duration: RationalLiteral,
        velocity: Option<RationalLiteral>,
        pan: Option<RationalLiteral>,
        performance: mcore_domain::PerformanceGesture,
        span: TextSpan,
    },
    Rest {
        duration: RationalLiteral,
        span: TextSpan,
    },
    Sequence {
        items: Vec<Expression>,
        span: TextSpan,
    },
    Parallel {
        items: Vec<Expression>,
        span: TextSpan,
    },
    Loop {
        runs: Vec<LoopRun>,
        span: TextSpan,
    },
    Generated {
        generator: Box<Generator>,
        span: TextSpan,
    },
    Reference(Name),
    Transformed {
        source: Box<Expression>,
        transforms: Vec<Transform>,
        span: TextSpan,
    },
    Invalid {
        span: TextSpan,
    },
}

impl Expression {
    pub const fn span(&self) -> TextSpan {
        match self {
            Self::Note { span, .. }
            | Self::Rest { span, .. }
            | Self::Sequence { span, .. }
            | Self::Parallel { span, .. }
            | Self::Loop { span, .. }
            | Self::Generated { span, .. }
            | Self::Transformed { span, .. }
            | Self::Invalid { span } => *span,
            Self::Reference(name) => name.span,
        }
    }
}

/// Consecutive iterations of a loop with identical resolved expressions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoopRun {
    pub items: Vec<Expression>,
    pub count: u32,
}

/// Finite, deterministic generative pattern descriptions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Generator {
    Euclidean {
        hits: u32,
        steps: u32,
        degree: i64,
        duration: RationalLiteral,
        rotation: i64,
    },
    Walk {
        seed: i64,
        count: u32,
        root: i64,
        step: i64,
        low: i64,
        high: i64,
        duration: RationalLiteral,
    },
    Choice {
        seed: i64,
        count: u32,
        start: usize,
        states: Vec<Expression>,
        weights: Option<Vec<Vec<u32>>>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Transform {
    Transpose {
        steps: i64,
        span: TextSpan,
    },
    Invert {
        axis: i64,
        span: TextSpan,
    },
    Reverse {
        span: TextSpan,
    },
    Offset {
        amount: RationalLiteral,
        span: TextSpan,
    },
    Velocity {
        factor: RationalLiteral,
        span: TextSpan,
    },
    Repeat {
        count: u32,
        span: TextSpan,
    },
    Stretch {
        factor: RationalLiteral,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrackStatement {
    Let {
        name: Name,
        expression: Expression,
        span: TextSpan,
    },
    Play {
        expression: Expression,
        span: TextSpan,
    },
    Event {
        name: Name,
        position: RationalLiteral,
        source_event: StringLiteral,
        expression: Expression,
        span: TextSpan,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackDeclaration {
    pub name: Name,
    pub clock: Option<Name>,
    pub tuning: Option<Name>,
    pub instrument: Option<Name>,
    pub output: Name,
    pub statements: Vec<TrackStatement>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementSectionSyntax {
    pub name: Name,
    pub duration: Option<RationalLiteral>,
    pub tracks: Vec<Name>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ArrangementTransitionKindSyntax {
    Always,
    Route(Name),
    Repeat { times: u32, span: TextSpan },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementTransitionSyntax {
    pub source: Name,
    pub destination: Name,
    pub kind: ArrangementTransitionKindSyntax,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArrangementDeclaration {
    pub name: Name,
    pub clock: Option<Name>,
    pub start: Option<Name>,
    pub default_route: Option<Name>,
    pub sections: Vec<ArrangementSectionSyntax>,
    pub transitions: Vec<ArrangementTransitionSyntax>,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Declaration {
    AudioAsset(AudioAssetDeclaration),
    Tuning(TuningDeclaration),
    Clock(ClockDeclaration),
    Instrument(InstrumentDeclaration),
    Bus(BusDeclaration),
    Send(SendDeclaration),
    Automation(AutomationDeclaration),
    Track(TrackDeclaration),
    Arrangement(ArrangementDeclaration),
}

impl Declaration {
    pub const fn span(&self) -> TextSpan {
        match self {
            Self::AudioAsset(declaration) => declaration.span,
            Self::Tuning(declaration) => declaration.span,
            Self::Clock(declaration) => declaration.span,
            Self::Instrument(declaration) => declaration.span,
            Self::Bus(declaration) => declaration.span,
            Self::Send(declaration) => declaration.span,
            Self::Automation(declaration) => declaration.span,
            Self::Track(declaration) => declaration.span,
            Self::Arrangement(declaration) => declaration.span,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyntaxTree {
    path: String,
    source: String,
    tokens: Vec<SyntaxToken>,
    declarations: Vec<Declaration>,
}

impl SyntaxTree {
    pub(crate) fn new(
        path: String,
        source: String,
        tokens: Vec<SyntaxToken>,
        declarations: Vec<Declaration>,
    ) -> Self {
        Self {
            path,
            source,
            tokens,
            declarations,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn tokens(&self) -> &[SyntaxToken] {
        &self.tokens
    }

    pub fn declarations(&self) -> &[Declaration] {
        &self.declarations
    }

    pub fn reconstructed_source(&self) -> String {
        self.tokens
            .iter()
            .filter(|token| token.kind != SyntaxTokenKind::EndOfFile)
            .map(|token| token.text.as_str())
            .collect()
    }

    pub fn comments(&self) -> impl Iterator<Item = &SyntaxToken> {
        self.tokens
            .iter()
            .filter(|token| token.kind == SyntaxTokenKind::LineComment)
    }
}
