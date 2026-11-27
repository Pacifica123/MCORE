# PH6 — Plucked strings and shared body

Status: offline synthetic guitar-like reference, not a calibrated acoustic guitar.
PH0 K02/K04/K06, M09, proposed L08. PH5 `builtin.physics()` remains unchanged.

## Score contract

`instrument guitar = builtin.guitar()` creates one body per (track, instrument, bus).
Every distinct exact resolved Hz on that instance prepares a fixed virtual string at
score preparation, including strings first used later. All strings evolve together.
Global PH limit: 32 prepared resonators (PH5 and PH6 combined); 40–800 Hz, 44.1–96 kHz.
No rounding to MIDI. Repeated same pitch reuses the same string; concurrent same-pitch
notes on the same instance are rejected. Separate tracks have separate bodies.

Velocity scales the prescribed plectrum displacement, pressure_start/end interpolate
over its contact interval. Contact lasts min(3 ms, gate duration); accent scales
maximum displacement by 1.2. Normal and accent damp after gate; staccato uses the
existing 55% gate shortening, then damps. Tenuto leaves the string freely ringing.
Unplayed strings remain free and may vibrate sympathetically. A later gate lifts
its damper. Gate delay/trim work as in PH5. Nonzero note pan, string_id, gesture
lanes and legato are rejected; use mixer pan. No fret/contact reassignment or
continuous retuning yet. Not a literal six-string guitar: the demo uses six virtual
strings, while other scores may prepare more. Offline only, no hot-reload transfer.

## Model and units

40 intervals, pinned/pinned transverse PH3 stiff string; L=0.65 m, T=55 N,
EI=1e-5 N m²; density chosen from target unloaded continuum fundamental:
mu=(T+EI*pi²/L²)/(2Lf)². Damping sigma0=1.8/s, sigma1=0.00012 m²/s.
Common dt across all strings and body from maximum CFL bound with margin 0.75.
Bridge is an interior contact at 0.95 L, not a moving endpoint. Link k=800 N/m,
c=0.04 N s/m. Plectrum contact position 0.21 L, stiffness 220 N/m,
maximum travel 1.8 mm (before accent scaling). Model API supports other positions.
Body modes (mass kg, Hz, damping ratio): (.03,100,.035), (.018,195,.025),
(.012,370,.035), (.008,670,.05); one generalized body port w=[1,.65,-.4,.3].
Radiation load R=.03 N s/m. Observation is 30 times body port velocity,
center-panned; not calibrated pressure, no added noise/sample/ADSR/reverb.
Parameters are chosen for synthetic experiments, not fitted to measured guitar data.

Plectrum force Fp=kc max(xp-q_pick,0), computed from current displacement and
prescribed midpoint plectrum target. Release removes force without resetting state.
Plectrum is external, massless and its compliance energy is outside the modeled
system; only its mechanical work on the string enters the ledger. This explicit
contact approximation needs refinement and independent contact measurements.
Mute is a passive ground damper at bridge-side point, d=.8 N s/m when enabled.

For each string use the PH3 affine centered response v_i=s_i-Y_i(F_i+d_i v_i).
Set sbar=s_i/(1+Y_i d_i), Ybar=Y_i/(1+Y_i d_i), z_i=c_i+dt k_i/2.
The centered link equation is F_i=k_i gap_i+z_i(v_i-v_b), hence
F_i=a_i-b_i v_b, a_i=(k_i gap_i+z_i sbar_i)/(1+z_i Ybar_i),
b_i=z_i/(1+z_i Ybar_i). Body response v_b=b0+Y_b(sum F_i-R v_b)
yields v_b=(b0+Y_b sum a_i)/(1+Y_b(R+sum b_i)). This is a simultaneous
rank-one Schur complement, not delayed per-string processing.

Every step checks total discrete energy (strings + body + links), external work,
internal damping, mute and radiation losses; verifies port velocities from actual
candidate states; commits all states atomically only if successful. Shared-body
coupling is reciprocal/passive when external contact is detached. It is not a
full moving bridge, measured directional radiation, nor a general coupling graph.
No allocation-free implementation or anti-alias qualification yet.

## Qualification

`python3 -B tools/physics/check_guitar.py` compares native 6900-frame WAV to an
independent monolithic matrix containing all string and body velocities and link
forces. Tests 19/11 EDO, block invariance, mixer gain, gate overlap rejection,
unsupported legato, demo parsing and complete non-clipping demo render. Self-test checks external work, non-adhesive
release, positive mute losses, sympathetic displacement, disconnected body,
pick-position intervention and detection of silent output. Rust unit tests check
shared-body transfer into an unplayed string, exact reset, atomic rejection and
ideal triangular pluck modal quadrature (L08 component). PH3 retains prior modal
frequency and mesh convergence gates. L08 moving contact refinement and isolated
hammer restitution remain unqualified; PH10 addresses hammer dynamics. Physical
measurements and listening remain separate acceptance gates.

For listening, render `examples/physics-guitar-demo` (about 11.83 s plus tail)
with release build, 48000 Hz and `--tail-frames 96000`. No plugins or reverb.
The six-pitch example deliberately includes ringing and damped notes, chord rolls,
pressure trajectories and varying attacks. Not used as evidence of realism.
