# PH8 — Measurement & Identification Laboratory

PH8 is an offline, standard-library Python lab. PH1–PH7 Rust solvers, DSL and runtime remain unchanged. Numerical qualification is not physical validation. Source: PH0 K07/K08/K09/K10, L06/L07s; PH6 observations and PH7 force-history replay. No third-party measurement files or licenses are bundled. See `experiments/ph08-measurement-plan.md` for the next actual experiments.

## Workflow

1. Declare experiment, input/observation channels, calibration/clock/geometry, independent group IDs, thresholds, raw files and SHA256 **before** fitting. No gain normalization or sample splitting from a single recording. The lab checks declared group boundaries and file identity, not the truth of the metadata.
2. Verify solver convergence and passivity independently (PH1–PH7). Do not use fitting to absorb numerical defects or missing sensor calibration.
3. Estimate FRF and uncertainty; inspect omitted bins, local sensitivity rank, multi-start alternatives, mass profile, residuals. Train only on train records. Select/reject using validation. Frozen report binds parameters to manifest SHA256 (manifest binds raw file hashes).
4. Final test uses frozen parameters without refitting. The CLI does not enforce one-time access; after test-informed development retire the old test and acquire an independent one. Reports are plain JSON, not signed attestations. Store externally with raw sources and version/commands.
5. Separate numerical, measured-prediction, structural and perceptual claims. A passing test remains `physical_validation: NOT_ESTABLISHED` until external evidence and the relevant operating envelope are independently established.

### Reproducible starting example

```sh
python3 -B tools/physics/check_identification.py --oracle-self-test --keep-fixture /tmp/ph8-fixture
python3 -B tools/physics/identification.py frf /tmp/ph8-fixture/good/dataset.json --split train
python3 -B tools/physics/identification.py fit /tmp/ph8-fixture/good/dataset.json --output /tmp/ph8-fit.json
python3 -B tools/physics/identification.py test /tmp/ph8-fixture/good/dataset.json /tmp/ph8-fit.json --output /tmp/ph8-test.json
python3 -B tools/physics/contact_identification.py fit /tmp/ph8-fixture/contact/weakening/dataset.json --output /tmp/ph8-contact-fit.json
python3 -B tools/physics/contact_identification.py test /tmp/ph8-fixture/contact/weakening/dataset.json /tmp/ph8-contact-fit.json --output /tmp/ph8-contact-test.json
```

`--keep-fixture` requires a new directory. The generated fixtures include synthetic training/validation/test data, a misspecified model, Coulomb/weakening controls, an uninformative plateau and a shifted held-out law. Do not use them as measurements of an instrument. Default `check_identification.py` also consumes native `mechanics-lab` and `bow-lab` exports; no silent Python fallback. `--oracle-self-test` is deliberately explicit and insufficient for native qualification.

## FRF ingestion contract (`ph8-v1`)

CSV: `time_s,force_N,velocity_m_s`, time starts at zero and has uniform common clock. All raw channels are calibrated SI, colocated or otherwise geometrically described. Only periodic steady-state records with complete integer cycles and a rectangular window are implemented, no transient/impact estimation. Remove transient by recording a pre-roll and retaining complete steady-state blocks; store raw original separately and document crop. Frequencies are integer DFT bins with 0 < k < N/2. Each independent measurement group has >=3 distinct complete repetitions at identical bins. A manifest can contain multiple groups per split. Sample rate/count common across all trials. Data and file paths relative to manifest. Example (use generated manifest for actual SHA256 and all 3 splits):

```json
{
  "schema":"ph8-v1", "evidence":"measured", "units":{"input":"N","output":"m/s"},
  "calibrated":true, "synchronized":true, "source":"acquisition/version/experiment identifier",
  "rights":"exact permitted use/license", "calibration":"sensor response/gain/loading record",
  "geometry":"sensor and force coordinates/orientation", "environment":"conditions and mounting", "clock":"trigger and drift calibration",
  "protocol":"periodic-steady-rectangular", "sample_rate_hz":48000, "samples":48000,
  "frf_sigma_floor":0.006, "input_rms_floor_N":0.0001, "min_coherence":0.97, "validation_wrms_limit":3.0,
  "trials":[{"id":"example-a","group":"session-A","split":"train","path":"a.csv","sha256":"REPLACE_WITH_ACTUAL_HASH","bins":[100,200,300,400],"clipped":false}]
}
```

Numbers above are example policy, **not universal measured tolerances**. `frf_sigma_floor` is in (m/s)/N, represents a regularization/noise floor, not an estimate from a single recording. `clipped:false` must be justified using original ADC metadata; the SI CSV cannot infer sensor saturation. `source`, `rights`, `calibration`, `geometry`, `environment`, `clock` are free-text references to detailed records (not proof). Retain input-noise and sensor bandwidth records. H1 assumes negligible input noise, independent output noise; no H2, EIV, transient/impact, MIMO or phase-alignment correction yet. Imported complex FRF can be represented through periodic force/velocity records only if their actual acquisition warrants this protocol; do not invent repetitions from a single measured FRF. Native bridge test uses **synthetic** records constructed from native complex outputs, explicitly not physical data.

