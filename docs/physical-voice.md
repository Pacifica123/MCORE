# P5: physical voice lifetime (experimental)

P5 is opt-in: `builtin.synth(physical_voice: 1, ...)`. Default `physical_voice: 0` retains P4 synthesis. No assets, external DSP or new Cargo dependencies.

## Three layers

- `NoteEvent`: exact score start, duration, tuning degree, velocity and pan. `PerformanceGesture` carries performer intent separately; old `articulation()` / `with_articulation()` accessors remain compatible.
- `ScheduledNote::performance_gate()`: absolute on/off frames, with staccato closing at ceil(55% of score duration). The event's score interval does not change. The engine turns the gesture and instrument parameters into a `PerformanceAction` containing target spectrum, pitch, vibrato, excitation and envelope times. A legato link retargets a held voice instead of closing/opening the gate.
- `PhysicalVoice`: owns phase per mode, oscillator pitch and glide, continuously running vibrato phase, smoothed spectrum/excitation/depth, noise history, envelope, body resonators and released age. It lives in the fixed-capacity engine pool. Release is an idempotent gate-close action, not a deallocation. Physical retirement follows release + body decay. Voice stealing prefers released voices; a predecessor needed at the current boundary remains reserved.

`pressure_start` / `pressure_end` are normalized performer excitation multipliers (not bow force in newtons), independent of velocity and timing. They multiply the instrument's `excitation_start/end`, then the resulting target is interpolated over the score duration and smoothed. If the staccato gate closes earlier, the current pressure is held during release. A single `pressure_start` holds that value; a single `pressure_end` ramps from 100. Both default to 100. Non-neutral pressure is rejected unless `physical_voice: 1`. Repetition, stretch, arrangement expansion and materialization preserve these values. `articulation` remains compatible.

```mcore
instrument violin = builtin.synth(physical_voice: 1, harmonics: 24, brightness: 80,
    brightness_end: 87, attack_ms: 28, release_ms: 55, vibrato_start_cents: 3,
    vibrato_cents: 19, glide_ms: 28, control_ms: 12, harmonic_mix: 78,
    noise_mix: 9, transient_mix: 3, resonance_mix: 10, resonator1_hz: 285,
    resonator2_hz: 2400, resonator_decay_ms: 120, body_drive: 80)
track melody(clock: main, tuning: t, instrument: violin) -> master {
    play seq(note(0, duration: 2, pressure_start: 24, pressure_end: 97),
        note(0, duration: 2, articulation: legato, pressure_start: 97, pressure_end: 18))
}
```

New parameters:

| Parameter | Range | Default | Meaning |
|---|---|---|---|
| `physical_voice` | 0–1 | 0 | opt into stateful voice |
| `control_ms` | 1–200 | 12 | one-pole control smoothing time constant |
| `body_drive` | 0–100 | 70 | blend between noise/transient and harmonic excitation of body, before source mix |
| note `pressure_start/end` | 0–100 | 100 / start | independent excitation targets |

The harmonic drive is the unscaled harmonic sum, so a body-only instrument with `harmonic_mix: 0` and `body_drive: 100` is valid. The body is driven by the same post-envelope excitation as the source. Body output is not multiplied by that envelope: it rings freely when the source reaches silence. The maximum retirement interval is `release_ms + resonator_decay_ms` (body only if `resonance_mix > 0`; articulation-specific release limits still apply). The final 5 ms is faded to zero. Offline WAV length is still the score length + explicit `--tail-frames`; use a tail large enough for release and body/reverb. A gap starts a fresh physical voice even if the previous voice is still releasing.

## Scope and remaining work

This is a stateful additive approximation, not a physically accurate bow/string model. No bowed-string friction, bidirectional string waves, bridge coupling, true string selection, bow direction or sympathetic vibration. There are only two body poles. Per-note gesture is separated structurally, but standalone timestamped performer-control lanes and named/polyphonic slur identities are future work. Legato uses P4's exact-touch monophonic rule; repeated pitch can preserve state, chord notes get separate slots. Snapshot/transport rebuild approximates a held voice from its note offset (no reconstruction of previous resonators, linked history or already-released tails); reset starts a new deterministic run. No heap allocation added to the audio loop. Per-mode DSP cost grows; native realtime profiling is still required.

## Violin lab

See `examples/violin-lab/README.md`. The suite is dry and intentionally uses the same grid in P4, P5-neutral and P5-expressive, with the final pair differing only by pressure. Numeric tests are regression checks, not proof of violin realism.
