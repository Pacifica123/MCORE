//! Parser and document compiler for MCORE's deliberately small v0 language.
//!
//! Parsing and compilation belong outside the audio thread. The parser keeps
//! every source token, including whitespace and comments, so future graphical
//! editors can make local changes without rewriting a human-authored file.

#![forbid(unsafe_code)]

mod compile;
mod contract;
pub use contract::describe_language;
mod diagnostic;
pub mod ide;
mod lexer;
mod parser;
mod scalar;
mod syntax;

pub use compile::{CompilationOutput, compile};
pub use diagnostic::{Diagnostic, DiagnosticSeverity, SourcePosition, SourceRange, TextSpan};
pub use parser::{ParseOutput, parse};
pub use syntax::{
    ArrangementDeclaration, ArrangementSectionSyntax, ArrangementTransitionKindSyntax,
    ArrangementTransitionSyntax, AudioAssetDeclaration, AutomationDeclaration,
    AutomationPointSyntax, BusDeclaration, BusKindSyntax, ClockDeclaration, ClockDefinition,
    Declaration, Expression, Generator, InstrumentDeclaration, InstrumentKindSyntax, LoopRun, Name,
    ParameterKindSyntax, ParameterTargetSyntax, RationalLiteral, SendDeclaration, StringLiteral,
    SyntaxToken, SyntaxTokenKind, SyntaxTree, TrackDeclaration, TrackStatement, Transform,
    TuningDeclaration,
};
