# Violin lab — controlled P4/P5 comparison

D minor pentatonic (D F G A C), 12-EDO, 100 BPM, 78 notes, 11 phrases. Exact pitch degrees, onset/duration, articulation, velocity, pan, seed and common timbre parameters match across variants. No room, delay, compressor, plugin, sampler or normalization. The model is an initial violin-like approximation, not a claim of acoustic equivalence.

- `p4`: original P4 synthesis.
- `p5-neutral`: physical voice enabled, all pressure values neutral (100).
- `p5-expressive`: same physical model, note pressure curves active.

Run from the MCORE repository root:

```sh
python3 tools/render_violin_lab.py --output target/violin-lab
```

The native CLI produces three PCM16 WAVs plus `metrics.json` (absolute peak, full-scale sample count, phrase RMS). Score duration 34.8 s; with 48,000 tail frames, WAV duration 35.8 s. Do not normalize before recording metrics. For subjective comparisons, also listen at matched perceived level; quieter is not automatically worse. Use headphones and compare in random order if possible.

| Start | Test | Listen for |
|---|---|---|
| 00:00 | Sustain D4 | attack noise, delayed vibrato, release |
| 00:03 | Detache | separation of strokes, tonal consistency |
| 00:06 | Legato | continuous pitch/phase, absence of repeated attacks |
| 00:09 | Staccato | short excitation and residual body sound |
| 00:12 | Portamento | glide without oscillator reset |
| 00:15 | Messa di voce approximation | crescendo and diminuendo at same pitch |
| 00:18 | Accents | accent versus normal stroke |
| 00:21 | Register leaps | upper/lower register balance and aliasing artifacts |
| 00:24 | Tremolo approximation | rapid repeated strokes, tail overlap |
| 00:27 | Double stops | simultaneous independent pitches, balance |
| 00:30 | Cantabile | integration of phrase contour, sustain and articulation |

Rate each phrase separately on a 1–5 scale: attack realism, sustained timbre, continuity, release, overall recognizability. Flag clicks, static/buzzy timbre, aliasing, repeated envelope, excessive vibrato or tail overlap. The tremolo, portamento, double stops and pressure controls are approximations; no actual bow-direction or string-selection model exists yet. `phrases.json` defines the exact time windows. No native WAV is included: run the tool after applying the patch.
