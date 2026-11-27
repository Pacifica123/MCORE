# MCORE Physics — PH1 contract

Status: experimental, offline reference infrastructure. No new audible instrument.
Basis: PH0_COURSE v1.0, BOOT, K00, K01, K03, K09, L01. L01 uses a centered
second-difference scheme; PH1 uses implicit midpoint on displacement/velocity
and retains the analytical solution, convergence gate and Euler adversary.

## Invariants

| ID | Requirement | PH1 scope |
|---|---|---|
| PH-I01 | Musical event is a control request, not physical state | No musical dependency |
| PH-I02 | Continuous Hz / ratios; no privileged temperament | No pitch mapping yet |
| PH-I03 | State exists independently of gate | Explicit init, step and observe |
| PH-I04 | Physical interaction has an energy balance | One force port |
| PH-I05 | Reject invalid/nonfinite trajectories, never clip them | Trial step, atomic commit |
| PH-I06 | Separate observation from mechanism | Displacement/velocity observation |
| PH-I07 | Verification precedes calibration | Analytic and convergence gates |
| PH-I08 | Spectral resemblance is not physical identity | No realism claim |
| PH-I09 | Preserve reference solver when optimizing | f64 midpoint reference |
| PH-I10 | Complexity requires discriminating evidence | One linear mechanism |
| PH-I11 | Explicit model envelope | Validated config, dt, state and input |
| PH-I12 | Legacy DSP remains compatible | No changes to P0–P6 code |
| PH-I13 | Construct from mechanisms, not preset inheritance | Coupling deferred to PH4 |

Keep P (physical hypothesis), M (mathematical model), D (discretization), I
(implementation) and C (calibrated observation) separate. A numerical pass
cannot imply measured-instrument or perceptual validation. Time is seconds;
all quantities are SI. For frequency response use exp(+i omega t). Inputs and
initial conditions are explicit; deterministic models do not require an RNG.

A power port's effort and flow are oriented into the subsystem: mechanical
F [N] and v [m/s], acoustic p [Pa] and volume flow U [m³/s], rotational torque
[N m] and angular velocity [rad/s]. Power is signed; dissipative loss is
nonnegative. Ports currently provide typed power only; no graph, coupling,
constraint projection or general implicit interface is claimed.

For each discrete step:

```
residual = H_after - H_before - input_work + loss - parameter_work
```

Check both step defects and cumulative residual against declared scales.
Time-varying parameters require explicit parameter work and are not permitted
in the PH1 model. No hidden parameter changes or state resets. State outside
its operating envelope is an error, not a reason to clamp; failure does not
commit the trial state. Finite numeric residuals are reported, not universally
thresholded by the solver; experiment-specific tolerances gate acceptance.

## First model: ph1-oscillator-v1

P: one mass, ideal linear spring, viscous damper, prescribed external force.
M: m q'' + b q' + k q = F, state (q [m], v [m/s]). m>0, k>0, b>=0.
No spatial domain/boundary; initial conditions q0/v0. Force constant within
each step. H = (m v² + k q²)/2. No geometry, radiation, calibration or noise.

D: implicit midpoint with h=dt/2, fixed configuration, closed-form solve:

```
v_mid = (m*v + h*(F-k*q)) / (m+h*b+h*h*k)
q_next = q + dt*v_mid
v_next = 2*v_mid - v
W = dt*F*v_mid
D = dt*b*v_mid²
```

These updates satisfy the midpoint kinematics and dynamics; multiply the
momentum equation by v_mid to obtain H_next-H = W-D in exact arithmetic.
The midpoint scheme is second order for this smooth constant-force problem;
passivity is not a proof of phase accuracy. No root iterations are needed.
Resolution policy: omega0*dt <= 0.25 and (b/m)*dt <= 0.25; this is an accuracy
guard, not a universal stability or error bound. Positive finite state/force
bounds are user-supplied; the CLI uses |q|<=1 m, |v|<=100 m/s, |F|<=100 N.
Extreme floating-point scaling may be rejected; no all-finite-f64 guarantee.

I: `mcore-physics`, no dependencies, immutable Model, independent State,
finite newtyped SI values with model-specific domain checks. `step` returns a
StepReport only after successful trial validation. `observe` has no side
effects. A state may be explicitly reused with another prepared model; this
is a new experiment, not a supported parameter-change integration. C: ideal
identity measurement of q and v only, not an acoustic microphone or audio.

## Experiment and qualification

```
cargo run --locked -q -p mcore-physics --bin physics-lab -- oscillator 0.001 1000 0.02 0.04 20 0.01 0 0
python3 -B tools/physics/check_physics.py
```

The CSV row 0 represents initial state and zero work/loss. Later rows contain
end-of-step time/state/energy and work/loss/residual over the preceding step.
All values are SI, no normalization or audio resampling. Use shell redirection
outside the source tree for trace storage. The JSON qualification report
records cases, tolerances (in checker source), numeric results, source/trace
hashes, versions, platform and status. A nonzero exit is failure; partial CSV
from a failed experiment is not a valid result. The checker is stdlib-only.

L01 adaptation: m=.02 kg, b=.04 N s/m, k=20 N/m, q0=.01 m, v0=0, T=1 s,
dt={.004,.002,.001}s. Compare independently computed closed-form q and v;
require observed order >1.9 at both refinements, fine-grid displacement error
<3e-5 m and velocity error <1e-3 m/s. Other cases: conservative, forced with
both signs, critical/overdamped, rest, static equilibrium. Verify independent
storage, force work, damping loss, step momentum/kinematics, cumulative
relative energy balance <1e-9, deterministic re-run, forward Euler growth,
rejection of corrupt work and invalid native CLI inputs. Rust unit tests also
check atomic rejection. All thresholds apply to these synthetic experiments,
not arbitrary settings. No physical measurements or listening tests supplied.

`--oracle-self-test` runs a separate Python 2x2 midpoint transcription through
the checker; it verifies the harness only, cannot certify native code, and
is deliberately NOT used for CI/devctl acceptance.

## Next

PH2: [Mechanical dynamics](mechanical-dynamics.md) extends this contract
with linked coordinates, modal banks, complex admittance and Duffing. The
PH1 oscillator remains unchanged. No generic solver trait is introduced.
PH3: [distributed vibrations](distributed-vibrations.md) adds an independent
FDTD reference for uniform strings and pinned bars. PH4: [physical coupling](physical-coupling.md) implements a passive two-way
compliant link and radiation/observation separation. PH5: instrument runtime integration.
