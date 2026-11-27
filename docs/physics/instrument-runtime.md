# PH5 — Physical Instrument Runtime

Status: experimental, offline reference instrument, not a guitar preset.
PH0 contract: musical event is an input/control request, never a state reset.
PH5 is the first integration of PH4 into the musical signal path.

## Score contract

```
instrument lab = builtin.physics()
```

Use existing `note`, clocks, rational durations, Hz/degree pitch resolution,
arrangement routes and mixer output. `velocity` maps to force, not an audio
voice gain. `pressure_start/end` are normalized 0..100 force multipliers,
interpolated in resolved gate time. `gate_delay_ms` and `gate_trim_ms` use the
existing scheduler contract. Default/normal articulation only. Individual
note pan must be zero; pan the output bus instead. String assignment and all
other gesture lanes are rejected rather than silently ignored. No legacy
Timbre parameters are accepted by `builtin.physics()`.

After arrangement expansion, resolved notes are grouped by `(track_id,
instrument_id, output_bus_index)` (instance) and exact resolved Hz bits
(resonator). Up to 32 resonators total, 40..800 Hz, 44100..96000 sample rate,
nonnegative gate time, no overlapping gates on the same resonator. Different
pitches are distinct resonators and different tracks do not share state.
Same pitch and same instance always reuse state. This is deliberately a
fixed-tuned bank, not a retunable string or a shared multi-string body.
Instrument declarations with no notes instantiate no resources.

The prepared runtime advances independently of note activation. Legacy voice
allocator cannot steal PH resonators. Started-note report counts PH gates;
active/ended/stolen voice counters still refer to the legacy voice pool.
The zero prehistory may be skipped, but all frames following the first gate
advance the physical state even in silence and during render tail. The
frame-addressed force is 0 outside the gate, otherwise 0.01 N times velocity,
linearly interpolated pressure, and a raised-cosine edge (1 ms or half gate,
whichever is shorter). Evaluation uses the frame midpoint, held constant for
its physical substeps. No sample playback or oscillator-based audio source.

## Physical witness and observation

One uniform pinned/free transverse string (L=.65 m, mu=.004 kg/m, 16
intervals, sigma0=5 /s, sigma1=.001 m^2/s), tuned in the unloaded continuous
limit using T=mu*(4 L f)^2. The compliant PH4 connection is at the free end;
forcing is at .313 L. Body: one PH2 mode, effective mass .012 kg, 137 Hz,
damping ratio .025. Link: 120 N/m, .025 N s/m; phenomenological radiation
resistance .03 N s/m. These are synthetic parameters, not measured data.
Coupling and numerical dispersion shift the actual sounding frequency.
Substeps ceil(4*N*f/(.8*sample_rate)), at least one, preserve PH3 CFL margin.
At each step PH4 independently checks energy and interface work. The
observation is 240 * average(body port velocity) per audio frame, with
constant equal-power stereo mapping. 240 is an arbitrary digital gain
per (m/s), not Pa calibration; box averaging is not a qualified decimator.
Existing mixer/spatial/plugins process the output. No dynamic normalization,
clipping workaround, synthetic ADSR or artificial gate-controlled output
mute. Multiple simultaneous resonators may overload the digital mixer.

## Lifetime and safety

Offline render and headless probe only. Both `SineEngine::new` and
`RealtimeRenderer` reject physical snapshots (even if the engine was built
via `new_offline`). `replace_snapshot` rejects replacing or introducing PH;
no state transfer is implied. `reset()` restores initial equilibrium and
rewinds all gate cursors. PH4 allocates and is not realtime qualified.
A failed physical step aborts processing, poisons the runtime until reset,
and never silently substitutes DSP. A frame/block is not a transactional
unit across all resonators; offline render discards failed output. No
physical state may be continued after a failed frame. All state is owned
by the runtime, not stored in immutable score data.

## Acceptance

`python3 -B tools/physics/check_runtime.py` builds and executes native CLI.
Compare full float32 stereo output against independently solved monolithic
PH4 matrix for a three-gate 19-EDO score with two repeated-pitch attacks,
quiet prehistory, ringing gap, and an over-sampled higher pitch. Verify
sample-exact invariance for blocks 64/256/1024, track separation, mixer gain,
post-gate tail, 3 started/0 stolen, one legacy voice slot, invalid pitch,
overlap and pan rejection; headless probe. Workspace tests additionally
exercise exact reset and rejection at the realtime API boundary.
Track isolation is tested by permitting simultaneous equal-pitch gates on
distinct tracks while rejecting the same overlap on one track, and by comparing
the overlapping render with the sum of two independent references. Sequential
gates split across identical linear resonators must preserve the summed waveform
(up to floating-point tolerance); waveform difference is not evidence of isolation.
`--oracle-self-test` verifies only the independent Python witness and its
corruption rejection. It is not a substitute for the native gate.

No measured instrument claim, retuning, common body across resonators,
calibrated pressure, physical radiation observation or real-time support.
PH6 will replace this bank witness with a physical guitar topology and
contact/initial displacement semantics; retain the runtime regressions.
