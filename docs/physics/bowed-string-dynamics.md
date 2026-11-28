# PH7 — Bowed String Dynamics (synthetic baseline)

PH0 K04/M10, K10 Tier 0, L03. Implements a mechanical excitation library and a native laboratory, not `builtin.violin()` or PH9. See [PH6 observations](experiments/ph06-observations.md) for the held-out musical questions and limits of evidence.

## Model and domain

At each centered PH3 time interval use a prescribed transverse bow speed vb [m/s], a prescribed normal load N [N], and a point a [m] measured from the left end. `bowed::Model` retains the two string layers and (optional) PH4 body state across changes of control, contact release and reattachment. No implicit resets. Position can vary per step; interpolation weights for observation and spreading are adjoint. Position must have positive mobility. Zero normal load detaches without removing stored energy. Longitudinal actuator work, normal inertia, friction temperature, hair width, torsion, two polarizations and finger contact are not represented. `bow-lab` uses pinned flexible strings, with an optional interior compliant link to one illustrative body mode (not a realistic bridge geometry).

### Same-step response

v = v0 + Y F, r = vb-v. In a rigid string case the PH3 discrete mobility is used. For loaded case let cross = Y(bridge,bow), reverse = Y(bow,bridge), z=c+dt*k/2, load=1+Yb*R, den=1+z*(Ys+Yb/load), link force F_link = F0 + z*cross/den * F. Then v0 = v_bow_free - reverse*F0 and Y=Y_bow-reverse*cross*z/den. Cross responses are computed algebraically without applying trial unit forces subject to operating envelope. PH4 is stepped once after contact solution; actual centered velocity is recomputed from half-position differences and checked. Body radiation remains phenomenological.

### Contact candidates

A: exact Coulomb, mu_s=mu_d, stick if |vb-v0|<=Y N mu_s; otherwise saturated friction. B: piecewise linear velocity weakening with mu_s>=mu_d>=0, transition speed u>0. On slip, |F|=N max(mu_d,mu_s-(mu_s-mu_d)|r|/u); sign(F)=sign(r). Unique root is guaranteed within declared discrete domain 1-Y*N*(mu_s-mu_d)/u>=0.05. Else reject explicitly, including on attempted stick. For slip in weakening region, |r|=(|vb-v0|-Y N mu_s)/(1-Y N (mu_s-mu_d)/u); for saturated branch use dynamic friction. These are illustrative memoryless candidates, not a reproduction of measured rosin laws. The margin restricts the admissible solver step/controls, not a proof of continuous dynamics. Coulomb is the negative control for sustained fluctuations. Do not tune a thermal law to force a desired wave shape.

### Energy ledger

H includes PH3 discrete half-step energy and, if loaded, PH2 body + PH4 link energy. Wsrc=dt F vb, Wres=dt F v, Q=dt F(vb-v)>=0. Check Wsrc=Wres+Q and delta H=Wsrc-(Q+Dres) using measured candidate states. Only roundoff-negative Q may become zero; state is never clipped. Errors abort transaction, no mutation. No imposed phase oscillator, pitch generator, ADSR or sample playback.

## Verification

`python3 -B tools/physics/check_bow.py` runs native CSV cases, checks contact law, source work, nonnegative loss, energy closure, reference trajectory and long-window metrics. Python oracle uses a monolithic loaded matrix and bisection for relative speed, rather than Rust's Schur elimination and closed-form contact. Long weakening trajectories may diverge in phase due to sensitive contact transitions. PH7-r2 compares the first 128 autonomous steps (startup regression only), plus declared late RMS and independent per-step invariants; Coulomb is still compared over the full autonomous trace. For every case and every step, independently reconstruct the mechanical state by applying the recorded native force history to the Python equations. Before applying each recorded force, solve the contact from the reconstructed state and compare predicted force and mode (allow stick/slip label differences only within 1e-8 m/s of the switching boundary). Compare the full replayed trajectory, including velocities, bridge force, energy and loss, with native CSV. The original numeric comparison tolerance is unchanged. The replay does not replace independent contact or energy checks. Self-tests reject a mechanically consistent but wrong force history and a corrupted late mechanical observation. The optional floating-point sensitivity experiment changes the tension by one ULP and uses fsum to illustrate autonomous divergence; this is not a proof of the exact cause of any native mismatch. Raw slip entries/s are a diagnostic, **not** a physical episode detector. No regime convergence or Helmholtz acceptance is asserted. `--oracle-self-test` only qualifies the Python side. Rust unit tests include invalid/multiroot-envelope rejection, contact force law and atomic state preservation. Prior PH/P regressions are unchanged.

L03 controls: L=.33 m, mu=.0005 kg/m, f=220 Hz, beta=.12, normal .4 N, bow speed ramp to .1 m/s over 25 ms, sigma0=2/s, N=48/96, CFL=.75, ideal Coulomb. Long rival cases use CFL=.5 and sigma1=.01 m²/s, mu_d=.15 vs .3, transition .3 m/s. These were chosen as exploratory synthetic candidates, not measured instrument parameters. Short loaded sweep, two repeat tempos, and 19-EDO target frequency form additional cases. Grid refinement is deliberately reported separately for force RMS and raw contact switches.

## Run

```sh
cargo run --release --locked -q -p mcore-physics --bin bow-lab -- \
  rigid 48 0.000020833333333333333 57600 0.3 0.15 0.3 0.01 220 hold > /tmp/bow.csv
python3 -B tools/physics/check_bow.py
python3 -B tools/physics/render_bow_lab.py --output-dir /tmp/ph7-listening
```

Listening files are native mechanical pickup probes: left tension force T*w[1]/h (positive sign convention from string on left support), optional load changes motion; fixed 20 Hz DC blocker and one shared gain across files. Not calibrated pressure, no sample mix, no simulated room, no timbre enhancement. `time_s` denotes force evaluation time t_n; `bridge_N` is next-layer reaction proxy t_(n+1); energy is at t_n+dt/2. Same convention used throughout qualification. No claim of sound naturalness from these files; use actual recording and matched level for perceptual test later.

## Exit and next questions

PH7 accepts the contact + synthetic mechanism baseline, not a validated violin. Even if RMS persists and energy closes, multiple/raw slip transitions and mesh sensitivity may disqualify it as Helmholtz motion. PH8 acquisition and identification must precede choosing a more complex friction mechanism; PH9 must verify actual gestures, onset and regime maps, acoustic observation and listening. PH7 remains open for model qualification; do not call it a realistic violin or real bouncing bow. Full audio runtime integration waits for PH9.
