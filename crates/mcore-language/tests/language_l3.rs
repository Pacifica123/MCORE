use mcore_domain::{Pitch, ProjectId, ProjectMetadata, Rational};
use mcore_language::{compile, parse};
fn score(body: &str) -> mcore_language::CompilationOutput {
    let source = format!(
        "tuning t = edo(19, period: 2, reference: 440 Hz) clock c = tempo(120 bpm) * meter(4/4) instrument i = builtin.sine() bus master = master(gain: 1) track p(clock: c, tuning: t, instrument: i) -> master {{ {body} }}"
    );
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:l3").unwrap(), "L3", 0),
    )
}
#[test]
fn parallel_and_transforms() {
    let result = score(
        "let a = par(note(2, duration: 1), note(7, duration: 2).offset(1)) play a.reverse().invert(3).transpose(1).velocity(1/2) play note(0, duration: 1)",
    );
    assert!(result.is_valid(), "{:?}", result.diagnostics);
    let document = result.document.unwrap();
    let notes = document.tracks[0].notes();
    assert_eq!(notes.len(), 3);
    assert!(matches!(notes[0].pitch(), Pitch::Degree { degree: 0, .. }));
    assert!(matches!(notes[1].pitch(), Pitch::Degree { degree: 5, .. }));
    assert_eq!(notes[0].velocity().get(), Rational::new(1, 2).unwrap());
    assert_eq!(notes[0].start().value(), Rational::ZERO);
    assert_eq!(notes[1].start().value(), Rational::from_integer(2));
    assert_eq!(notes[2].start().value(), Rational::from_integer(3));
}
#[test]
fn rejects_invalid_transforms() {
    for body in [
        "play note(0, duration: 1).offset(-1)",
        "play note(0, duration: 1).velocity(2)",
        "play note(9223372036854775807, duration: 1).transpose(1)",
    ] {
        assert!(!score(body).is_valid());
    }
}
