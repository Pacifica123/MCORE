//! Compact machine-readable language discovery. Limits are shared with compilation.

pub(crate) const MAX_GENERATOR_STATES: usize = 16;
pub(crate) const MAX_PATTERN_DEPTH: usize = 64;
pub(crate) const MAX_GENERATED_STEPS: usize = 100_000;
pub(crate) const MAX_REPEAT_COUNT: u32 = 10_000;
pub(crate) const MAX_EVENTS_PER_TRACK: usize = 100_000;
pub(crate) const MAX_AUTOMATION_POINTS: usize = 100_000;

pub(crate) const ENTRIES: &[(&str, &str)] = &[
    (
        "euclidean",
        r#"{"name":"euclidean","signature":"euclidean(HITS, STEPS, DEGREE, SLOT[, ROTATION])","returns":"pattern","contract":"0<=hits<=steps<=10000, steps>=1; positive beat slot; positive rotation delays hits; exact modular distribution, first hit at slot 0 when unrotated. Empty slots are rests.","example":"euclidean(5, 13, 7, 1/8 beats, 2)"}"#,
    ),
    (
        "walk",
        r#"{"name":"walk","signature":"walk(SEED, COUNT, ROOT, STEP, LOW, HIGH, SLOT)","returns":"pattern","contract":"Signed i64 seed and degrees; count 1..10000; step positive, low<=root<=high. Starts at root then seeded +/-step with clamping. Positive beat slot.","example":"walk(42, 32, 0, 3, -19, 19, 1/8 beats)"}"#,
    ),
    (
        "choose",
        r#"{"name":"choose","signature":"choose(SEED, COUNT, PATTERN, ...)","returns":"pattern","contract":"Independent uniform seeded selections with replacement, concatenated in draw order; 1..16 candidates, 1..10000 draws; all candidates validated; combined candidates and output each <=100000 events.","example":"choose(42, 8, note(0, duration: 1/4), rest(duration: 1/4))"}"#,
    ),
    (
        "markov",
        r#"{"name":"markov","signature":"markov(SEED, COUNT, START, state(PATTERN, W0, ...), ...)","returns":"pattern","contract":"1..16 states; start is zero-based; emits initial state then weighted transitions; one nonnegative u32 weight per state per row, positive row sum; count 1..10000. All states validated, combined states and output each <=100000 events.","example":"markov(42, 8, 0, state(note(0, duration: 1/4), 1, 3), state(note(7, duration: 1/4), 2, 0))"}"#,
    ),
    (
        "analyze",
        r#"{"name":"analyze","signature":"mcore analyze PROJECT [--json] [--assert] [--range As..Bs] [--tail-frames N]","returns":"native audio metrics JSON","contract":"Pre-quantization output; max rendered prefix 600s; peak/rms linear, duration_s, dc_offset, silence_fraction, stereo_correlation, spectral_centroid_hz (Hann FFT power weighted), low_fraction/mid_fraction/high_fraction, overload_samples, nonfinite_samples, started_notes, stolen_voices, feedback_clamps, plugin_failed_nodes. Engine counters cover rendered prefix; audio metrics selected range. Undefined metrics null.","example":"mcore analyze examples/language-motion --range 2s..6s --assert"}"#,
    ),
    (
        "assert",
        r#"{"name":"assert","signature":"assert METRIC OP NUMBER","returns":"boolean measurement constraint","contract":"One line per assertion in project assertions.mcore. Comparisons <= >= < > == !=; finite thresholds, <=64 assertions. Unavailable metric fails. Analyze --assert returns nonzero on failure; no arbitrary evaluation.","example":"assert overload_samples == 0"}"#,
    ),
    (
        "include",
        r#"{"name":"include","signature":"include \"modules/name.mcore\"","returns":"module declarations","contract":"Project loader header only, one import per line. Root-relative .mcore, no traversal or symlinks; depth 16, 64 files including entry, combined 8 MiB; dependencies first, once per canonical path; shared global namespace. Single-file editor rejects modular scores.","example":"include \"modules/motif.mcore\""}"#,
    ),
    (
        "use",
        r#"{"name":"use","signature":"use std.instruments | std.rhythm | std.spectral","returns":"standard module declarations","contract":"Header only; embedded versioned source; global std- prefix. std-glass, std-pulsar, std-cell(root,d), std-offbeat(root,d), std-sweep, std-sweep-pulse, std-difference.","example":"use std.rhythm"}"#,
    ),
    (
        "spatial.motion",
        r#"{"name":"spatial.motion","signature":"spatial.mcore: source NAME bus:ID azimuth=DEG elevation=DEG gain=G distance=M; motion NAME SECONDS AZIMUTH ELEVATION DISTANCE","returns":"spatial trajectory","contract":"Separate spatial.mcore sidecar. Source first, initial pose at zero. 1..1000 m, azimuth -180..180, elevation -90..90, 64 points including initial, strictly increasing seconds <=86400. Shortest azimuth arc; distance attenuation 1/m; hold last. No HRTF or propagation delay.","example":"motion lead 4 60 15 3"}"#,
    ),
    (
        "builtin.graph",
        r#"{"name":"builtin.graph","signature":"builtin.graph(NODE, ...)","returns":"instrument","contract":"1..8 mono nodes; inputs are zero-based earlier node indices; last node is output; no feedback. CTRL is scalar or curve(NAME). pitch() follows note pitch; sine(RATE) absolute 0.01..20000 Hz; pulse/heterodyne signatures as builtins; noise() seeded; gain(I,CTRL) 0..1; mix(A,B) averages; multiply(A,B); lowpass(I,CTRL)/highpass(I,CTRL) cutoff 1..20000 Hz; resonator(I,CTRL,DECAY_MS) frequency 1..20000 Hz, decay 1..5000 ms; saturate(I,CTRL) drive 0..8. Nonlinear nodes may alias; stateful filter history resets on seek.","example":"instrument g = builtin.graph(pulse(440 Hz, 1/8, 1, 16), resonator(0, 1320 Hz, 300 ms), mix(0, 1), gain(2, 1/2))"}"#,
    ),
    (
        "tempo",
        r#"{"name":"tempo","signature":"tempo(R bpm)","returns":"clock","contract":"Positive tempo in bpm.","example":"tempo(120 bpm)"}"#,
    ),
    (
        "meter",
        r#"{"name":"meter","signature":"meter(N/N)","returns":"clock","contract":"Positive integer numerator and denominator.","example":"meter(4/4)"}"#,
    ),
    (
        "edo",
        r#"{"name":"edo","signature":"edo(N, period: R, reference: R Hz)","returns":"tuning","contract":"Positive u16 divisions; period > 1; reference > 0.","example":"edo(19, period: 2, reference: 440 Hz)"}"#,
    ),
    (
        "pitch",
        r#"{"name":"pitch","signature":"pitch()","returns":"graph node","contract":"Follows note pitch.","example":"pitch()"}"#,
    ),
    (
        "noise",
        r#"{"name":"noise","signature":"noise()","returns":"graph node","contract":"Seeded noise.","example":"noise()"}"#,
    ),
    (
        "sine",
        r#"{"name":"sine","signature":"sine(RATE)","returns":"graph node","contract":"Rate 0.01..20000 Hz.","example":"sine(440 Hz)"}"#,
    ),
    (
        "pulse",
        r#"{"name":"pulse","signature":"pulse(RATE, DUTY, AMPLITUDE, HARMONICS)","returns":"graph node","contract":"See builtin.pulse.","example":"pulse(440 Hz, 1/8, 1, 16)"}"#,
    ),
    (
        "heterodyne",
        r#"{"name":"heterodyne","signature":"heterodyne(CARRIER_A, CARRIER_B, DUTY, AMPLITUDE, HARMONICS)","returns":"graph node","contract":"See builtin.heterodyne.","example":"heterodyne(42000 Hz, 42880 Hz, 1/10, 1/2, 8)"}"#,
    ),
    (
        "gain",
        r#"{"name":"gain","signature":"gain(INPUT, AMOUNT)","returns":"graph node","contract":"Earlier zero-based input; scalar or curve 0..1.","example":"gain(0, 1/2)"}"#,
    ),
    (
        "mix",
        r#"{"name":"mix","signature":"mix(A, B)","returns":"graph node","contract":"Earlier zero-based inputs; averages.","example":"mix(0, 1)"}"#,
    ),
    (
        "multiply",
        r#"{"name":"multiply","signature":"multiply(A, B)","returns":"graph node","contract":"Earlier zero-based inputs.","example":"multiply(0, 1)"}"#,
    ),
    (
        "lowpass",
        r#"{"name":"lowpass","signature":"lowpass(INPUT, CUTOFF)","returns":"graph node","contract":"Earlier input; cutoff 1..20000 Hz.","example":"lowpass(0, 800 Hz)"}"#,
    ),
    (
        "highpass",
        r#"{"name":"highpass","signature":"highpass(INPUT, CUTOFF)","returns":"graph node","contract":"Earlier input; cutoff 1..20000 Hz.","example":"highpass(0, 200 Hz)"}"#,
    ),
    (
        "resonator",
        r#"{"name":"resonator","signature":"resonator(INPUT, FREQ, DECAY)","returns":"graph node","contract":"Earlier input; frequency 1..20000 Hz; decay 1..5000 ms.","example":"resonator(0, 1320 Hz, 300 ms)"}"#,
    ),
    (
        "saturate",
        r#"{"name":"saturate","signature":"saturate(INPUT, DRIVE)","returns":"graph node","contract":"Earlier input; scalar or curve drive 0..8; may alias.","example":"saturate(0, 2)"}"#,
    ),
    (
        "builtin.pulse",
        r#"{"name":"builtin.pulse","signature":"builtin.pulse(RATE, DUTY, AMPLITUDE, HARMONICS)","returns":"instrument","contract":"Absolute rate 0.01..20000 Hz (scalar or curve); duty (0,1), amplitude 0..1 (scalar or curve), harmonics 1..32. AC-only band-limited periodic voice; one note gates it; pitch degree does not change rate.","example":"instrument p = builtin.pulse(curve(sweep), 1/10, 1/2, 16)"}"#,
    ),
    (
        "builtin.heterodyne",
        r#"{"name":"builtin.heterodyne","signature":"builtin.heterodyne(CARRIER_A, CARRIER_B, DUTY, AMPLITUDE, HARMONICS)","returns":"instrument","contract":"Carriers 20..96 kHz; nonzero difference <=20 kHz. Matched harmonic differences only; no ultrasonic output or literal carrier mixing.","example":"instrument h = builtin.heterodyne(42000 Hz, 42880 Hz, 1/10, 1/2, 8)"}"#,
    ),
    (
        "curve",
        r#"{"name":"curve","signature":"curve NAME = linear(POS, VALUE, POS, VALUE, ...)","returns":"control curve","contract":"2..8 exact normalized positions strictly increasing 0..1; consistent value dimension. Global, declaration before use. Reference via curve(NAME).","example":"curve sweep = linear(0, 7 Hz, 1, 1760 Hz)"}"#,
    ),
    (
        "use_curve",
        r#"{"name":"use_curve","signature":"automation ... { use_curve(curve(NAME), DURATION) }","returns":"automation points","contract":"Only body item; scalar values -1..1; duration positive beats. Named scalar curves also usable in existing note gesture fields (integer values, position grid 1/1000).","example":"use_curve(curve(fade), 8 beats)"}"#,
    ),
    (
        "par",
        r#"{"name":"par","signature":"par(PATTERN, ...)","returns":"pattern","contract":"Simultaneous start; duration=max child durations; bounded event expansion.","example":"par(note(0, duration: 1), note(7, duration: 2))"}"#,
    ),
    (
        "transpose",
        r#"{"name":"transpose","signature":"PATTERN.transpose(STEPS)","returns":"pattern","contract":"Signed integer steps in current tuning; overflow checked.","example":"cell.transpose(7)"}"#,
    ),
    (
        "invert",
        r#"{"name":"invert","signature":"PATTERN.invert(AXIS)","returns":"pattern","contract":"Reflect degrees around AXIS: 2*AXIS-degree.","example":"cell.invert(0)"}"#,
    ),
    (
        "reverse",
        r#"{"name":"reverse","signature":"PATTERN.reverse()","returns":"pattern","contract":"Reflect event intervals within full pattern duration; gestures unchanged.","example":"cell.reverse()"}"#,
    ),
    (
        "offset",
        r#"{"name":"offset","signature":"PATTERN.offset(BEATS)","returns":"pattern","contract":"Nonnegative leading rest; increases duration.","example":"cell.offset(1/3 beats)"}"#,
    ),
    (
        "velocity",
        r#"{"name":"velocity","signature":"PATTERN.velocity(FACTOR)","returns":"pattern","contract":"Multiply velocities by 0..1.","example":"cell.velocity(3/4)"}"#,
    ),
    (
        "pattern",
        r#"{"name":"pattern","signature":"pattern NAME(PARAM, ...) { PATTERN }","returns":"callable pattern","contract":"Scalar arguments by value; global or track-local. No recursion. Captures scalar constants at definition; body is instantiated on call.","example":"pattern cell(root, d) { note(root, duration: d) }"}"#,
    ),
    (
        "for",
        r#"{"name":"for","signature":"for INDEX in FIRST..LAST { play PATTERN ... }","returns":"sequential pattern","contract":"Half-open integer range; 1..10000 iterations; no shadowing; nested for allowed; finite expansion. Invariant or identical consecutive iterations share resolved bodies; logical work and event limits unchanged.","example":"for i in 0..1000 { play cell(i % 19, 1/64 beats) }"}"#,
    ),
    (
        "const",
        r#"{"name":"const","signature":"const NAME = SCALAR","returns":"binding","contract":"Immutable, declaration order, top-level or track-local; exact rationals.","example":"const speed = 1/64 beats"}"#,
    ),
    (
        "scalar",
        r#"{"name":"scalar","signature":"INTEGER | NAME | (SCALAR) | SCALAR +|-|*|/|% SCALAR [UNIT]","returns":"quantity","contract":"Exact arithmetic. + and - require equal dimensions; % requires scalar integers. Units Hz,s,ms,beats,bpm,cents,blocks; group each unit-bearing operand. Subtraction requires spaces around - for hyphenated identifiers.","example":"const frequency = 1 / (2 ms)"}"#,
    ),
    (
        "audio",
        r#"{"name":"audio","signature":"audio NAME = wav(PATH)","returns":"declaration","contract":"Project-relative WAV path.","example":"audio glass = wav(\"assets/glass.wav\")"}"#,
    ),
    (
        "tuning",
        r#"{"name":"tuning","signature":"tuning NAME = edo(N, period: R, reference: R Hz)","returns":"declaration","contract":"N: positive u16; period > 1; reference > 0.","example":"tuning t = edo(19, period: 2, reference: 440 Hz)"}"#,
    ),
    (
        "clock",
        r#"{"name":"clock","signature":"clock NAME = tempo(R bpm) * meter(N/N) | PARENT.rate(R)[.phase(R)]","returns":"declaration","contract":"Positive tempo/rate; beat-based timeline.","example":"clock c = tempo(120 bpm) * meter(4/4)"}"#,
    ),
    (
        "instrument",
        r#"{"name":"instrument","signature":"instrument NAME = builtin.KIND(...)","returns":"declaration","contract":"Kinds: sine, synth, physics, guitar, sampler, pulse, heterodyne, graph.","example":"instrument i = builtin.sine()"}"#,
    ),
    (
        "builtin.sine",
        r#"{"name":"builtin.sine","signature":"builtin.sine()","returns":"instrument","contract":"No parameters.","example":"instrument i = builtin.sine()"}"#,
    ),
    (
        "builtin.physics",
        r#"{"name":"builtin.physics","signature":"builtin.physics()","returns":"instrument","contract":"No parameters.","example":"instrument i = builtin.physics()"}"#,
    ),
    (
        "builtin.guitar",
        r#"{"name":"builtin.guitar","signature":"builtin.guitar()","returns":"instrument","contract":"No parameters.","example":"instrument i = builtin.guitar()"}"#,
    ),
    (
        "builtin.sampler",
        r#"{"name":"builtin.sampler","signature":"builtin.sampler(asset: NAME[, root_hz: N])","returns":"instrument","contract":"root_hz: positive u32; omit for unpitched playback.","example":"instrument i = builtin.sampler(asset: glass)"}"#,
    ),
    (
        "builtin.synth",
        r#"{"name":"builtin.synth","signature":"builtin.synth([FIELD: INTEGER, ...])","returns":"instrument","contract":"Integer field bounds below are parser-local; cross-field validation still applies. See instrument-cookbook.","example":"instrument i = builtin.synth(harmonics: 8, brightness: 60)","fields":[{"name":"string1_mhz","type":"integer","min":20000,"max":20000000,"default":0},{"name":"string2_mhz","type":"integer","min":20000,"max":20000000,"default":0},{"name":"string3_mhz","type":"integer","min":20000,"max":20000000,"default":0},{"name":"string4_mhz","type":"integer","min":20000,"max":20000000,"default":0},{"name":"acoustic_body","type":"integer","min":0,"max":1,"default":0},{"name":"body_dry","type":"integer","min":0,"max":100},{"name":"body_coupling","type":"integer","min":0,"max":100},{"name":"harmonics","type":"integer","min":1,"max":32,"default":8},{"name":"body_hz","type":"integer","min":0,"max":20000,"default":0},{"name":"brightness","type":"integer","min":0,"max":100,"default":60},{"name":"attack_ms","type":"integer","min":0,"max":60000,"default":8},{"name":"release_ms","type":"integer","min":0,"max":60000,"default":20},{"name":"decay_ms","type":"integer","min":0,"max":60000,"default":0},{"name":"vibrato_cents","type":"integer","min":0,"max":100,"default":0},{"name":"stiffness","type":"integer","min":0,"max":100,"default":0},{"name":"pick","type":"integer","min":0,"max":100,"default":0},{"name":"human_attack_pct","type":"integer","min":0,"max":100,"default":0},{"name":"human_pitch_cents","type":"integer","min":0,"max":100,"default":0},{"name":"human_velocity_pct","type":"integer","min":0,"max":100,"default":0},{"name":"phase_spread","type":"integer","min":0,"max":100,"default":0},{"name":"human_seed","type":"integer","min":0,"max":4294967295,"default":0},{"name":"physical_voice","type":"integer","min":0,"max":1,"default":0},{"name":"control_ms","type":"integer","min":1,"max":200,"default":12},{"name":"body_drive","type":"integer","min":0,"max":100,"default":70},{"name":"legato","type":"integer","min":0,"max":1,"default":0},{"name":"glide_ms","type":"integer","min":0,"max":2000,"default":0},{"name":"harmonic_mix","type":"integer","min":0,"max":100,"default":100},{"name":"noise_mix","type":"integer","min":0,"max":100,"default":0},{"name":"noise_color","type":"integer","min":0,"max":100,"default":50},{"name":"transient_mix","type":"integer","min":0,"max":100,"default":0},{"name":"transient_ms","type":"integer","min":1,"max":1000,"default":12},{"name":"resonance_mix","type":"integer","min":0,"max":100,"default":0},{"name":"resonator1_hz","type":"integer","min":0,"max":20000,"default":0},{"name":"resonator2_hz","type":"integer","min":0,"max":20000,"default":0},{"name":"resonator_decay_ms","type":"integer","min":1,"max":5000,"default":100},{"name":"brightness_end","type":"integer","min":0,"max":100,"default":null},{"name":"body_end","type":"integer","min":0,"max":100,"default":100},{"name":"excitation_start","type":"integer","min":0,"max":100,"default":100},{"name":"excitation_end","type":"integer","min":0,"max":100,"default":100},{"name":"vibrato_start_cents","type":"integer","min":0,"max":100,"default":null},{"name":"vibrato_rate_mhz","type":"integer","min":100,"max":20000,"default":5400},{"name":"pitch_start_cents","type":"integer","min":-1200,"max":1200,"default":0},{"name":"pitch_end_cents","type":"integer","min":-1200,"max":1200,"default":0},{"name":"mode1..mode32","type":"tuple","fields":["frequency_hz:20..20000","t60_ms:1..5000","signed_gain:-1000..1000"]},{"name":"partial1..partial32","type":"tuple","fields":["start:-1000..1000","end:-1000..1000","phase_mrad:-6284..6284"]}]}"#,
    ),
    (
        "bus",
        r#"{"name":"bus","signature":"bus NAME = KIND([output: NAME, gain: R, pan: R, ...])","returns":"declaration","contract":"master/channel/group/aux; gain 0..1, pan -1..1; non-master output required.","example":"bus master = master(gain: 3/4)"}"#,
    ),
    (
        "send",
        r#"{"name":"send","signature":"send NAME = SOURCE -> DEST(gain: R[, delay: N block | R beats on CLOCK])","returns":"declaration","contract":"Gain 0..1; feedback needs delay.","example":"send echo = dry -> wet(gain: 1/4, delay: 1 block)"}"#,
    ),
    (
        "automation",
        r#"{"name":"automation","signature":"automation NAME(target: BUS.gain|pan, clock: CLOCK, depth: R) { point(R,R) ... }","returns":"declaration","contract":"Positions in beats; normalized values -1..1.","example":"automation a(target: master.gain, clock: c, depth: 1/10) { point(0, 0) point(4, 1) }"}"#,
    ),
    (
        "track",
        r#"{"name":"track","signature":"track NAME(clock: NAME, tuning: NAME, instrument: NAME) -> BUS { STATEMENT* }","returns":"declaration","contract":"Sequential play cursor; independent track clocks.","example":"track p(clock: c, tuning: t, instrument: i) -> master { play note(0, duration: 1) }"}"#,
    ),
    (
        "let",
        r#"{"name":"let","signature":"let NAME = PATTERN","returns":"statement","contract":"Track-local, previous bindings only.","example":"let cell = seq(note(0, duration: 1/4), rest(duration: 1/4))"}"#,
    ),
    (
        "play",
        r#"{"name":"play","signature":"play PATTERN","returns":"statement","contract":"Append to sequential cursor.","example":"play cell.repeat(4)"}"#,
    ),
    (
        "note",
        r#"{"name":"note","signature":"note(DEGREE, duration: R[, velocity: R, pan: R, ...])","returns":"pattern","contract":"Degree: i64; duration > 0 beats; velocity 0..1 default 1; pan -1..1 default 0.","example":"note(7, duration: 1/8, velocity: 3/4)"}"#,
    ),
    (
        "rest",
        r#"{"name":"rest","signature":"rest(duration: R)","returns":"pattern","contract":"Positive duration in beats; no note.","example":"rest(duration: 1/4)"}"#,
    ),
    (
        "seq",
        r#"{"name":"seq","signature":"seq(PATTERN, ...)","returns":"pattern","contract":"Sequential composition.","example":"seq(note(0, duration: 1), rest(duration: 1))"}"#,
    ),
    (
        "repeat",
        r#"{"name":"repeat","signature":"PATTERN.repeat(N)","returns":"pattern","contract":"Positive integer; materializes finite events; see shared limits.","example":"cell.repeat(1000)"}"#,
    ),
    (
        "stretch",
        r#"{"name":"stretch","signature":"PATTERN.stretch(R)","returns":"pattern","contract":"Positive rational time multiplier.","example":"cell.stretch(3/2)"}"#,
    ),
    (
        "event",
        r#"{"name":"event","signature":"event NAME at R from STRING = note(...)","returns":"statement","contract":"Explicit materialized event with provenance; positions in beats.","example":"event e at 0 from \"event:p.00000\" = note(0, duration: 1)"}"#,
    ),
    (
        "arrangement",
        r#"{"name":"arrangement","signature":"arrangement NAME(clock: NAME, start: NAME, ...) { ... }","returns":"declaration","contract":"One finite arrangement graph; see nonlinear-arrangement-graph.","example":"See docs/nonlinear-arrangement-graph.md"}"#,
    ),
];

/// Discover the language or one named construct as JSON (schema version 1).
pub fn describe_language(topic: Option<&str>) -> Option<String> {
    let entries = match topic {
        Some(name) => vec![ENTRIES.iter().find(|entry| entry.0 == name)?.1],
        None => ENTRIES.iter().map(|entry| entry.1).collect(),
    };
    Some(format!(
        r#"{{"schema_version":1,"language":"mcore-v0","limits":{{"repeat":{MAX_REPEAT_COUNT},"events_per_track":{MAX_EVENTS_PER_TRACK},"automation_points":{MAX_AUTOMATION_POINTS},"pattern_depth":{MAX_PATTERN_DEPTH},"generated_steps":{MAX_GENERATED_STEPS}}},"constructs":[{}]}}"#,
        entries.join(",")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_has_known_topics_and_shared_limits() {
        let all = describe_language(None).unwrap();
        assert!(all.contains("\"repeat\":10000"));
        assert!(
            describe_language(Some("note"))
                .unwrap()
                .contains("duration")
        );
        assert!(describe_language(Some("missing")).is_none());
    }
}
