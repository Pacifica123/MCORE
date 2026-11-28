# PH9-A — Spectral Trajectory Laboratory

Status: offline research instrument, synthetic qualification only. Independent
of PH1–PH8 mechanical solvers and the score/audio runtime. The additive signal
is an observation model, not a simulation of mechanical energy or radiation.

## Representation and renderer

`ph9a-trajectory-v1` JSON contains `sample_rate: 48000`, `frames`, `harmonics`
(1–64) and `knots`: rows `[frame, f0_Hz, A1, ..., AH]`. Frames are integer,
strictly increasing, include 0 and frames−1. Amplitudes are nonnegative digital
peak amplitudes, not power or calibrated physical pressure. Zero amplitudes
encode silence; the positive frequency still advances phase. Up to 60 s.
Native `spectral::render` supports 8–192 kHz. Linear control interpolation,
trapezoidal integration of f0, continuous phase, deterministic initial harmonic
phase offsets `1.6 sin(1.84*(h-1))`, smooth frequency-dependent taper from
0.45 fs to 0.48 fs. No gain normalization or clipping inside the renderer.
Taper reduces aliasing of harmonic carriers; it is not a proof of bandlimited
modulation for arbitrarily abrupt controls. Raw float WAV may exceed full scale.
The caller must handle listening level. No DSL or realtime integration yet.

The Python analyzer is intentionally reproducible, standard library only:
score-guided f0 search ±100 cents in 4-cent steps, Hann window 2048 samples,
8192-point zero-padded FFT, 192-sample hop (4 ms), weighted first eight harmonic
magnitudes, quadratic magnitude interpolation, peak-amplitude scaling. It is
not a blind pitch tracker, not polyphonic, not a transient or residual model;
fast transitions, weak fundamentals, large deviations, and high harmonics can
be estimated incorrectly. Grid includes note edges; rests are zero-amplitude;
4 ms fades at boundaries adjoining rests. Contiguous notes can jump in control
values; phase does not reset. Report search-boundary fraction. Extraction
operating envelope: 100–1200 Hz, mono 48 kHz PCM16/24/32 or float32 WAV, no
full-scale samples, annotated nonoverlapping notes ≥8 ms. The note annotations
are score/timing inputs, not extracted target acoustic features.

```
python3 -B tools/physics/spectral_trajectory.py extract input.wav score.json trajectory.json
python3 -B tools/physics/spectral_trajectory.py modify trajectory.json score.json flat.json --harmonics 16 --flat-shape
python3 -B tools/physics/spectral_trajectory.py render trajectory.json reconstruction.wav
```

`modify` supports independent harmonic count, nominal pitch freezing and
relative spectral shape freezing (preserves instantaneous L2 amplitude norm
of retained harmonics). This is a new standard-library implementation, not a
bit-identical port of Astra's STFT/SciPy prototype. No claim of reproducing
its auditory result without listening.

## Transfer of Performance — user workflow

No third-party recording shipped. First option: use original PH8-R archive
(before audio deletion). Assuming it has been extracted, run from MCORE root:

```
LAB=/absolute/path/to/original/MCORE-PH8-violin-lab/lab
OUT="$HOME/MCORE-experiments/ph9a"
python3 -B tools/physics/import_ph8_transfer.py "$LAB" "$OUT-inputs"
python3 -B tools/physics/transfer_performance.py prepare "$OUT-inputs/manifest.json" "$OUT"
python3 -B tools/physics/transfer_performance.py verify "$OUT" --manifest "$OUT-inputs/manifest.json" --recompute
```

Import requires ffmpeg and original `lab/inputs/performance.mp3`, `align.csv`,
`notes.csv`, `takes/LLVln_ArcoVib_*_f.wav` (or `--layer p`). The adapter chooses
zero-based notes 24–31 (8 notes, 6.144–8.064 s from provided alignment), after
PH8-R's first 24 notes. It uses onsets as interior boundaries, nominal MIDI
pitches, one donor per nearest available pitch at requested layer, mono 48 kHz
conversion, short edge fades, donor energy-based trim and max 2.5 s duration.
Source hashes, intervals, gains, credit and license are recorded. This is a
new passage within the same performance, not an independent session. For a
stronger test supply another recording and separate donor collection. The
cleaned archive cannot be used directly: audio is missing. No download occurs.

Second option: supply a custom manifest. Paths relative to manifest directory.
Example score (all times in frames, end exclusive):

```json
{"sample_rate":48000,"frames":48000,"notes":[{"start":0,"end":24000,"hz":293.6648},{"start":24000,"end":48000,"hz":440.0}]}
```

Each WAV must have the exact frames in its respective score. Example manifest:

```json
{"schema":"ph9a-transfer-v1","evidence":"recorded","independent_donors_declared":true,
 "target":{"id":"new-phrase","group":"recording-session-A","wav":"target.wav","score":"target.score.json"},
 "donors":[{"id":"take-1","group":"recording-session-B","wav":"donor.wav","score":"donor.score.json"}]}
```

