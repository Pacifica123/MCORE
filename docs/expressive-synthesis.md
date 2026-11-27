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
