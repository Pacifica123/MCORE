use mcore_domain::{InstrumentKind, ProjectId, ProjectMetadata};
use mcore_language::{compile, parse};
#[test]
fn graph_validation() {
    let source = "curve sweep = linear(0, 7 Hz, 1, 1760 Hz) instrument g = builtin.graph(pulse(curve(sweep), 1/10, 1, 16), pitch(), multiply(0, 1), resonator(2, 1320 Hz, 300 ms), mix(2, 3), gain(4, 1/2))";
    let parsed = parse("score.mcore", source);
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    for source in [
        "instrument g = builtin.graph(mix(0, 1), pitch())",
        "instrument g = builtin.graph(pitch(), gain(0, 2))",
        "instrument g = builtin.graph(pitch(), lowpass(1, 100 Hz))",
        "instrument g = builtin.graph(pitch(), resonator(0, 100 Hz, 0 ms))",
    ] {
        assert!(!parse("score.mcore", source).is_valid());
    }
}

#[test]
fn graph_survives_compilation() {
    let parsed = parse(
        "score.mcore",
        include_str!("../../../examples/language-dsp/score/main.mcore"),
    );
    assert!(parsed.is_valid(), "{:?}", parsed.diagnostics);
    let result = compile(
        &parsed.syntax,
        ProjectMetadata::new(ProjectId::parse("project:graph-test").unwrap(), "Graph", 42),
    );
    assert!(result.is_valid(), "{:?}", result.diagnostics);
    let doc = result.document.unwrap();
    let InstrumentKind::Graph(graph) = doc.instruments[0].kind() else {
        panic!("expected graph");
    };
    assert_eq!(graph.nodes().len(), 6);
    assert_eq!(doc.tracks[0].notes().len(), 3);
}
