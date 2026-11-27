# PH3 — Distributed vibrations (reference, offline)

## Scope / P, M, D, I, C

PH0 K02 (M04/M05), K03, K09; synthetic L02 extension. One uniform transverse
polarization, constant material and geometry, small slope. The same PDE covers
flexible string (`EI=0, T>0`), stiff string (`EI>0, T>0`) and a simply supported
Euler–Bernoulli bar (`EI>0, T=0`). No body, contact friction, nonlinear tension,
moving boundary, 3D elasticity, or pressure radiation. Free and mixed endpoints
are implemented only for flexible strings; pinned stiff ends are simply
supported (`w=w_xx=0`), not clamped. Free-free flexible systems retain the rigid
translation mode. No fictitious stiffness. For bending, the usable frequency
band also depends on slenderness and material assumptions not checked by this
reduced model. The slope guard is not a complete physical validity test.

SI PDE:

```
mu w_tt = T w_xx - EI w_xxxx - 2 mu sigma0 w_t + 2 mu sigma1 w_txx + f
mu [kg/m], T [N], EI [N m^2], sigma0 [1/s], sigma1 [m^2/s], f [N/m]
```

N intervals, h=L/N, nodes 0..N, mass m_i=mu*h except endpoints mu*h/2.
Pinned nodes have zero displacement/velocity; free endpoints use half-cell
mass and doubled one-sided discrete Laplacian. Define A=-Dxx, self-adjoint
in the cell-mass inner product on active nodes; A^2 implements pinned bending.
For each edge, the elastic energy operator includes T/h; bending includes
EI*h times the squared interior second difference. For free flexible ends
zero external traction is natural; endpoint force can explicitly load a half
cell. There is no free-bending ghost-node approximation.

## Discretization

```
c2=T/mu; kappa2=EI/mu
u=(q_next-q_prev)/(2dt)
(I+dt*sigma0+dt*sigma1*A)u=(q-q_prev)/dt + dt/2*(F_i/m_i-(c2*A+kappa2*A^2)q)
q_next=q_prev+2dt*u
```

The left matrix is tridiagonal, weighted positive definite; prefactor it
once using Thomas elimination. Spatial loss is centered/implicit, not an
explicit extra stencil. Time and space are second order for smooth compatible
solutions; high-frequency numerical dispersion remains. For bounded slope
and validated scales, enforce the sufficient conservative stability margin
`c2*(dt/h)^2 + 4*kappa2*(dt/h^2)^2 <= 0.81`. This is not an accuracy bound.
The bending-dominated limit has dt proportional to h^2. Grid resolution
must be chosen for a target band independently from the eventual audio rate.
N=4..16384, finite SI values, positive length/density/dt, nonnegative
losses, positive displacement/velocity/force envelope and slope in (0,.25].
The solver may reject extreme floating-point scales. Scratch vectors are
allocated per step in this reference implementation: **not realtime-safe**.

Initial condition q_0,v_0 with compatible pinned endpoints: Taylor previous
layer q_-1=q_0-dt*v_0+dt^2*a_0/2, including initial force and both damping
terms. The forcing convention is F(t_n), not end-of-step F. A discontinuity
in force exactly at initialization can require a different startup model.
State is tied to an identical Config. Changing tension, grid or boundaries
requires a new experiment; PH3 does not claim energy-consistent retuning of a
running state. Step validates all candidate layers, velocities and the
ledger before committing state. No clipping, resets or fallback oscillator.

## Power and observation

A force at any x in [0,L] uses linear two-node weights b_i, with F_i=b_i*F.
Same weights sample the **centered** velocity u for input work. Multiple forces
superpose; sum of absolute requested forces is bounded. At a pinned node,
force is carried by the stationary support, doing zero work. We do not report
reaction force or permit support motion yet. The pickup API returns q(t_n)
and the backward half-step velocity; it is not the centered contact velocity
nor a microphone signal. PH4/PH7 must expose a jointly solved port mobility,
not insert a delayed feedback signal using this observation.

```
E(a,b) = sum_i m_i*((a_i-b_i)/dt)^2/2
       + T/(2h) sum_edges diff(a)*diff(b)
       + EI*h/2 sum_interior (A*a)*(A*b)
W = dt sum F_i*u_i
D = 2dt*sigma0 sum m_i*u_i^2 + 2dt*mu*sigma1/h sum_edges diff(u)^2
E(q_next,q)-E(q,q_prev) = W-D
```

The last term of E is used only with pinned bending. Energy is a discrete
half-step invariant (positive semidefinite for free rigid translation), not
instantaneous continuum energy. Parameter work is zero. Step rejects residual
above 1e-9 times `max(E_before+E_after+abs(W)+D,1e-24 J)`. This threshold is a
numerical guard, not physical validation.

## Pitch and dispersion

Pinned continuous mode k=j*pi/L, omega^2=c2*k^2+kappa2*k^4. Discrete eigenvalue
A_j=4 sin(k*h/2)^2/h^2, undamped numerical omega=2 asin(dt*sqrt(c2*A_j+
kappa2*A_j^2)/2)/dt. With damping, modal gamma=sigma0+sigma1*k^2 in the
continuum. `pinned_mode_frequency` returns undamped continuous/numerical
frequencies; no 12-EDO quantization. For a chosen positive fundamental f,
`tension_for_fundamental` solves T=mu*(2 L f)^2-EI*(pi/L)^2 and rejects T<=0.
This is a static pinned model design function, not an active pitch controller.

## Qualification

```
python3 -B tools/physics/check_strings.py
cargo run --locked -q -p mcore-physics --bin string-lab -- stiff 40 0.00008 350 3 0.001 0 0.313 0
```

CLI fixtures: flex, stiff, bar, damped, free, mixed, micro, pluck, pulse.
CSV includes complete current and previous layers plus observed pickup and
energy/work/loss. Row zero is initial state and zero work/loss; row n>0
reports the preceding step with force at t_(n-1). All values SI. Redirect
large traces outside the repository. The Python checker runs the Rust CLI
by default, with no NumPy dependency. It checks exact discrete mode recurrence,
continuous modal convergence, boundary values, state continuity, direct
momentum residual, independently recomputed storage/work/loss and cumulative
energy balance. 21 trajectories include three refinements each for flex/stiff/
bar, damped and free/mixed modes, zero mode, arbitrary 19-EDO fundamental,
local driving, plucked initial shape, free endpoint load and pinned-adjacent
load, and traveling pulse/reflection against the exact odd-periodic d'Alembert
solution. Determinism, corrupted work and negative CFL witness are checked.
Native mode also tests four invalid inputs; Rust unit tests check atomic
rejection, tuning, multiple forces and free rigid translation.

`--oracle-self-test` uses an independent Python next-displacement recurrence;
it does not run or certify Rust. Thresholds are for these synthetic tests.
L11 (comparison with digital waveguides), measured strings and listening tests
are deferred; DWG should be a separate optimized candidate, not a second
unqualified solver. PH4 next: two-way port coupling and independent observation.
