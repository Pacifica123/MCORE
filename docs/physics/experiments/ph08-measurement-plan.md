# PH8 experiment registry — acquisition and PH9 handoff

Baseline: PH6 observations (`ph06-observations.md`), PH7 accepted native qualification; no Helmholtz claim. PH0 `evidence/data.md` defines source leads and acquisition requirements. All external records below remain OPEN until bytes, rights, schema, channel calibration and provenance verified. No source was fetched or redistributed in PH8.

| Lead | Intended channel / use | Limit |
|---|---|---|
| CNSM DOI 10.5281/zenodo.18696785; github.com/hugo-paugesteros/CNSM-dataset | bridge admittance, motion capture, audio (PH0 source lead) | license, bytes, actual channel coverage unverified; check force/velocity sync, protocol compatibility |
| UNSW https://phys.unsw.edu.au/jw/violinarticulation.html | articulation recordings/oscillograms; listening baseline | audio alone, no verified force/velocity, rights to verify |
| University of Iowa MIS; NSynth | isolated notes, audio feature comparison | no physical identification from audio alone; verify exact permissions |
| Euphonics / NESS | mechanism hypotheses / independent numerical candidate | not a replacement for physical measurement; pin implementation version and rights |
| Kreutzer-Op47-recorded, existing PH6 project | constant perceptual reference, identical piano/time | sampled arco, not collé/spiccato measurements; one listener's preference |

Acquisition priority: (1) controlled low-amplitude mechanical force/velocity FRF with calibrated absolute gains and repeatable ports, (2) friction rig with normal/tangential force, relative velocity, independently classified stick/slip, both directions, varied loading and same speed with different history, (3) articulation recordings with time-synchronized gestures, separate calibrated observation channels if possible. If only audio available, run audio features and listening, leave parameter identification OPEN. Actual impact FRF or MIMO format requires a new qualified import protocol, not conversion into fictitious steady-state repeats.

| ID | Controlled design | Predeclared prediction / discriminator | Status |
|---|---|---|---|
| B01 | constant speed bow, force and position sweep; 2+ spatial/temporal resolutions | native bridge/contact diagnostics: slip interval vs period, energy, duration threshold sensitivity, no grid artifact | PH7/8 synthetic infrastructure, physical OPEN |
| B02 | single continuous tasto→ponticello→tasto on same note/state | middle of transition, contact trajectories vs legacy/crossfade and continuous recording; audio windows before/during/after | OPEN |
| B03 | four contacts, two tempi, same physical string; actual spiccato, one repeated sample, alternating takes, continuous recorded series | attack/release durations and residual ringing between events, time alignment; isolate rebound vs reset | prescribed gate diagnostics available; real rebound OPEN |
| B04 | same pitch/level: true collé, ordinary arco mix, physical candidate | capture and release windows; measured normal and tangential motion distinguish contact law vs prescribed trajectory | OPEN |
| B05 | same phrase, randomized blind order and declared level matching | separate timbre, gesture continuity, musical naturalness; raw and listening copies | OPEN |
| B06 | same 61.44 s Kreutzer segment, same accompaniment/time | blind preference and separate scores at registered control points; recorded baseline unchanged | OPEN |
| B07 | single string microtonal slide with known finger/bow trajectory | continuity, pitch error and parameter work; not a retriggered virtual string | OPEN |

Use independent sessions/gestures/instruments as groups; never split adjacent windows across training and holdout. Store raw recordings, calibrated signals, exclusion reasons, clock offsets, references, tool revision, hashes, settings, repeat variation. Freeze metrics before holdout. If residuals change on refinement, investigate numerical solution; if sensor/gain uncertainty dominates, recalibrate; if rank deficient, vary controls; if rival model changes validation error but cannot predict independent experiment, reject it. Only after numerical/observation checks and reproducible discrepancy outside measured uncertainty consider a missing mechanism. A changing friction law under identical instantaneous r,N but different histories motivates thermal/elasto-plastic contact hypotheses; a normal-force rebound trace motivates normal dynamic state. Do not promote these hypotheses from subjective reports alone.

PH9 remains blocked for *measured* qualification until required data exist. Synthetic solver and listening experiments can proceed with explicit status. Neither PH8 fit success nor pleasing sound establishes physical identity.