At each bin: H1 = sum(Y U*) / sum(|U|²); coherence = |sum(Y U*)|² / (sum|U|² sum|Y|²). Delete-one-repeat jackknife yields covariance of Re/Im H1, regularized with floor² I. Null input and low coherence are reported as rejected, not silently passed. Fitting excludes rejected bins but a validation pass requires zero rejected bins in train/validation (test pass likewise). Cross-bin and between-trial dependence not modelled; weighted RMS is a diagnostic, not calibrated likelihood or confidence interval.

Single passive mode Y=iω/(k-mω²+iωb). Fit positive bounded m,b,k in log coordinates, ten deterministic starts, damped Gauss–Newton via reorthogonalized QR, finite-difference Jacobian and one-sided Jacobi singular values. Report local heuristic rank, refinement of FD step, all start outcomes and evaluation counts, one-dimensional mass cost profile (not CI). Rank threshold max(1,1e-7*smax) in weighted log coordinates; application-specific resolution must be declared independently. Finite parameter bounds are a model domain, not universally valid. No general multi-mode identification or optimization of nonlinear dynamical solver yet. Full local rank does not establish global uniqueness. Free response invariant under common scaling m,b,k; unknown absolute observation gain restores ambiguity even under forced measurements. Do not infer mass from audio-only data.

## Conditional contact law (`ph8-contact-v1`)

Separate `contact_identification.py` accepts CSV `time_s,mode,normal_N,force_N,relative_m_s`. Modes: 0 detached, 1 stick, 2 slip; force sign into string, relative speed bow minus string. Time monotonic in each record. Measured mode classification must come from independent measurement/protocol, not from the law being fitted. The same split/provenance/hash rules apply, but repeats are recommended rather than enforced, and no frequency bins required. Inspect generated `contact/weakening/dataset.json` for complete schema and tolerances. Coefficient residual `(sign(r)*F/N - mu(|r|))/sigma_mu`; `sigma_mu` is declared dimensionless uncertainty/scale. Low load and low slip speed exclusions counted, stick-bound, detached force and stick-speed violations separately counted. No fitting to audio, no inference of unknown bow force from sound.

Compare Coulomb and bounded piecewise-linear velocity weakening. For each candidate transition speed solve constrained two-parameter linear LS (0<=mu_d<=mu_s<=1), 101 log-spaced speeds plus local grid refinement; store profile and local rank. Weakening requires transition coverage, rank 3, interior physical parameters and declared minimum validation improvement over Coulomb. Otherwise accept Coulomb only if its held-out errors and contact inequalities pass; or reject both. A plateau can establish only a locally constant coefficient, not global Coulomb behavior. These are **conditional** force-law predictions given measured relative speed/normal force/mode; not an autonomous trajectory or proof of the mechanism producing a violin tone. Temporal correlation, sensor uncertainty in r and N, hysteresis, transition histories and normal bow mechanics are not solved by this lab. PH9 must still demonstrate autonomous regime stability with the PH7 solver and compare rival stateful mechanisms if supported by data.

## Trace and audio diagnostics

```sh
cargo run --release --locked -q -p mcore-physics --bin bow-lab -- rigid 48 0.0000236742424242424 4500 .3 .15 .3 .01 220 hold > /tmp/ph8-bow.csv
python3 -B tools/physics/identification.py bow /tmp/ph8-bow.csv --f0 220 --min-episode-us 50
python3 -B tools/physics/identification.py audio /tmp/ph7-listening/03-sweep.wav --window 0 .10 --window .4 .6 --window 1.0 1.2
```

Bow CSV is PH7 native format; reports raw contiguous contact episodes, retained slip episodes after duration threshold, spacing in reference periods, stick fraction, late bridge AC RMS. Repeat analysis with multiple duration thresholds and grid/step resolutions; no automatic Helmholtz classification. A prescribed contact release is not rebound. For audio: RIFF PCM16/24/32 or IEEE float32, non-extensible header, channel selected explicitly, no gain or timing change. Float values beyond full scale reported (not necessarily clipped); PCM rail counts flag potential clipping. Windows report RMS, peak, crest, Hann one-sided averaged power spectrum centroid and >=2 kHz power fraction (up to 1024 samples, 50% overlap, partial final frame omitted); compare common sample rates, windows, observation chain. Short (<16 sample) spectral windows unavailable. No LUFS or perceptual naturalness metric, pitch tracker or automatic alignment. Audio-only data can never enter the physical fit. FLAC and other formats need lossless external conversion with provenance.

## Acceptance and unresolved scope

`check_identification.py`: independent analytic forced oscillator recovery, held-out prediction, free-scale and unknown-gain ambiguity, wrong structure despite low training error, time reversal magnitude ambiguity, negative metadata/holdout controls, input null/low coherence, conditional contact model discrimination, raw audio scale/FFT and bow episode checks; native mode additionally imports PH2 complex modal response and PH7 trace. No Rust code changed. No real dataset acquired, no measured fit, no verified interval coverage, no general-purpose automatic causal diagnosis. Results and rejected models retained separately from sound quality claims.
