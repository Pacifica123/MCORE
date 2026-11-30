# L9 — native analysis and declarative render assertions

```
mcore analyze examples/language-motion --json --assert
mcore analyze examples/language-motion --range 2s..6s --tail-frames 48000
mcore describe analyze
mcore describe assert
```

No audio device or temporary WAV is required. Native offline SineEngine,
including prepared assets, plugins, physics, mixer and spatial decoder, is
used. Measurement is before file encoding. Output is always JSON schema v1;
`ok:false` and exit code 1 for failed assertions, nonfinite audio, or runtime
errors. Invalid CLI options use the existing CLI usage-error path.

Audio metrics cover `[from_frame,to_frame)`; preceding frames are rendered
but excluded from measurement. Counter metrics (`started_notes`,
`stolen_voices`, `feedback_clamps`, `plugin_failed_nodes`) cover the entire
rendered prefix through `to_frame`; plugin failure counts may depend on block
partition. Range seconds accept up to three decimal places, rounded to the
nearest sample. Without a range, analyze the timeline plus requested tail.
Limits: 600 seconds rendered prefix, 8–192 kHz, block <=16384, voices <=256.
Memory is bounded by block size and fixed FFT buffers, not audio duration.

Metrics (linear amplitude unless specified): peak, rms, dc_offset (maximum
absolute per-channel mean), silence_fraction (all channels <= -80 dBFS in a
frame), stereo_correlation (Pearson, only two channels with nonzero variance),
duration_s, nonfinite_samples, overload_samples (abs >1, before clipping),
engine counters, spectral_centroid_hz and low_fraction (<250 Hz), mid_fraction
(250..<4000 Hz), high_fraction (>=4000 Hz). Spectral measures aggregate
one-sided Hann-windowed 1024-point FFT power across decoded channels, excluding
DC; nonoverlapping windows, zero-padded final window. Undefined spectral or
correlation values are JSON null. Nonfinite samples are counted and replaced
with zero for other metrics. These are engineering descriptors, not LUFS,
true peak, perceptual dissonance, aliasing detection or aesthetic evaluation.

With `--assert`, a project-local regular `assertions.mcore` is mandatory. Up to
64 statements, one per line, `assert METRIC OP FINITE_NUMBER`, comments `#`.
Operators `< <= > >= == !=`. Null/undefined fails any comparison. Floating-point
equality is exact: use inequalities for tolerances. Output includes actual,
expected, operator, line and pass for every assertion. No code execution.

Examples in `examples/language-motion` and `examples/language-modules`.
