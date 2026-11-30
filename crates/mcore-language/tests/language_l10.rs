use mcore_domain::{Pitch, ProjectDocument, ProjectId, ProjectMetadata, Rational};
use mcore_language::{compile, parse};
const HEADER: &str = "tuning t = edo(19, period: 2, reference: 440 Hz) clock c = tempo(120 bpm) * meter(4/4) instrument i = builtin.sine() bus master = master(gain: 1)";
fn source(body: &str) -> String {
    format!("{HEADER} track p(clock: c, tuning: t, instrument: i) -> master {{ {body} }}")
}
fn document(body: &str) -> ProjectDocument {
    let parsed = parse("score.mcore", source(body));
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let compiled = compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:l10").unwrap(), "L10", 0),
    );
    assert!(compiled.is_valid(), "{:?}", compiled.diagnostics);
    compiled.document.unwrap()
}
fn rejected(body: &str) -> bool {
    let parsed = parse("score.mcore", source(body));
    !parsed.is_valid()
        || !compile(
            &parsed.syntax,
            ProjectMetadata::new(ProjectId::parse("project:l10").unwrap(), "L10", 0),
        )
        .is_valid()
}
fn degrees(doc: &ProjectDocument) -> Vec<i64> {
    doc.tracks[0]
        .notes()
        .iter()
        .map(|n| match n.pitch() {
            Pitch::Degree { degree, .. } => *degree,
            _ => panic!("expected degree"),
        })
        .collect()
}
#[test]
fn euclidean_slots_rotation_and_silence() {
    let a = document("play euclidean(3, 8, 7, 1/4 beats) play note(9, duration: 1)");
    assert_eq!(
        a,
        document(
            "play note(7, duration: 1/4) play rest(duration: 1/2) play note(7, duration: 1/4) play rest(duration: 1/2) play note(7, duration: 1/4) play rest(duration: 1/4) play note(9, duration: 1)"
        )
    );
    let b = document("play euclidean(3, 8, 7, 1/4, 2) play note(9, duration: 1)");
    let starts: Vec<_> = b.tracks[0]
        .notes()
        .iter()
        .map(|n| n.start().value())
        .collect();
    assert_eq!(
        starts,
        [
            Rational::ZERO,
            Rational::new(1, 2).unwrap(),
            Rational::new(5, 4).unwrap(),
            Rational::from_integer(2)
        ]
    );
    assert_eq!(
        document("play euclidean(0, 8, 7, 1/4) play note(9, duration: 1)"),
        document("play rest(duration: 2) play note(9, duration: 1)")
    );
}
#[test]
fn seeded_generators_and_markov_transitions() {
    let choice = "play choose(42, 32, note(0, duration: 1/4), note(7, duration: 1/4))";
    let a = document(choice);
    assert_eq!(a, document(choice));
    assert_ne!(a, document(&choice.replace("42,", "43,")));
    assert_eq!(a.tracks[0].notes().len(), 32);
    let alternating = document(
        "play markov(42, 6, 0, state(note(0, duration: 1/4), 0, 1), state(note(7, duration: 1/4), 1, 0))",
    );
    assert_eq!(degrees(&alternating), [0, 7, 0, 7, 0, 7]);
    let weighted = document(
        "play markov(42, 6, 1, state(note(0, duration: 1/4), 1, 3), state(note(7, duration: 1/4), 2, 0))",
    );
    assert_eq!(
        weighted,
        document(
            "play markov(42, 6, 1, state(note(0, duration: 1/4), 1, 3), state(note(7, duration: 1/4), 2, 0))"
        )
    );
    let walk = document("play walk(42, 100, 0, 3, -7, 7, 1/16)");
    let d = degrees(&walk);
    assert_eq!(d.len(), 100);
    assert_eq!(d[0], 0);
    assert!(d.iter().all(|x| (-7..=7).contains(x)));
    assert!(d.windows(2).all(|p| (p[1] - p[0]).abs() <= 3));
}
#[test]
fn generators_compose_with_patterns_and_keep_resource_limits() {
    assert_eq!(
        document("pattern walk(x) { note(x, duration: 1) } play walk(3)"),
        document("play note(3, duration: 1)")
    );
    let a = document(
        "pattern hit(x) { euclidean(2, 4, x, 1/4) } for j in 0..4 { play hit(j).transpose(7) }",
    );
    assert_eq!(degrees(&a), [7, 7, 8, 8, 9, 9, 10, 10]);
    for body in [
        "play euclidean(9, 8, 0, 1)",
        "play euclidean(1, 0, 0, 1)",
        "play euclidean(1, 8, 0, 0)",
        "play walk(1, 4, 9, 2, 0, 8, 1)",
        "play walk(1, 4, 0, 0, 0, 8, 1)",
        "play choose(1, 0, note(0, duration: 1))",
        "play choose(1, 4, note(0, duration: 0))",
        "play markov(1, 4, 1, state(note(0, duration: 1), 1))",
        "play markov(1, 4, 0, state(note(0, duration: 1), 0))",
        "play markov(1, 4, 0, state(note(0, duration: 1), 1, 1))",
        "play choose(1, 10000, note(0, duration: 1).repeat(11))",
        "for j in 0..11 { play euclidean(0, 10000, 0, 1) }",
    ] {
        assert!(rejected(body), "accepted {body}");
    }
}
