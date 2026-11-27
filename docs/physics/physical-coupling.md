# PH4 — Physical Coupling & Radiation

Status: synthetic numerical reference; not a measured violin, guitar or audio runtime.
Prerequisites PH1–PH3; PH0 K05/K06, K03, K09 and L04/L05 motivate the contract.

## Mechanism and clock

One PH3 string, one PH2 mechanical model with 1–32 coordinates, one compliant
point link. Physical time step must be identical. A spring/damper joins the
string interpolation point to the weighted body coordinate b^T q. Equal and
opposite forces use the transpose of the pickup interpolation/weights. A pinned
zero-mobility point is rejected. Stiff strings use an interior attachment; the
PH3 pinned end cannot move. Flexible strings can attach at a free endpoint.

FDTD storage is at t_n-dt/2 and its centered power velocity spans that time to
 t_n+dt/2. Body state starts at t_n-dt/2 and midpoint steps to t_n+dt/2.
Callers must initialize using this shared clock (or start both at rest).
Define gap g = B_s^T (w_n+w_(n-1))/2 - b^T q_body.
The interface force F acts on the body; the string receives -F.

```text
v_s = s0 - Ys F
v_b = b0 + Yb (F - R v_b)
g_next = g + dt (v_s - v_b)
F = k (g + g_next)/2 + c (v_s - v_b)
Z = c + dt*k/2; D = 1 + Yb*R
F = (k*g + Z*(s0-b0/D)) / (1 + Z*(Ys+Yb/D))
```

Here Ys,Yb are discrete positive driving-point mobilities from the *same*
step equations; not continuous FRFs and not delayed half-step pickups. Port
forces and observations use conjugate maps. This scalar Schur elimination is
exact for this linear compliant link. No rigid constraint, multipoint network
or nonlinear contact claimed. No new CFL restriction is asserted for other
schemes; PH3 stability limits still apply. No allocations bound claimed.

## Energy and radiation

H = H_string(discrete) + H_body + k*g^2/2. External work excludes the internal
link and radiation resistance. Link loss = dt*c*(v_s-v_b)^2. Radiation loss =
dt*R*v_b^2. Each step recomputes actual centered velocities from candidate
state, checks interface work and total balance, then commits both states or
neither. Reject nonfinite values, invalid topology, domain violations and
balance failure. Fixed parameters only.

R is a phenomenological constant mechanical radiation resistance, not a
frequency-dependent air model. Compact equivalent monopole observation is a
separate offline map Q=A_eff*v, p(r,t)=rho/(4*pi*r)*dQ/dt(t-r/c_sound).
Use SI, half-step finite differences and linear fractional delay, zero
prehistory. Only valid for a compact source in free space under declared
bandwidth/distance assumptions; no room, directional radiation, near-field
body model, measured transfer or automatic calibration. Pressure observation
does not feed back. R and A_eff are independent parameters; no equality between
radiated acoustic power and R losses is claimed. Physical matching is open.

## Qualification

`python3 -B tools/physics/check_coupling.py` invokes actual Rust CSV runs and
compares full state and work to an independently assembled dense simultaneous
linear-system solution. Recomputes energy and work from traces, tests uncoupled
limits, reciprocal transmission, radiation resistance backreaction, spring-only
and damper-only limits, flexible/stiff cases, stronger link, corrupted report,
determinism and invalid input. Three pressure witnesses test analytic discrete
sinusoidal derivative, integer/fractional propagation delay and inverse distance.
Native unit tests additionally check transactional failure and invalid ports.
`--oracle-self-test` is Python-only, never an acceptance substitute. Thresholds
are defined in checker source; synthetic cases only. PH1–PH3 and legacy tests
remain mandatory. No acoustic measurements or listening test. PH5 must add
instrument lifecycle and score/runtime integration; multi-string/multiport
coupling, continuous retuning, air dynamics and realtime allocation bounds are
future work. L05 full acoustic tube verification belongs to PH11.
