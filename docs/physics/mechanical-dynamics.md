# PH2 — Mechanical dynamics (reference / synthetic)

Basis: PH0 K00/K01/K03/K09, M02/M03, L04 and the proposed Duffing amplitude
experiment. Read [PH1 contract](contract.md) first. PH2 adds fixed-coordinate
mechanical dynamics, not a new musical instrument. P0–P6 and PH1 are preserved.
All parameters are SI, time in seconds, positive input work into the subsystem.

## Linear translational coordinates and modal bank

P: N=1..32 grounded translational coordinates, diagonal positive masses,
positive grounded stiffness, nonnegative grounded damping, pair springs and
viscous dampers with nonnegative coefficients. Each pair contributes
`k*(e_a-e_b)*(e_a-e_b)^T` and likewise for damping. Repeated links add. The
result is SPD M,K and PSD C. Rigid body modes, full non-diagonal mass,
constraints, changing geometry, parameter work and nonlinear links are not
supported yet. Ground stiffness is a physical assumption, not a trick to
eliminate rigid modes in an arbitrary imported system.

M: M q'' + C q' + K q = f, with explicit IC, held force vector per step.
H = (v^T M v + q^T K q)/2, Hdot = f^T v - v^T C v. Shared links act
simultaneously and bidirectionally; general damping within this topology
retains cross terms. This is a monolithic mechanical model, not a general
coupled port graph (PH4).

D: implicit midpoint. h=dt/2, A=M+h*C+h²*K, solve once-factorized SPD A:

```
u = A^-1 (M*v + h*(f-K*q))
q1=q+dt*u; v1=2*u-v
W=dt*f^T*u; D=dt*u^T*C*u
```

Multiplying the discrete momentum equation by u gives the quadratic energy
identity. Loss/storage computed as sums of nonnegative ground and link
contributions. No damping diagonalization. Resolution policy:
`dt*sqrt(||M^-1 K||inf)<=.25` and `dt*||M^-1 C||inf<=.25`; conservative
upper bounds on eigenvalues, not error guarantees. Fixed positive bounds on
each coordinate/velocity/force are checked at step endpoints. Extreme f64
scales/ill-conditioning are outside the tested domain. Failed step is atomic.

I: `mechanics::Model<N>`; `Coordinate::mode(mass,hz,damping_ratio)` constructs
peak-normalized modal coordinates using k=m*omega², c=2*m*omega*zeta. A
modal bank is `Model` with no links and externally supplied modal parameters;
there is no automatic extraction of arbitrary measured modes or eigenvectors
in PH2. The direct dense model is O(N²) per step, O(N³) preparation. No realtime
performance claim. For general ports with shape weights B use f=B*F and
observe B^T*v; both use the same dimensionless weights for collocation.

C: observe q,v only. `admittance(hz,input,output)` computes the continuous
complex velocity/force response for one input/output shape pair,

```
Y(w)=i*w * output^T (K-w²*M+i*w*C)^-1 input
```

with exp(+i*w*t). This is not the digital timestep's FRF. DC returns zero
velocity for a nonsingular static system. The real block representation is
solved offline by partial pivoting, with a relative pivot guard (1e-12 of
max coefficient). Singular or poorly scaled cases reject rather than adding
fictitious damping. Driving-point real part >=0 for passive system; cross
real parts can be negative; reciprocity Y_ij=Y_ji. A one-port nonzero Y can
be inverted to Z=1/Y; matrix port impedance is a different inverse problem.
Observation and calibration of actual bodies remain later work.

## Hardening Duffing

P/M: one translational coordinate with quartic potential. `alpha>=0` in
N/m³, m,k>0 and b>=0; `m*q''+b*q'+k*q+alpha*q³=F`. No softening, collision,
friction or hysteresis. `H=m*v²/2+k*q²/2+alpha*q^4/4`.

D: midpoint velocity u, q1=q+dt*u. Discrete gradient (no division by q1-q):

```
g=(q+q1)*(k/2+alpha*(q²+q1²)/4)
r(u)=2*m*(u-v)/dt+b*u+g-F
```

`g*(q1-q)=V(q1)-V(q)`. r strictly increasing for the declared parameters.
Bracket by both endpoint displacement and velocity bounds. Bisection <=96
iterations; verify force residual <=1e-12*scale+1e-14 N, where scale sums the
absolute force terms including `2*m*(|u|+|v|)/dt` (subtraction roundoff).
Reject absent root, nonfinite terms or inadmissible state; no projection.
The work identity uses W=dt*F*u and D=dt*b*u². Tangent stiffness guard uses
`k+3*alpha*q_max²` and the PH1 .25 resolution policy; not an accuracy proof.
`alpha=0` recovers PH1 within roundoff. The local weak-nonlinearity backbone
omega≈omega0*(1+3*alpha*A²/(8*k)) is not used at larger amplitudes; compare
against refined independent integration instead.

## Qualification

```
python3 -B tools/physics/check_physics.py
python3 -B tools/physics/check_mechanics.py
cargo run --locked -q -p mcore-physics --bin mechanics-lab -- coupled 0.001 1000 0.01 0
cargo run --locked -q -p mcore-physics --bin mechanics-lab -- duffing 0.0005 2000 0.025 0
cargo run --locked -q -p mcore-physics --bin mechanics-lab -- frf-coupled 5.123
```

Fixtures in the lab driver/checker are synthetic, not measured instruments.
`coupled` matches L04 M=diag(.02,.04), K=diag(20,35)+12*bb^T,
C=.03*bb^T, b=[1,-1], initial q=[.01,0], v=0. Force acts on first coordinate.
`modal` uses 4,7,12.3 Hz (m=.02,.04,.01; ratios=.03,.04,.02), same force
on all coordinates. `duffing`, `duffing-damped`, `duffing-linear` use
m=.02, k=20, alpha=20000 or 0, b=0 or .04. CLI envelope .05m,10m/s,10N.
Trace includes step, seconds, each q/v, total energy, interval work/loss,
parameter work, residual. A failed experiment can produce a partial CSV;
nonzero exit invalidates it. FRF CSV uses input/output indices and real/imag.

Native gate: 12 trajectories, dt refinement (.002,.001,.0005), independent
RK4 at dt/8 and dt/16 with reference refinement guard, L04 q error <5e-5m
at .001s, second-order convergence >1.9, separate force/momentum/kinematics
and cumulative energy checks (<1e-9 relative), nonzero driven/damped cases,
rest, hardening (period at .025m <.95 of period at .01m), PH1 degeneration,
18 FRF cases compared with analytic complex inverse, reciprocity and
passivity, deterministic replay, deliberate corrupted work and invalid
inputs. Rust tests cover atomic boundary rejection, invalid links, singular
FRF and weighted modal ports. Thresholds belong to these fixtures, not
arbitrary parameter configurations. `--oracle-self-test` tests only the
harness via Python elimination/Newton transcription; cannot qualify Rust.
Stdlib only; report JSON stdout, source and trace SHA256.

Next: PH3 distributed strings/bars. Preserve PH1/PH2 solvers as reference
models and do not substitute a modal bank for local distributed contact
without proving adequate port transfer. PH4 adds separate model coupling.
