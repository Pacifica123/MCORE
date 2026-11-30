# L0 — machine-readable discovery

`mcore describe [TOPIC] [--json]` emits JSON schema version 1. With no topic it lists supported core constructs; a topic selects one. Unknown topics fail. `mcore check PROJECT --json` emits one JSON object on stdout and returns a nonzero exit code on rejection. Diagnostics have stable codes, message, severity and path with zero-based byte offsets and one-based line/column positions. Existing human-facing check is unchanged.

`describe` is a compact index, not a full grammar. `builtin.synth` includes parser-local field bounds and available defaults; cross-field constraints remain enforced by the compiler/domain. See language-v0.md, instrument-cookbook.md and nonlinear-arrangement-graph.md for detail. Compiler resource limits come from the same Rust constants as discovery.
