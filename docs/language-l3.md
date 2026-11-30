# L3 — pattern algebra

```mcore
let motif = seq(note(0, duration: 1/2), note(7, duration: 1/2))
play par(motif, motif.invert(0).offset(1/2)).repeat(4)
play motif.reverse().transpose(19).velocity(3/4).stretch(2)
```

`par` starts children simultaneously and advances the parent cursor by the maximum child duration, including rests and offsets. Child order fixes generated event ids; scheduling sorts by onset. `transpose` adds signed tuning steps; `invert(axis)` maps degree d to 2*axis-d; `reverse()` reflects note intervals within the complete pattern duration (keeps note-local gestures as written); `offset` inserts a nonnegative leading rest; `velocity` multiplies by 0..1. Existing `seq`, `repeat`, `stretch`, bounded event expansion, exact rationals, and source reconstruction unchanged. Transform arguments support L1/L2 arithmetic and scalar bindings. `par` is reserved as a callable pattern name. Event order is deterministic. `map`, `filter`, `evolve`, `rotate`, `shuffle`, `slice`, `humanize`, `until` and higher-level generative operators remain follow-up work.
