# L0 — machine-readable discovery

`mcore describe [TOPIC] [--json]` emits JSON schema version 1. With no topic it lists supported core constructs; a topic selects one. Unknown topics fail. `mcore check PROJECT --json` emits one JSON object on stdout and returns a nonzero exit code on rejection. Diagnostics have stable codes, message, severity and path with zero-based byte offsets and one-based line/column positions. Existing human-facing check is unchanged.

`describe` is a compact index, not a full grammar. `builtin.synth` includes parser-local field bounds and available defaults; cross-field constraints remain enforced by the compiler/domain. See language-v0.md, instrument-cookbook.md and nonlinear-arrangement-graph.md for detail. Compiler resource limits come from the same Rust constants as discovery.

# L1 — exact scalar expressions

`const name = expression` defines an immutable scalar or quantity before use, globally or in a track. Track constants cannot shadow globals and do not leak into other tracks. Scalar and pattern bindings are separate namespaces. `+ - * / %` use exact rational arithmetic with conventional precedence; `%` is signed integer remainder. Hyphen remains legal in identifiers: write `a - b` with spaces. Unary minus also works on scalar variables and grouped expressions.

Units: `Hz`, `s`, `ms`, `beat(s)`, `bpm`, `cent(s)`, `block(s)`. A suffix applies to the complete arithmetic expression at that parenthesis level, e.g. `1/64 beats` or `(440 Hz) + (20 Hz)`. `1 / (2 ms)` has dimension frequency. Addition/subtraction require equal dimensions; multiplication/division combine dimensions. Existing unsuffixed duration/position fields continue to mean beats. Tuning reference requires Hz, tempo requires bpm, and send delay requires beats or blocks. Other numeric fields accept exact dimensionless expressions in their existing implicit units; direct wall-clock note durations and pitch in Hz are not implemented by L1.

L1 evaluates constants during parsing and preserves the original token stream. No arbitrary code execution or floating-point approximations. Integer-only fields reject fractional results. Meter and EDO divisions retain their v0 literal grammar. Sampler root_hz and scalar synth fields ending in _hz, _mhz, _ms or _cents accept compatible quantities, converted exactly to existing integer units.

# L2 — finite procedural patterns

```text
const speed = 1/64 beats
pattern cell(root, d) {
    seq(note(root, duration: d), note(root + 7, duration: d))
}
track p(clock: c, tuning: t, instrument: i) -> master {
    for n in 0..1000 {
        play cell(n % 19, speed)
    }
}
```

`pattern` is global or track-local; positional scalar/quantity arguments, maximum 32. Definitions capture currently visible scalar constants; pattern names and ordinary `let` musical references resolve in the caller's environment. Body is a single musical expression inside braces, checked when instantiated; an unused body is only brace-checked. Recursive calls are rejected. `for` has a nonempty half-open integer range and accepts only `play` and nested `for`; it can also be used as an expression (e.g. `let sweep = for i in 0..19 { play note(i, duration: speed) }`). Each iteration is sequential. No mutable state, I/O, unbounded loops or recursion.

Safety: max 10000 iterations per loop, 100000 generated work steps per document, depth 64, at most 256 scalar definitions and 256 pattern definitions in scope, existing 100000 note events per track. Expansions lower to ordinary CST-backed pattern expressions and retain original source tokens. Generated notes remain procedural and need existing materialization before editing. This is finite score generation, not a sample-rate signal generator (L5).
