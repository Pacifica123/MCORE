# L4 — reusable control curves

```mcore
curve fade = linear(0, -1, 1/2, 0, 1, 1)
automation a(target: master.gain, clock: c, depth: 1/4) {
    use_curve(curve(fade), 8 beats)
}
curve bow = linear(0, 25, 1/2, 60, 1, 10)
// With a physical_voice synth:
// note(0, duration: 4, bow_force: curve(bow))
curve sweep = linear(0, 7 Hz, 1, 1760 Hz)
```

Curve definitions are global, before use; max 256 names, 2–8 points, normalized rational positions from 0 to 1 strictly increasing, values have one common dimension. Points indistinguishable at f64 render precision are rejected. `curve(NAME)` references a previously defined curve. Bare scalar curves are permitted as implicit field units. Bus automation uses existing exact beat positions and [-1,1] modulator semantics; `use_curve` is the only body item. Existing `point(...)` syntax unchanged. Gesture fields retain their current value ranges and require integer values and positions representable on their 1/1000 grid. No silent rounding. Curves do not introduce new gesture applicability on old instruments.

The domain `ControlCurve` is fixed-capacity, validates construction, and exposes interpolation and analytic integration for phase-accurate periodic DSP in L5/L6. No heap allocation in sample evaluation. Exact input points, f64 at DSP boundary. L4 does not yet support arbitrary existing synth fields, spatial trajectories, splines, exponential interpolation, or LFO graph connections; L5–L6 use the same object for their declared parameters.
