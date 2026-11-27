# Expressive synthesis (experimental)

## P0 — note-relative modulation

`builtin.synth` retains the old defaults. Additional integer fields:

| Field | Range | Default |
|---|---|---|
| `brightness_end` | 0–100 | initial brightness |
| `body_end` | 0–100 | 100 |
| `excitation_start`, `excitation_end` | 0–100 | 100 |
| `pitch_start_cents`, `pitch_end_cents` | -1200–1200 | 0 |
| `vibrato_start_cents` | 0–100 | vibrato_cents |
| `vibrato_rate_mhz` | 100–20000 | 5400 |

All ramps run over the note duration. Pitch interpolates frequency ratios, not cents; the integral of that ratio and variable-depth vibrato drives oscillator phase. Brightness and body resonance interpolate normalized endpoint spectra (not a continuously recomputed physical filter). Excitation scales output. The conservative harmonic limit includes the maximum pitch deviation. No arbitrary breakpoint curves or track automation of synth parameters yet.

```mcore
instrument strings = builtin.synth(harmonics: 20, brightness: 25, brightness_end: 75, excitation_start: 30, excitation_end: 100, pitch_start_cents: -12, vibrato_start_cents: 0, vibrato_cents: 25)
```

Native regression: `python3 tools/check_expressive_synthesis.py`.

## P1 — additive instrument components

| Field | Range | Default |
|---|---|---|
| `harmonic_mix` | 0–100 | 100 |
| `noise_mix`, `transient_mix`, `resonance_mix` | 0–100 | 0 |
| `noise_color` | 0–100 (low-pass-ish to high-pass-ish) | 50 |
| `transient_ms` | 1–1000 (exponential time constant) | 12 |
| `resonator1_hz`, `resonator2_hz` | 0–20000 (0 disables) | 0 |
| `resonator_decay_ms` | 1–5000 (60 dB time) | 100 |

Four layers: harmonic modes, deterministic colored noise, independent onset noise, and two damped complex-pole resonators excited by the noise/transient. Mix weights normalize only when their sum exceeds 100. Resonance needs at least one enabled frequency; poles above 45% of sample rate are muted. The note-seeded noise is reproducible for identical event IDs and timeline positions; recursive resonator state is reset on transport rebuild. No general-purpose DSP graph or physical bow model yet.

```mcore
instrument bow = builtin.synth(harmonics: 24, brightness: 65, harmonic_mix: 85, noise_mix: 5, noise_color: 25, transient_mix: 5, resonance_mix: 5, resonator1_hz: 450, resonator2_hz: 2400)
```

## P2 — linked voices

`legato: 1` enables continuity for adjacent, exactly touching monophonic notes on one track in the same arrangement visit. `glide_ms: 0..2000` sets the glide duration (limited to note duration); zero means immediate pitch change with continuous oscillator phase. Defaults are off and zero.

The scheduler computes predecessor/successor indices after arrangement expansion. In the audio callback a surviving predecessor slot transfers harmonic phases, noise counter and resonator state; the next note suppresses retriggered attack and onset transient, the preceding note suppresses release. Modal weights interpolate over up to 5 ms. Glide integrates a linear frequency-ratio correction; high modes taper near Nyquist. Overlaps and chord notes remain independent, and gaps restart voices. Velocity/pan and excitation changes can still step at boundaries. Voice stealing, snapshot replacement and seeking can break continuity; no independent player-controlled voice IDs or polyphonic slur syntax yet.

```mcore
instrument lead = builtin.synth(legato: 1, glide_ms: 70, attack_ms: 35, release_ms: 90)
```

## P3 — bus reverb

All bus types accept `reverb_mix` (0–100, default 0), `reverb_decay_ms` (100–12000, default 1800), `reverb_damping` (0–100, default 45), `reverb_diffusion` (0–100, default 70). Two stereo input allpasses feed a four-line feedback delay network with orthogonal mixing and frequency-dependent absorption. Decay sets approximate low-frequency RT60. Wet/dry mix is pre-fader; an aux with `reverb_mix: 100` is appropriate for shared room sends. Capture, sends and spatial decoding receive the processed bus. Delay cells share the existing bounded mixer memory budget; reset uses generation tags. No allocations in the sample loop. Use `--tail-frames` for offline reverb tails. This is an algorithmic room, not a convolution IR or geometric room model.

```mcore
bus room = aux(output: master, gain: 1/3, pan: 0, reverb_mix: 100, reverb_decay_ms: 2600, reverb_damping: 55, reverb_diffusion: 80)
send hall = dry -> room(gain: 1/2)
```
