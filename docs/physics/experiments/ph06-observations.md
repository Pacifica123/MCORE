# PH6 empirical context and discrimination plan

Source: author + Astra, `структурированные_заметки.md`, sessions 27–28 November 2026, MCORE `89f499a` after PH6. This is a distilled engineering record; original notes and recordings remain separate. The source has one listener and several different rendering methods. Do not relabel these observations as controlled physical or blinded perceptual evidence.

## Observations to retain

- Native PH6: “Шесть открытых” (19-EDO guitar) was singled out as lively. A/B at 138 Hz had identical initial RMS -33.5 dBFS for normal/tenuto; at 300–400 ms: -55.7/-42.2; at 600–700 ms: -82.1/-48.7. Keep that physical damping contrast as a regression target; it is not proof that the entire instrument is accurate.
- `Kreutzer-Op47-recorded` (VSCO 2 CE samples) is the current subjective one-minute reference. Identical 61.44 s score, piano and room with `Kreutzer-Op47-model` (legacy physical_voice + measured 24-harmonic profiles). The model escaped the “boat” sound but still sounded synthetic; matching spectral profiles alone was insufficient in that phrase. No individual causal contribution established. Control places: 0:00 chord, 0:19.48 piano entrance, 0:49.75 sustained G#5, 0:58.23 resolution B4.
- Six articulation sketches were produced outside native MCORE; no native WAV of those six was checked. Col legno battuto and pizzicato convincing before sample mix. Ordinary arco samples (not articulation-specific recordings) improved sul tasto especially and sul ponticello substantially; collé and spiccato remained weak. No proof of the cause. Never confuse the sketch's pizzicato with native PH6 guitar validation.
- Two unisons (24-EDO) sounded like a boat. The measured 7.4 Hz beating was consistent with the intended interval, but its causal role in the impression was not isolated. Rhythmic complexity alone did not solve realism.
- PH6 virtual string per pitch, fixed pluck point, mutually exclusive same-pitch gates; real finger movement on a vibrating string absent. Legacy sampler changes attack duration and recorded vibrato rate when pitch-shifted. Legacy bow_position controls harmonic weights, not a contact coordinate. Non-octave 13 equal divisions of a tritave rejected (MCL203), 1200-EDO rounded workaround <=0.5 cent, not genuine native support. Repeated per-note curves complicate authorship.

## Experiment registry (not completed)

| ID | Controlled contrast | Discriminator | Owner |
|---|---|---|---|
| B01 | Same sustained note: Coulomb vs weakening, no samples, same resonator and pickup | Onset, held-force fluctuation, stick/slip episodes, grid/time sensitivity | PH7 synthetic baseline; PH8/9 measured regime |
| B02 | Continuous tasto→ponticello→tasto, same state, position convention from bridge | Transition midpoint; compare real continuous recording, legacy automation, crossfade | PH7 moving point infrastructure; PH8/9 measured gesture |
| B03 | Four contact/release cycles at two tempos, state continuous vs intentional reset | Difference at second through fourth attacks; isolate single strike, repeated sample, alternate takes, recorded series | PH7 prescribed gates only; PH9 normal bow dynamics if justified |
| B04 | Same pitch and level: synthetic collé, arco mix, actual collé | Separate initial capture and release; measured controls | PH8/9 |
| B05 | Same short phrase, blind random order, level matched, no masking effects | Naturalness of timbre, gesture continuity, musical expression separately | PH9 |
| B06 | Revisit exact 61.44 s Kreutzer segment, identical accompaniment and time | Blind independent listeners and repeated trials, predeclared listening controls | PH9+ |
| B07 | Same string with continuous finger position, microtonal slide, bow direction and position | No reset, pitch and parameter work; compare measured gestures | PH9 / dedicated retuning solver |

For B03 PH7 may prove a reset changes the response, not that the observed spiccato deficit is caused by resetting. Real rebound requires normal bow mass/compliance, separation/contact and potentially torsion, and cannot be called implemented by a prescribed normal-load gate. Collé requires capture and release; articulation names must not stand in for contact dynamics. When measurements are unavailable report OPEN. Holdout data must be gesture-level, not adjacent audio slices. PH8 should prioritize actual collé/spiccato/sul variants and recorded controls, not fit to a single ordinary arco spectrum.

Product backlog separate from bow physics: named gesture profiles with local overrides, non-octave tuning periods, independently controlled sample pitch/time, physically meaningful string identity. Keep legacy sampler and PH6 as baselines. Do not hide PH7 deficiencies via recorded samples or EQ.
