# L11 — compact procedural expansion

No new DSL syntax. This stage optimizes the parser and compiler, not the real-time scheduler.

* An index-independent `for` body is parsed once. The proof is conservative: the captured token range must contain no identifier exactly matching the loop variable. Pattern call bodies use the captured definition environment plus explicit scalar arguments, never implicit caller scalars. If the name occurs anywhere in the body, use the ordinary per-index parser.
* Consecutive iterations with identical resolved expression lists (including spans) share one `LoopRun { items, count }`; index-dependent iterations still parse individually. Each run body is evaluated once, and its statements are appended in original order for every iteration. Do not regroup rational sums: intermediate overflow and event order must remain checked.
* The original logical parse expansion cost is charged even when parsing a body only once, including nested loops and generators. Same limits: 10000 iterations, 100000 generated steps, 100000 events per track. A budget error may be located at the enclosing optimized loop rather than the exact iteration.
* `repeat` grows the first iteration's existing event vector rather than constructing a second full vector. The first iteration remains unchanged; later offsets use the same checked arithmetic.
* The CST, reconstructed source, document, stable event IDs, final materialized notes, and scheduling/voice model remain unchanged for valid scores. Generators reset their explicit seed on each call; caching a resolved pattern does not advance an RNG across iterations.

For `for j in 0..1000 { play note(7, duration: 1/64) play rest(duration: 1/64) }`, the resolved loop stores 2 expressions and 1 run instead of 2000 expressions. The final document still has 1000 notes. This is a structural reduction, not a measured wall-time or RAM benchmark.

The optimization does not stream events into the scheduler, lift event limits, or replace L5 periodic DSP. Variable-dependent, nonrepeating iterations may have essentially the old cost. Test `language_l11` checks equivalence, source preservation, structural compression and limits. Native witness compares audio metrics/checksum for compact and explicit scores.
