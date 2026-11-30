use mcore_domain::{InstrumentKind, ProjectId, ProjectMetadata};
use mcore_language::{compile, parse};
#[test]
fn pulse_contract() {
    let s = "curve sweep = linear(0, 7 Hz, 1, 1760 Hz) instrument p = builtin.pulse(curve(sweep), 1/10, 1/2, 16) instrument h = builtin.heterodyne(42000 Hz, 42880 Hz, 1/10, 1/2, 8)";
    let p = parse("score.mcore", s);
    assert!(p.is_valid(), "{:?}", p.diagnostics);
    for s in [
        "instrument p = builtin.pulse(0 Hz, 1/10, 1, 16)",
        "instrument p = builtin.pulse(440 Hz, 0, 1, 16)",
        "instrument h = builtin.heterodyne(42000 Hz, 42000 Hz, 1/10, 1, 8)",
    ] {
        assert!(!parse("score.mcore", s).is_valid());
    }
}

#[test]
fn sweep_is_two_events_not_impulse_expansion() {
    let parsed = parse(
        "score.mcore",
        include_str!("../../../examples/language-pulse/score/main.mcore"),
    );
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let result = compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:pulse-test").unwrap(), "Pulse", 42),
    );
    assert!(result.is_valid(), "{:?}", result.diagnostics);
    let doc = result.document.unwrap();
    assert_eq!(doc.tracks.iter().map(|t| t.notes().len()).sum::<usize>(), 2);
    let InstrumentKind::Pulse(spec) = doc.instruments[0].kind() else {
        panic!("expected pulse");
    };
    assert_eq!(spec.rate().at(1.0), 1760.0);
}
