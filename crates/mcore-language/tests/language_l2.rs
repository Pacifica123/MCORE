use mcore_domain::{ProjectId, ProjectMetadata};
use mcore_language::{compile, parse};

const HEADER: &str = "tuning t = edo(19, period: 2, reference: 440 Hz)\nclock c = tempo(120 bpm) * meter(4/4)\ninstrument i = builtin.sine()\nbus master = master(gain: 1)\n";

fn score(prefix: &str, body: &str) -> String {
    format!("{HEADER}{prefix}\ntrack p(clock: c, tuning: t, instrument: i) -> master {{ {body} }}")
}

fn document(source: &str) -> mcore_domain::ProjectDocument {
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.syntax.reconstructed_source(), source);
    let metadata = ProjectMetadata::new(
        ProjectId::parse("project:language-test").unwrap(),
        "Language test",
        42,
    );
    let compiled = compile(&parsed.syntax, metadata);
    assert!(compiled.is_valid(), "{:?}", compiled.diagnostics);
    compiled.document.unwrap()
}

#[test]
fn thousand_iterations_equal_explicit_score() {
    let procedural = score(
        "const speed = 1/64 beats pattern cell(root, d) { seq(note(root, duration: d), note(root + 7, duration: d)) }",
        "for j in 0..1000 { play cell(j % 19, speed) }",
    );
    let mut explicit = String::new();
    for j in 0..1000 {
        explicit.push_str(&format!(
            "play note({}, duration: 1/64) play note({}, duration: 1/64)\n",
            j % 19,
            j % 19 + 7
        ));
    }
    let result = document(&procedural);
    assert_eq!(result.tracks[0].notes().len(), 2000);
    assert_eq!(result, document(&score("", &explicit)));
    assert_eq!(result, document(&procedural));
}

#[test]
fn nested_loops_and_local_patterns() {
    let source = score(
        "",
        "const d = 1/16 pattern cell(x) { note(x, duration: d) } let group = for j in 0..3 { for k in 0..2 { play cell(j + k) } } play group.repeat(2)",
    );
    let expected = score(
        "",
        "let group = seq(note(0, duration: 1/16), note(1, duration: 1/16), note(1, duration: 1/16), note(2, duration: 1/16), note(2, duration: 1/16), note(3, duration: 1/16)) play group.repeat(2)",
    );
    assert_eq!(document(&source), document(&expected));
}

#[test]
fn rejects_recursion_arity_ranges_and_expansion_exhaustion() {
    for (prefix, body) in [
        ("pattern recurse(x) { recurse(x) }", "play recurse(0)"),
        ("pattern cell(x) { note(x, duration: 1) }", "play cell()"),
        ("", "for j in 0..10001 { play note(j, duration: 1) }"),
        ("", "for j in 0..0 { play note(j, duration: 1) }"),
        (
            "",
            "for j in 0..10 { for k in 0..10000 { play rest(duration: 1) } }",
        ),
        (
            "",
            "for j in 0..2 { for j in 0..2 { play note(j, duration: 1) } }",
        ),
        (
            "",
            "for j in 0..2 { play note(j, duration: 1) } play note(j, duration: 1)",
        ),
    ] {
        assert!(
            !parse("score.mcore", score(prefix, body)).is_valid(),
            "accepted {body}"
        );
    }
}
