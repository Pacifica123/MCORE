use mcore_domain::{ProjectId, ProjectMetadata, Rational};
use mcore_language::{compile, parse};
#[test]
fn reusable_automation_curve() {
    let source = "curve fade = linear(0, -1, 1/2, 0, 1, 1) clock c = tempo(120 bpm) * meter(4/4) bus master = master(gain: 1) automation a(target: master.gain, clock: c, depth: 1/2) { use_curve(curve(fade), 8 beats) }";
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let compiled = compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:l4").unwrap(), "L4", 0),
    );
    assert!(compiled.is_valid(), "{:?}", compiled.diagnostics);
    let doc = compiled.document.unwrap();
    assert_eq!(
        doc.automation[0].points()[1].position_beats(),
        Rational::from_integer(4)
    );
}
#[test]
fn curve_contract_rejects_invalid_points() {
    for source in [
        "curve a = linear(0, 1, 0, 2)",
        "curve a = linear(0, 1 Hz, 1, 2 s)",
        "curve a = linear(1/2, 1, 1, 2)",
    ] {
        assert!(!parse("score.mcore", source).is_valid());
    }
}

#[test]
fn named_gesture_curve_survives_compilation() {
    let source = "curve bow = linear(0, 25, 1/2, 60, 1, 10) tuning t = edo(19, period: 2, reference: 440 Hz) clock c = tempo(120 bpm) * meter(4/4) instrument i = builtin.synth(physical_voice: 1) bus master = master(gain: 1) track p(clock: c, tuning: t, instrument: i) -> master { play note(0, duration: 2, bow_force: curve(bow)) }";
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let compiled = compile(
        &parsed.syntax,
        ProjectMetadata::new(
            ProjectId::parse("project:l4-gesture").unwrap(),
            "L4 gesture",
            42,
        ),
    );
    assert!(compiled.is_valid(), "{:?}", compiled.diagnostics);
    let doc = compiled.document.unwrap();
    assert_eq!(
        doc.tracks[0].notes()[0].performance().lanes[8].points[1].value,
        60
    );
}
