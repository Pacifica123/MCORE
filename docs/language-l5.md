# L5 — periodic processes and ultrasonic difference projection

```mcore
curve sweep = linear(0, 7 Hz, 1/4, 55 Hz, 1/2, 440 Hz, 1, 1760 Hz)
instrument p = builtin.pulse(curve(sweep), 1/10, 3/4, 16)
instrument h = builtin.heterodyne(42000 Hz, 42880 Hz, 1/10, 1/3, 8)
```

One note gates a continuous process; the note's tuning degree remains valid but does not set pulse frequency. Rate: 0.01..20000 Hz (curve or scalar); duty strictly between 0 and 1; amplitude 0..1 (curve or scalar); harmonic budget 1..32. Rate and amplitude curves evaluate in normalized gate time. A 16-beat note at 120 bpm lasts 8 s, independently of rate. The renderer integrates the rate curve analytically, so phase is continuous inside the note and seek-addressable. New notes reset phase. No per-impulse events, allocations, or external samples. AC-only centered rectangular-pulse Fourier series, absolute coefficient normalization, 2 ms edge fade. Harmonics fade out between 40% and 45% of sample rate (above that fundamental the output is silent). Time modulation can generate sidebands; this is not a proof of complete alias rejection.

The heterodyne instrument projects the matched-order difference components of two centered pulse trains with carriers in 20..96 kHz and positive difference <=20 kHz: harmonic n has difference n*|a-b| and amplitude proportional to c_n²/2. It omits unequal-order products and sum terms; no actual ultrasonic synthesis, playback or arbitrary oversampled signal graph is claimed. It is a deliberate audible approximation, not full nonlinear mixing. The two carriers are represented by their difference after validation. No ultrasonic or DC component is emitted directly. Low-rate pulses may contain sub-audible components, so keep monitor levels conservative.

`examples/language-pulse` gates two voices with two note events. `tools/check_language_dsp.py pulse` verifies native compilation, nonzero finite output and block-size invariance at 48 kHz. Unit tests check rate, phase seek and bounds. No listening or CPU benchmark is implied by those tests.
