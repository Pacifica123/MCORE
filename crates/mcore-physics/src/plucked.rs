//! PH6: multiple PH3 strings coupled to a single PH2 body port.
//! Contact is an external, prescribed unilateral plectrum; no plectrum inertia.
use crate::{PhysicsError, diagnostics::StepReport, mechanics, string, units::*};
type Result<T> = std::result::Result<T, PhysicsError>;

#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub position: Meters,
    pub stiffness: NewtonsPerMeter,
    pub damping: NewtonSecondsPerMeter,
}
#[derive(Clone, Copy, Debug)]
pub struct Drive {
    pub position: Meters,
    /// Prescribed transverse position of the external plectrum (None = detached).
    pub plectrum: Option<Meters>,
    pub contact_stiffness: NewtonsPerMeter,
    /// Passive damping at the bridge-side point.
    pub mute: NewtonSecondsPerMeter,
}
#[derive(Clone, Debug, PartialEq)]
pub struct State<const N: usize> {
    strings: Vec<string::State>,
    body: mechanics::State<N>,
}
impl<const N: usize> State<N> {
    pub fn strings(&self) -> &[string::State] {
        &self.strings
    }
    pub fn body(&self) -> &mechanics::State<N> {
        &self.body
    }
}
#[derive(Clone, Debug)]
pub struct Report {
    pub total: StepReport,
    pub body_velocity: MetersPerSecond,
    pub contact_forces: Vec<Newtons>,
    pub mute_loss: Joules,
    pub radiation_loss: Joules,
    pub interface_residual: Joules,
}
#[derive(Clone, Debug)]
pub struct Model<const N: usize> {
    strings: Vec<string::Model>,
    links: Vec<Link>,
    body: mechanics::Model<N>,
    weights: [f64; N],
    radiation: f64,
    dt: f64,
}
fn dot<const N: usize>(a: &[f64; N], b: &[f64; N]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
impl<const N: usize> Model<N> {
    pub fn prepare(
        strings: Vec<string::Model>,
        links: Vec<Link>,
        body: mechanics::Model<N>,
        weights: [f64; N],
        radiation: NewtonSecondsPerMeter,
    ) -> Result<Self> {
        let dt = body.time_step();
        if strings.is_empty()
            || strings.len() > 32
            || strings.len() != links.len()
            || radiation.get() < 0.0
            || strings.iter().any(|s| s.time_step() != dt)
            || links
                .iter()
                .any(|l| l.stiffness.get() < 0.0 || l.damping.get() < 0.0)
            || weights.iter().any(|x| !x.is_finite())
            || !weights.iter().any(|x| *x != 0.0)
        {
            return Err(PhysicsError::InvalidParameter);
        }
        let m = Self {
            strings,
            links,
            body,
            weights,
            radiation: radiation.get(),
            dt,
        };
        let state = m.rest()?;
        for ((s, st), l) in m.strings.iter().zip(&state.strings).zip(&m.links) {
            s.port_response(st, l.position, &[])?;
        }
        m.body
            .port_response(&state.body, &m.weights, &[Newtons::new(0.0)?; N])?;
        Ok(m)
    }
    pub fn rest(&self) -> Result<State<N>> {
        let strings = self
            .strings
            .iter()
            .map(|m| {
                let z = vec![0.0; m.grid_intervals() + 1];
                m.initialize(&z, &z, &[])
            })
            .collect::<Result<Vec<_>>>()?;
        let body = self
            .body
            .initialize([Meters::new(0.0)?; N], [MetersPerSecond::new(0.0)?; N])?;
        Ok(State { strings, body })
    }
    pub fn string_energy(&self, state: &State<N>, index: usize) -> Result<Joules> {
        self.strings
            .get(index)
            .ok_or(PhysicsError::InvalidParameter)?
            .energy(
                state
                    .strings
                    .get(index)
                    .ok_or(PhysicsError::InvalidParameter)?,
            )
    }
    fn gaps(&self, state: &State<N>) -> Result<Vec<f64>> {
        if state.strings.len() != self.strings.len() {
            return Err(PhysicsError::InvalidParameter);
        }
        let b = dot(&self.weights, &state.body.displacement.map(Meters::get));
        self.strings
            .iter()
            .zip(&state.strings)
            .zip(&self.links)
            .map(|((m, s), l)| Ok(m.port_half_position(s, l.position)? - b))
            .collect()
    }
    pub fn energy(&self, state: &State<N>) -> Result<Joules> {
        let mut e = self.body.energy(&state.body)?.get();
        for (i, g) in self.gaps(state)?.iter().enumerate() {
            e += self.string_energy(state, i)?.get() + 0.5 * self.links[i].stiffness.get() * g * g;
        }
        Joules::new(e)
    }
    pub fn step(&self, state: &mut State<N>, drives: &[Drive]) -> Result<Report> {
        if drives.len() != self.strings.len()
            || drives
                .iter()
                .any(|d| d.mute.get() < 0.0 || d.contact_stiffness.get() < 0.0)
        {
            return Err(PhysicsError::InvalidParameter);
        }
        let before = self.energy(state)?.get();
        let gaps = self.gaps(state)?;
        let zero = [Newtons::new(0.0)?; N];
        let (b0, yb) = self.body.port_response(&state.body, &self.weights, &zero)?;
        let mut contact = Vec::new();
        let mut ports = Vec::new();
        let mut sum_a = 0.0;
        let mut sum_b = 0.0;
        for (i, d) in drives.iter().enumerate() {
            let m = &self.strings[i];
            let s = &state.strings[i];
            let l = self.links[i];
            let (q, _) = m.observe(s, d.position)?;
            // Explicit external contact law. Its work is measured on the string;
            // detach removes the external force, not the state or its energy.
            let fp = d.plectrum.map_or(0.0, |p| {
                d.contact_stiffness.get() * (p.get() - q.get()).max(0.0)
            });
            let fp = Newtons::new(fp)?;
            let load = string::PointForce {
                position: d.position,
                force: fp,
            };
            let (s0, ys) = m.port_response(s, l.position, &[load])?;
            let dm = 1.0 + ys * d.mute.get();
            let sf = s0 / dm;
            let y = ys / dm;
            let z = l.damping.get() + 0.5 * self.dt * l.stiffness.get();
            let den = 1.0 + z * y;
            let a = (l.stiffness.get() * gaps[i] + z * sf) / den;
            let b = z / den;
            sum_a += a;
            sum_b += b;
            ports.push((sf, y, a, b));
            contact.push(fp);
        }
        let vb = (b0 + yb * sum_a) / (1.0 + yb * (self.radiation + sum_b));
        let mut trial = state.clone();
        let mut net = 0.0;
        let mut loss = 0.0;
        let mut mute_loss = 0.0;
        let mut work = 0.0;
        let mut interface = 0.0;
        let mut link_terms = Vec::new();
        for (i, d) in drives.iter().enumerate() {
            let (sf, y, a, b) = ports[i];
            let f = a - b * vb;
            let vs = sf - y * f;
            let fm = -d.mute.get() * vs;
            let m = &self.strings[i];
            let l = self.links[i];
            let forces = [
                string::PointForce {
                    position: d.position,
                    force: contact[i],
                },
                string::PointForce {
                    position: l.position,
                    force: Newtons::new(-f + fm)?,
                },
            ];
            let sr = m.step(&mut trial.strings[i], &forces)?;
            let actual = (m.port_half_position(&trial.strings[i], l.position)?
                - m.port_half_position(&state.strings[i], l.position)?)
                / self.dt;
            if (actual - vs).abs() > 1e-9 * (1.0 + vs.abs() + actual.abs()) {
                return Err(PhysicsError::NumericalFailure);
            }
            let ws = -self.dt * f * actual;
            let wm = self.dt * fm * actual;
            work += sr.input_work.get() - ws - wm;
            loss += sr.loss.get();
            mute_loss += self.dt * d.mute.get() * actual * actual;
            net += f;
            link_terms.push((f, actual, ws));
        }
        let rad = -self.radiation * vb;
        let mut body_input = zero;
        for (f, w) in body_input.iter_mut().zip(self.weights) {
            *f = Newtons::new(w * (net + rad))?;
        }
        let br = self.body.step(&mut trial.body, body_input)?;
        let actual_b = dot(
            &self.weights,
            &std::array::from_fn(|i| {
                0.5 * (state.body.velocity[i].get() + trial.body.velocity[i].get())
            }),
        );
        if (actual_b - vb).abs() > 1e-9 * (1.0 + vb.abs() + actual_b.abs()) {
            return Err(PhysicsError::NumericalFailure);
        }
        let next_gaps = self.gaps(&trial)?;
        for (i, (f, vs, ws)) in link_terms.into_iter().enumerate() {
            let l = self.links[i];
            let dl = self.dt * l.damping.get() * (vs - actual_b).powi(2);
            loss += dl;
            interface += 0.5 * l.stiffness.get() * (next_gaps[i].powi(2) - gaps[i].powi(2))
                + ws
                + self.dt * f * actual_b
                + dl;
        }
        let rad_loss = self.dt * self.radiation * actual_b * actual_b;
        loss += br.loss.get() + mute_loss + rad_loss;
        let after = self.energy(&trial)?.get();
        let total = StepReport::new(before, after, work, loss, 0.0)?;
        let scale = (before + after + work.abs() + loss).max(1e-24);
        if !scale.is_finite()
            || !interface.is_finite()
            || interface.abs() > 1e-9 * scale
            || total.residual.get().abs() > 1e-9 * scale
        {
            return Err(PhysicsError::NumericalFailure);
        }
        *state = trial;
        Ok(Report {
            total,
            body_velocity: MetersPerSecond::new(actual_b)?,
            contact_forces: contact,
            mute_loss: Joules::new(mute_loss)?,
            radiation_loss: Joules::new(rad_loss)?,
            interface_residual: Joules::new(interface)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // PH0 L08 triangular ideal initial condition: modal quadrature converges
    // to the exact continuum coefficient; a moving-contact pluck is distinct.
    #[test]
    fn triangular_pluck_modal_coefficients() {
        let a = 0.25;
        let peak = 0.001;
        let mut errors = Vec::new();
        for n in [40, 80, 160] {
            let q: Vec<f64> = (0..=n)
                .map(|i| {
                    let x = i as f64 / n as f64;
                    peak * if x <= a { x / a } else { (1.0 - x) / (1.0 - a) }
                })
                .collect();
            let mut max_error = 0.0f64;
            for j in 1..=8 {
                let theta = std::f64::consts::PI * j as f64;
                let exact = 2.0 * peak * (theta * a).sin() / (theta * theta * a * (1.0 - a));
                let discrete = 2.0 / n as f64
                    * q.iter()
                        .enumerate()
                        .map(|(i, x)| x * (theta * i as f64 / n as f64).sin())
                        .sum::<f64>();
                max_error = max_error.max((exact - discrete).abs());
                if j % 4 == 0 {
                    assert!(discrete.abs() < 1e-16);
                }
            }
            errors.push(max_error);
        }
        assert!(errors[0] / errors[1] > 3.8 && errors[1] / errors[2] > 3.8);
    }
}
