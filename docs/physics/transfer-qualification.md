# PH9-B1 — Spectral Transfer Qualification

Base PH9-A accepted at `2759303`. This is an offline diagnostic patch; no
change to Rust, DSL, PH7 contact law, harmonic count (26), or PH9-A transfer.
PH9-B2 is intentionally deferred until the loss of perceived naturalness has
been localized. No claim of acoustic validation is made.

## Evidence and question

PH8-R: resynthesis of a known performance with 16/26 evolving harmonics was
promising; static harmonic profiles or fixed pitch sounded less natural in
that experiment. PH9-A Transfer of Performance, one listener, one phrase:

| Variant | Naturalness | Violin identity | Bow motion | Preference |
| --- | ---: | ---: | ---: | ---: |
| A recorded target | 4 | 5 | 4 | 5 |
| B target reconstruction | 3 | 4 | 3 | 3 |
| C donor-only transfer | 1 | 2 | 2 | 3 |
| D donor sample playback | 3 | 4 | 2 | 3 |
| E PH7 bridge observation | 1 | 1 | 1 | 2 |

Listener described C as eight-bit suitable for an indie game and suspected
room/reverb helped A. Source: `revealed.json` from the prior blind test.
No private trajectories/raw audio supplied for that test, so no cause has
been established. Comparison B/C changes source as well as mapping; C/D
changes several processing steps. PH9-B1 isolates these steps on one donor.

## Experimental matrix (do not read until after listening if self-administering)

All note variants originate in the same selected donor. Longest eligible
note of 0.4–2.5 s selected (then closest to A4, then stable ID); optional
`--donor-id` / `--note-index` select a different donor. Score-guided analysis
is the PH9-A extractor applied to the isolated donor note. No extra harmonics.

| ID | Intervention |
| --- | --- |
| N0 | Donor waveform, no pitch/time transformation |
| N1 | Direct PH9-A harmonic reconstruction |
| N2 | PH9-A transfer to identical nominal pitch/duration (includes extra gate fade) |
| N3 | N2 with +37 cents only |
| N4 | N2 with duration compressed to 70%, normal time warp |
| N5 | N4 with +37 cents only |
| N6 | N4 amplitudes unchanged, f0 sampled at a centered 1:1 donor clock |
| P0 | PH9-A donor sampler on target score |
| P1 | PH9-A donor spectral transfer on the same target score and donor mapping |

N0/N1 tests the representation pipeline (not separately its pitch estimator,
windowing, fixed harmonic phases, lack of residual, and room). N1/N2 tests
identity transfer and extra edge treatment. N2/N3 and N4/N5 test the effect of
pitch transposition at fixed duration. N2/N4 and N3/N5 test normalized time
warping, with duration itself necessarily changed. N4/N6 isolates f0 clock
mapping at fixed duration and identical harmonic amplitudes; N6 crops donor
pitch history rather than decomposing vibrato from intonation. It cannot
prove that preserving vibrato rate alone causes improvement. P0/P1 checks
whether the difference survives a musical phrase. A phrase comparison is
not a pure continuity ablation; sample coverage and phase also differ.
If N1 is already unnatural, investigate representation before articulation.
If N1/N2 are good but N3–N6 are not, focus on transformation. If isolated
notes survive while P1 fails, examine actual note selection, donor coverage,
boundaries and phrase-level dynamics. N0 and P0 retain recorded acoustics;
resynthesis may not. No reverb is added to any clip. A dry control or
controlled impulse response experiment is a separate next step.

## Listening protocol

New PH listening tests should supply >=2 seconds of useful material per
clip, preferably longer uninterrupted phrases, with repetitions in the WAV
itself when isolated notes are short (do not rely on player repeat).
B1 uses common slot length within each group, >=250 ms between repetitions,
>=4 s total clip length, and >=2 s active material by an operational proxy:
10 ms RMS blocks >=1% of the maximum block RMS of that clip. Repetitions
are counted as useful listening time, not independent observations. This
proxy does not certify human audibility. All variants receive the same
short boundary taper per copy. The number of repeats is the same within
a group; active RMS (not full-file RMS or LUFS) is matched within each group
with a constant scalar, lowered uniformly if required to keep peaks <=.90.
Pitch/time manipulations are intentional; assess timbre and gesture rather
than score fidelity. No arbitrary delay or silence used to satisfy the active
threshold. Files are randomized separately by group. Identical decoded
signals, if any, are reported, not treated as independent evidence.

## Run

Use the original PH9-A input manifest (48 kHz mono WAV and score files).
No target audio is decoded by this experiment. The existing PH9-A manifest
loader still requires the target path to exist. It uses the nominal score
for P0/P1 and donor waveforms/annotations for all variants.

```sh
IN="$HOME/MCORE-experiments/ph9a-inputs/manifest.json"
OUT="$HOME/MCORE-experiments/ph9b1"
python3 -B tools/physics/transfer_qualification.py prepare "$IN" "$OUT"
python3 -B tools/physics/transfer_qualification.py verify "$OUT" --manifest "$IN" --recompute
```

If the PH9-A inputs have been lost, use the original audio-containing Astra
archive with `import_ph8_transfer.py`. `--count 16` selects a longer passage
if available, while keeping the existing default first note 24. Reusing the
previous manifest is preferable for direct comparison with the earlier test.
Output directories must not already exist. No new packages required for B1.

Listen only to `blind/note-*.wav`, then `blind/phrase-*.wav`. Rate each 1–5
on naturalness, violin identity, bow motion, preference; use `notes` for
specific defects, time positions and uncertainty. Rate before opening
`private/`. Repeat files internally as generated, no player loop required.

```sh
python3 -B tools/physics/transfer_qualification.py reveal "$OUT"
```

Return `ratings.csv`, `revealed.json`, `private/report.json`,
`private/key.json`, and `private/*.json` trajectories. WAV/TSV may be omitted
from return bundle; full waveform re-verification then needs local originals.
Unicode notes are written directly in UTF-8. No automatic naturalness verdict.

`verify` checks duration, active-frame proxy, clip and raw hashes, normalized
waveform correspondence, active RMS, peaks, exact regenerated loop plan,
trajectory hashes and duplicate signals; `--recompute` rebuilds trajectories
and raw donor/sampler inputs from the manifest. This is an integrity check,
not a signed proof of provenance. Native waveform agreement is separately
checked in the synthetic acceptance suite. `--reference-only` explicitly
uses Python rather than Rust and is not default acceptance.

```sh
python3 -B tools/physics/check_transfer_qualification.py
```

The synthetic check qualifies transformation invariants, duration/activity,
blind export, unchanged results with invalid target audio, corruption and
premature reveal rejection, UTF-8 notes, and native/Python resynthesis
agreement (unless `--oracle-self-test`). Real listening is a separate task.
