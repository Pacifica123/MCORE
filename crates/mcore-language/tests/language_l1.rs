use mcore_domain::{ProjectId, ProjectMetadata, Rational};
use mcore_language::{compile, parse};

const HEADER: &str = "tuning t = edo(19, period: 2, reference: 440 Hz)\nclock c = tempo(120 bpm) * meter(4/4)\ninstrument i = builtin.sine()\nbus master = master(gain: 1)\n";

fn score(body: &str) -> String {
    format!("{HEADER}track p(clock: c, tuning: t, instrument: i) -> master {{ {body} }}")
}

fn metadata() -> ProjectMetadata {
    ProjectMetadata::new(
        ProjectId::parse("project:language-test").unwrap(),
        "Language test",
        42,
    )
}

#[test]
fn exact_arithmetic_matches_literal_document() {
    let source = score(
        "const d = 1/64 beats const step = 2 + 3 * 4 play note(step % 19, duration: d * 2, velocity: (1 - 1/4), pan: - (1/2)).repeat(2 * 3)",
    );
    let a = parse("score.mcore", &source);
    assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
    assert_eq!(a.syntax.reconstructed_source(), source);
    let b = parse(
        "score.mcore",
        score("play note(14, duration: 1/32, velocity: 3/4, pan: -1/2).repeat(6)"),
    );
    let a = compile(&a.syntax, metadata()).document.unwrap();
    let b = compile(&b.syntax, metadata()).document.unwrap();
    assert_eq!(a, b);
    assert_eq!(
        a.tracks[0].notes()[0].duration().value(),
        Rational::new(1, 32).unwrap()
    );
}

#[test]
fn global_units_and_dimensions_are_exact() {
    let source = format!(
        "const f = 1 / (2 ms) const tempo-value = (2 beats) / (1 s) {}",
        score("play note(0, duration: 1)")
            .replace("440 Hz", "f")
            .replace("120 bpm", "tempo-value")
    );
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let expected = parse(
        "score.mcore",
        score("play note(0, duration: 1)").replace("440 Hz", "500 Hz"),
    );
    assert_eq!(
        compile(&parsed.syntax, metadata()).document.unwrap(),
        compile(&expected.syntax, metadata()).document.unwrap()
    );
}

#[test]
fn rejects_bad_arithmetic_and_scope() {
    for body in [
        "play note(0, duration: 1/0)",
        "play note(1/2, duration: 1)",
        "const x = (1 Hz) + (1 s) play note(0, duration: 1)",
        "play note(0, duration: 3 ms)",
        "const x = 1 const x = 2 play note(0, duration: x)",
        "play note(missing, duration: 1)",
        "play note(0, duration: 9223372036854775807 + 1)",
    ] {
        assert!(
            !parse("score.mcore", score(body)).is_valid(),
            "accepted {body}"
        );
    }
    let source = format!(
        "{} track q(clock: c, tuning: t, instrument: i) -> master {{ play note(x, duration: 1) }}",
        score("const x = 1 play note(x, duration: 1)")
    );
    assert!(!parse("score.mcore", source).is_valid());
}