Nominal score may share timing with the target recording deliberately; no
recorded target pitch deviations, harmonic amplitudes, samples or residuals
may be supplied to donor-only transfer. Donor and target provenance groups
must differ; duplicate recording paths and decoded full-file signals rejected.
Declared provenance cannot prove absence of excerpts/derived recordings.
Target ≤15 s, ≤32 notes, ≤2 s per note; donors within one octave. Use held-out
notes/phrases, and do not adjust candidate settings after hearing target until
this run is recorded. A new tuning/algorithm is a separate experiment.

A: target recording. B: harmonic resynthesis of A (representation control).
C: nearest-pitch donor harmonic trajectories; absolute target f0 times donor
relative frequency, normalized note-time warp (including vibrato-rate warp),
4 ms fades at each note edge, continuous oscillator phase. This is a baseline
transfer, not learned articulation or a physical instrument. Donor amplitude
contours are not adjusted to target. D: same donor selection, windowed-sinc
speed conversion, no looping; coverage recorded, if source ends early fade/zero.
E: native PH7 rigid bridge-force pickup, 32 intervals, 96 kHz, weakening law,
`.3 .15 .3 .01`, 2:1 lowpass/decimation and 20 Hz DC blocker; isolated notes
(reset per note), fixed hold gesture, no tuning correction or calibrated body.
E is a mechanical control, not an acoustically matched best violin model.

C trajectory and raw WAV are created and hashed before decoding target WAV.
The shared listening gain depends on the five rendered signals by design;
this is not used in raw C. B and C render through Rust, D in Python, E through
native bow-lab. All clips share the nominal score timeline and duration.
Blind copies are float32 WAV, randomized names, common RMS target ≤0.1 FS with
peak ≤0.90 FS, constant gain only (not LUFS matching). Raw variants, mapping,
input manifest, hashes, guided pitch diagnostics and B/C harmonic-shape
Hellinger distance / motion summaries are in `private/`. Those diagnostics
are descriptive, not acceptance thresholds for naturalness. B/C pitch metrics
are controls; D/E are guided audio estimates (bounds saturation possible).
`verify --recompute` recreates C trajectory from donor inputs and score; verifies
file hashes, decoded samples, gain-only correspondence, provenance metadata,
non-silence, duration, peaks, common RMS, duplicate exact signals. Not a signed
tamper-proof experiment; no proof of absence of all leakage or phase fidelity.

Listen only to `blind/clip-*.wav`. Fill `ratings.csv` (1–5 separately for
naturalness, violin identity, bow motion, preference; notes with timestamps).
Do not open `private/` until done. Then:

```
python3 -B tools/physics/transfer_performance.py reveal "$OUT"
```

Reveal requires all ratings, then generates `revealed.json`; does not label a
winner automatically. Interpretation: if B itself is unconvincing, C vs B
cannot establish the transfer limit. If B sounds convincing and C does not,
inspect donor timing, harmonic dynamics, pitch and note-boundary discontinuities.
If C approaches B and both approach A, transfer is promising for PH9-B, not
proof of generalization. D provides a sampler comparison; E localizes a
physical baseline with known observation differences. Repeat on a fresh
recording before claiming generality. RMS mismatch in perceived loudness may
still bias preference; report it. Do not conflate identity with preference.

Return `private/report.json`, `private/C-frozen.json`, `private/input-manifest.json`,
`ratings.csv`, `revealed.json`, optionally `B.json` / `C.json` and listening notes.
Audio can be omitted from return archive if size is problematic; waveform
reverification then requires original files on your machine.

## Qualification

```
python3 -B tools/physics/check_spectral.py
```

Default includes Rust/Python waveform agreement, analytic sine/chirp, redundant
knot continuity, carrier above Nyquist, invalid data, known synthetic spectrum,
modification invariants, full five-way synthetic transfer with native E,
raw/listening correspondence, target replacement (C invariant), duplicate input,
corrupted clip and premature reveal rejection. `--oracle-self-test` runs only
Python reference, omits E, cannot generate real listening evidence.
Synthetic fixture usage (output paths must not already exist):

```
python3 -B tools/physics/transfer_performance.py fixture /tmp/ph9a-inputs
python3 -B tools/physics/transfer_performance.py prepare /tmp/ph9a-inputs/manifest.json /tmp/ph9a-run
```

This is a test of the pipeline, not a violin listening test. Native Rust,
real-recording extraction, transfer and physical validation are separate.

## PH9-B1 follow-up

[Transfer qualification](transfer-qualification.md) isolates loss of perceived
naturalness in the donor transfer pipeline and generates longer listening WAVs
with built-in repetitions. The historical A–E workflow remains unchanged.
