# L10 — finite generative patterns

All operators return ordinary patterns: compose with `seq`, `par`, `repeat`, `velocity`, parameterized patterns and loops. Generated events use exact beats, tuning degrees and normal note defaults. No audio-thread randomness; no external packages. A seed is explicit signed i64, interpreted as two's complement u64. Each call starts a new SplitMix64 stream; project seed does not alter it. Unsigned rejection sampling avoids modulo bias. Change the seed explicitly (e.g. `42 + i`) for independent loop variations.

* `euclidean(hits, steps, degree, slot[, rotation])`: 0 <= hits <= steps <= 10000, steps >= 1. Slot is positive beats. At index i, unrotated hit iff `(i*hits)%steps < hits`; positive rotation delays the cycle. All slots, including rests, advance the cursor. This is the modular evenly distributed Euclidean variant, not a particular Bjorklund rotation.
* `walk(seed, count, root, step, low, high, slot)`: emit root, then choose +step or -step equiprobably and clamp to inclusive bounds. Bounds and root are integer tuning degrees, step > 0. Slot in beats.
* `choose(seed, count, PATTERN, ...)`: uniformly draw a candidate with replacement, append it sequentially; preserves its full duration (including silence), performance, offsets and event order. Each candidate evaluated once.
* `markov(seed, count, start, state(PATTERN, W0, ...), ...)`: finite weighted transition matrix. Emit start (zero-based), then sample next state proportional to its nonnegative u32 weights. Each row has exactly N weights, at least one positive. Candidate patterns can be compound objects. Example:

```mcore
play markov(42, 12, 0,
    state(note(0, duration: 1/4), 1, 3),
    state(note(7, duration: 1/4), 2, 0)
)
```

Count 1..10000; max 16 states/candidates; all candidates validated even if never selected; sum of candidate events and generated events separately capped at 100000. Generator steps charged to existing parse expansion budget. Invalid inputs are source diagnostics. `mcore describe euclidean|walk|choose|markov` (one topic per invocation). Example: `examples/language-generative`, runnable with `mcore analyze examples/language-generative --assert`.

Existing user-defined patterns of these names take precedence over the new built-ins.

Scope: no arbitrary predicates, recursion/L-systems, continuous probability distributions, automatic counterpoint, grain clouds or DSP changes. Generators are finite and final note events remain materialized.
