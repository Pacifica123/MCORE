# P6 acoustic voice — engineering candidate

P6 is opt-in. It is an additive excitation plus a linear radiation body, not a nonlinear bowed string. No audio samples or plugins are required. The heuristic 16-mode preset is **not measured FRF**. The body is shared by notes of a given instrument ID and output bus; declare a separate instrument to create an independent body. The dry signal retains note pan; the summed bridge/radiation signal is centered. Body mode coefficients and storage are prepared before processing. Changing body layout or coefficients during hot reload requires restarting the audio session. Transport reset clears body history; seeking/reload does not reconstruct the exact prior acoustic tail.

## Syntax

```text
instrument violin = builtin.synth(physical_voice: 1, acoustic_body: 1,
    body_dry: 55, body_coupling: 45, harmonics: 24,
    partial1: (750, 650, 0), partial2: (350, 520, -150),
    mode1: (280, 160, 300))
```

`acoustic_body: 1` selects the heuristic preset (16 modes). `mode1` .. `mode32` set/override slots `(frequency Hz 20..20000, T60 ms 1..5000, signed gain permille -1000..1000)`. Without the preset, specifying modes starts a custom body. Supply independently measured/fitted parameters only with documented provenance; no such dataset is bundled. Frequencies at/above Nyquist are rejected in snapshot preparation. `body_dry` and `body_coupling` are percentages, defaults 25/75, sum <=100. Shared body and legacy `resonance_mix` cannot both be enabled. Legacy `body_hz` can still color the source; set it to 0 when isolating the new body. Resonators use stable complex poles with fixed gain normalization, not per-frame normalization. `partial1` .. `partial32` override additive weights `(signed start permille, signed end permille, phase milliradians)` with phase -6284..6284. Only partials within `harmonics` and the prepared band are active. A shared endpoint scale retains amplitude changes; this is not a measured frequency/dynamics table.

```text
note(7, duration: 1, pressure_start: 50, pressure_end: 90,
    excitation_curve: (0,40,500,100,1000,65),
    vibrato_depth: (0,0,350,0,700,25,1000,15),
    pitch_curve: (0,0,500,27,1000,0), gate_delay_ms: 15)
```

Each curve uses 2..8 `(position,value)` pairs in one tuple: positions strictly increasing from 0 to 1000, relative to the sounding gate; interpolation is linear. Curves require `physical_voice: 1` and survive pattern expansion and materialization. Defaults preserve the P5 parameter trajectory. Values: `excitation_curve`, `brightness_curve`, `noise_curve`, `attack_curve`, `bow_speed`, `bow_force`, `bow_position` 0..100 (normalized); `pitch_curve` -1200..1200 cents, additive to instrument pitch offsets; `vibrato_depth` 0..100 cents overrides instrument depth; `vibrato_rate` 100..20000 mHz overrides instrument rate. Brightness applies a bounded spectral tilt; bow position applies a bounded partial notch; force/speed scale excitation; attack scales the transient. These are heuristic controls, **not** physical force, velocity or contact mechanics. `gate_delay_ms`, `gate_trim_ms` 0..2000 shorten the score interval at its start/end; invalid empty gate is rejected. Score start/duration remain intact. This is not a global rubato/tempo map and does not support early attacks or extended gates.

Enable explicit four-string contact with `string1_mhz`, `string2_mhz`, `string3_mhz`, `string4_mhz` (all four, strictly increasing, 20000..20000000 millihertz). `string_id: 1..4` then required on every note. The pitch is resolved from the track tuning, not rounded to MIDI, and must be >= the selected open string (0.1 cent tolerance). Exact open strings default to zero finger vibrato unless a curve overrides it. One active pitch per string; at most two adjacent strings at any instant. Rolls use explicit gate delay/trim; all four score notes may retain one onset. See `examples/acoustic-strings`. Explicit same-string `articulation: legato` can retain oscillator state over gaps up to 80 ms; the gate still releases. There is no shared nonlinear bow state, automatic fingering/roll generator or continuous cross-string bow lane. Separate note curves are attached to note identity rather than separate global performer timelines. Unrestricted synthesizers retain existing polyphony.

## Engineering tests

```sh
cargo test --workspace --all-targets
python3 -B tools/check_acoustic_voice.py --out /tmp/mcore-p6-wavs
cargo test -p mcore-engine --release acoustic_profile -- --nocapture
```

Native regression: identical 78-event P5/P6 body-lab scores, 44.1/48/96 kHz float32 WAVs, block 64/256/1024 equality at 48 kHz, finite samples, no clipping or stealing, contact validation, 11/19-EDO and 17-cent deviation. The profile logs p50/p95/p99 per block for three overlapping sources and one body; record CPU and use release build. Body impulse unit test checks linear superposition and T60 decay. Retain `--out` WAVs and JSON for external listening; use `--kreutzer /path/to/original/project` to render the original 130-note project, if available. It does not automatically convert the score to P6. Example output is dry (no reverb, samples, external plugins or limiter). Do not infer acoustic naturalness from numerical metrics.

## Open acceptance gates

- Native Rust compilation, formatting, tests and audio renders must execute on the target machine; the patch preparation environment had no Rust toolchain. CPU numbers are not prefilled. The tests are gates, not a claim of pass.
- No original Kreutzer fixture or reference audio was available in this archive; no substitute transcription or measured/fitted body is fabricated. Need original 47 violin + 83 piano events, matched P5/P6 performance and unchanged piano, and documented recording licenses/fit/holdout data. A/B/C blind evaluation and partial-envelope/correlation, onset, noise ratio, centroid, and broader pp/mf/ff reference analysis remain open.
- No allocator instrumentation or full callback cost audit performed; body runtime itself uses fixed arrays/preallocated storage, existing note activation still computes source targets in the callback. No guarantee of complete realtime acceptance or improved recognition. Voice-pool and finite-sample checks are native regression gates.
- P6-D nonlinear bowed waveguide, mechanically coupled sympathetic strings and MusicXML import are deliberately not included. Decide on P6-D/P7 after engineering and perceptual tests.
