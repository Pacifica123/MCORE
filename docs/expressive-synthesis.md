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
