use mcore_domain::{ProjectDocument, ProjectId, ProjectMetadata};
use mcore_language::{Declaration, Expression, TrackStatement, compile, parse};
const HEADER: &str = "tuning t = edo(19, period: 2, reference: 440 Hz) clock c = tempo(120 bpm) * meter(4/4) instrument i = builtin.sine() bus master = master(gain: 1)";
fn source(body: &str) -> String {
    format!("{HEADER} track p(clock: c, tuning: t, instrument: i) -> master {{ {body} }}")
}
fn parsed(body: &str) -> mcore_language::ParseOutput {
    let src = source(body);
    let result = parse("score.mcore", &src);
    assert!(result.is_valid(), "{:?}", result.diagnostics);
    assert_eq!(result.syntax.reconstructed_source(), src);
    result
}
fn compile_result(parsed: &mcore_language::ParseOutput) -> mcore_language::CompilationOutput {
    compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:l11").unwrap(), "L11", 0),
    )
}
fn document(body: &str) -> ProjectDocument {
    let result = compile_result(&parsed(body));
    assert!(result.is_valid(), "{:?}", result.diagnostics);
    result.document.unwrap()
}
fn loop_runs(parsed: &mcore_language::ParseOutput) -> &[mcore_language::LoopRun] {
    let track = parsed
        .syntax
        .declarations()
        .iter()
        .find_map(|d| match d {
            Declaration::Track(t) => Some(t),
            _ => None,
        })
        .unwrap();
    let TrackStatement::Play {
        expression: Expression::Loop { runs, .. },
        ..
    } = &track.statements[0]
    else {
        panic!("expected compact loop")
    };
    runs
}
#[test]
fn invariant_loop_stores_one_body_and_matches_explicit_events() {
    let p = parsed("for j in 0..1000 { play note(7, duration: 1/64) play rest(duration: 1/64) }");
    let runs = loop_runs(&p);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].count, 1000);
    assert_eq!(runs[0].items.len(), 2);
    let explicit = "play note(7, duration: 1/64) play rest(duration: 1/64) ".repeat(1000);
    assert_eq!(compile_result(&p).document.unwrap(), document(&explicit));
}
#[test]
fn index_dependent_runs_and_nested_loops_preserve_order_and_seed() {
    let p = parsed(
        "for i in 0..6 { play note(i % 1, duration: 1/8) play note(i % 1 + 7, duration: 1/16) }",
    );
    let runs = loop_runs(&p);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].count, 6);
    let p = parsed("for i in 0..6 { play note(i, duration: 1/8) }");
    assert_eq!(loop_runs(&p).len(), 6);
    assert_eq!(
        compile_result(&p).document.unwrap(),
        document(
            "play note(0, duration: 1/8) play note(1, duration: 1/8) play note(2, duration: 1/8) play note(3, duration: 1/8) play note(4, duration: 1/8) play note(5, duration: 1/8)"
        )
    );
    let body = "play choose(42, 5, note(0, duration: 1/8), note(7, duration: 1/16)) play par(note(0, duration: 1/8), note(2, duration: 1/4)) ";
    let nested =
        format!("for j in 0..4 {{ for k in 0..3 {{ {body} }} }} play note(19, duration: 1)");
    assert_eq!(
        document(&nested),
        document(&format!("{} play note(19, duration: 1)", body.repeat(12)))
    );
    let parameterized = "pattern cell(x) { note(x, duration: 1/4) } for j in 0..4 { play cell(j) }";
    assert_eq!(
        document(parameterized),
        document(
            "play note(0, duration: 1/4) play note(1, duration: 1/4) play note(2, duration: 1/4) play note(3, duration: 1/4)"
        )
    );
}
#[test]
fn logical_limits_and_invalid_body_are_not_bypassed() {
    for body in [
        "for j in 0..10001 { play rest(duration: 1) }",
        "for j in 0..10 { for k in 0..10000 { play rest(duration: 1) } }",
        "for j in 0..11 { play euclidean(0, 10000, 0, 1) }",
    ] {
        assert!(
            !parse("score.mcore", source(body)).is_valid(),
            "accepted {body}"
        );
    }
    for body in [
        "for j in 0..2 { play note(0, duration: 0) }",
        "for j in 0..2 { play note(0, duration: 1).repeat(10000).repeat(6) }",
    ] {
        assert!(!compile_result(&parsed(body)).is_valid(), "accepted {body}");
    }
}
#[test]
fn repeat_reuses_storage_without_changing_events() {
    assert_eq!(
        document(
            "let a = par(note(0, duration: 1/3), note(7, duration: 1/5).offset(1/7)) play a.repeat(12) play a"
        ),
        document(&format!(
            "let a = par(note(0, duration: 1/3), note(7, duration: 1/5).offset(1/7)) {}",
            "play a ".repeat(13)
        ))
    );
    assert_eq!(
        document("play rest(duration: 1/3).repeat(100) play note(7, duration: 1)"),
        document("play rest(duration: 100/3) play note(7, duration: 1)")
    );
}
