//! PH4: one FDTD string and a PH2 body coupled through a passive compliant port.
//! Both subsystems use a common power interval centered at the string time t_n.
use crate::{PhysicsError, diagnostics::StepReport, mechanics, string, units::*};

type Result<T> = std::result::Result<T, PhysicsError>;

#[derive(Debug, Clone, Copy)]
pub struct Link<const N: usize> {
    pub position: Meters,
    pub body_weights: [f64; N],
    pub stiffness: NewtonsPerMeter,
    pub damping: NewtonSecondsPerMeter,
    /// Phenomenological mechanical radiation resistance at the body port.
    pub radiation_resistance: NewtonSecondsPerMeter,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State<const N: usize> {
    string: string::State,
    body: mechanics::State<N>,
}
impl<const N: usize> State<N> {
    pub fn string(&self) -> &string::State {
        &self.string
    }
    pub fn body(&self) -> &mechanics::State<N> {
        &self.body
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub total: StepReport,
    pub string: StepReport,
    pub body: StepReport,
    pub link_force: Newtons,
    pub string_velocity: MetersPerSecond,
    pub body_velocity: MetersPerSecond,
    pub link_energy_before: Joules,
    pub link_energy_after: Joules,
    pub link_loss: Joules,
    pub radiation_loss: Joules,
    pub interface_residual: Joules,
}

#[derive(Debug, Clone)]
pub struct Model<const N: usize> {
    string: string::Model,
    body: mechanics::Model<N>,
    link: Link<N>,
    dt: f64,
}

fn dot<const N: usize>(a: &[f64; N], b: &[f64; N]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl<const N: usize> Model<N> {
    pub fn prepare(
        string: string::Model,
        body: mechanics::Model<N>,
        link: Link<N>,
    ) -> Result<Self> {
        let dt = string.time_step();
        if dt != body.time_step()
            || link.stiffness.get() < 0.0
            || link.damping.get() < 0.0
            || link.radiation_resistance.get() < 0.0
            || link.body_weights.iter().any(|x| !x.is_finite())
            || !link.body_weights.iter().any(|x| *x != 0.0)
        {
            return Err(PhysicsError::InvalidParameter);
        }
        // Validate position and nonzero mobility even if no actual excitation exists.
        let zero = vec![0.0; string.grid_intervals() + 1];
        let s = string.initialize(&zero, &zero, &[])?;
        string.port_response(&s, link.position, &[])?;
        let b = body.initialize([Meters::new(0.0)?; N], [MetersPerSecond::new(0.0)?; N])?;
        body.port_response(&b, &link.body_weights, &[Newtons::new(0.0)?; N])?;
        Ok(Self {
            string,
            body,
            link,
            dt,
        })
    }

    /// String at t_n, body at t_n-dt/2. The two input states must share that
    /// physical time convention. No automatic equilibrium projection.
    pub fn initialize(&self, string: string::State, body: mechanics::State<N>) -> Result<State<N>> {
        let state = State { string, body };
        self.energy(&state)?;
        Ok(state)
    }
    fn gap(&self, state: &State<N>) -> Result<f64> {
        let s = self
            .string
            .port_half_position(&state.string, self.link.position)?;
        let b = dot(
            &self.link.body_weights,
            &state.body.displacement.map(Meters::get),
        );
        let gap = s - b;
        if !gap.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(gap)
    }
    fn spring_energy(&self, gap: f64) -> f64 {
        0.5 * self.link.stiffness.get() * gap * gap
    }
    pub fn energy(&self, state: &State<N>) -> Result<Joules> {
        Joules::new(
            self.string.energy(&state.string)?.get()
                + self.body.energy(&state.body)?.get()
                + self.spring_energy(self.gap(state)?),
        )
    }
    pub(crate) fn external_port_half_position(
        &self,
        state: &State<N>,
        position: Meters,
    ) -> Result<f64> {
        self.string.port_half_position(&state.string, position)
    }

    /// Effective bow mobility including the simultaneous PH4 bridge load.
    /// No trial force, finite difference, or delayed mechanical feedback.
    pub(crate) fn external_port_response(
        &self,
        state: &State<N>,
        position: Meters,
    ) -> Result<(f64, f64)> {
        let (p0, yp) = self.string.port_response(&state.string, position, &[])?;
        let (s0, ys) = self
            .string
            .port_response(&state.string, self.link.position, &[])?;
        let zero = [Newtons::new(0.0)?; N];
        let (b0, yb) = self
            .body
            .port_response(&state.body, &self.link.body_weights, &zero)?;
        let cross = self.string.cross_mobility(position, self.link.position)?;
        let reverse = self.string.cross_mobility(self.link.position, position)?;
        if (cross - reverse).abs() > 1e-10 * (1.0 + cross.abs() + reverse.abs()) {
            return Err(PhysicsError::NumericalFailure);
        }
        let load = 1.0 + yb * self.link.radiation_resistance.get();
        let z = self.link.damping.get() + 0.5 * self.dt * self.link.stiffness.get();
        let denom = 1.0 + z * (ys + yb / load);
        let f0 = (self.link.stiffness.get() * self.gap(state)? + z * (s0 - b0 / load)) / denom;
        let free = p0 - reverse * f0;
        let mobility = yp - reverse * cross * z / denom;
        if !free.is_finite() || !mobility.is_finite() || mobility <= 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok((free, mobility))
    }

    /// External body forces are generalized forces, string forces are physical
    /// point loads. All state updates are transactional, including on failure.
    pub fn step(
        &self,
        state: &mut State<N>,
        string_forces: &[string::PointForce],
        body_forces: [Newtons; N],
    ) -> Result<Report> {
        let before = self.energy(state)?.get();
        let gap = self.gap(state)?;
        let (s0, ys) =
            self.string
                .port_response(&state.string, self.link.position, string_forces)?;
        let (b0, yb) =
            self.body
                .port_response(&state.body, &self.link.body_weights, &body_forces)?;
        let k = self.link.stiffness.get();
        let c = self.link.damping.get();
        let r = self.link.radiation_resistance.get();
        let load = 1.0 + yb * r;
        let z = c + 0.5 * self.dt * k;
        let denom = 1.0 + z * (ys + yb / load);
        if !load.is_finite() || !denom.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        let f = (k * gap + z * (s0 - b0 / load)) / denom;
        let vs = s0 - ys * f;
        let vb = (b0 + yb * f) / load;
        let radiation = -r * vb;
        let mut forces = string_forces.to_vec();
        forces.push(string::PointForce {
            position: self.link.position,
            force: Newtons::new(-f)?,
        });
        let mut body_input = body_forces;
        for (value, w) in body_input.iter_mut().zip(self.link.body_weights) {
            *value = Newtons::new(value.get() + w * (f + radiation))?;
        }
        let mut trial = state.clone();
        let sr = self.string.step(&mut trial.string, &forces)?;
        let br = self.body.step(&mut trial.body, body_input)?;
        // Recompute actual power-conjugate velocities from committed candidate
        // coordinates, not the analytic port prediction.
        let vs_actual = (self
            .string
            .port_half_position(&trial.string, self.link.position)?
            - self
                .string
                .port_half_position(&state.string, self.link.position)?)
            / self.dt;
        let body_mid = std::array::from_fn(|i| {
            0.5 * (state.body.velocity[i].get() + trial.body.velocity[i].get())
        });
        let vb_actual = dot(&self.link.body_weights, &body_mid);
        let delta = vs_actual - vb_actual;
        let gap_next = self.gap(&trial)?;
        let link_before = self.spring_energy(gap);
        let link_after = self.spring_energy(gap_next);
        let link_loss = self.dt * c * delta * delta;
        let rad_loss = self.dt * r * vb_actual * vb_actual;
        let ws = -self.dt * f * vs_actual;
        let wb = self.dt * f * vb_actual;
        let interface = link_after - link_before + ws + wb + link_loss;
        let work =
            sr.input_work.get() - ws + br.input_work.get() - wb - self.dt * radiation * vb_actual;
        let after = self.energy(&trial)?.get();
        let total = StepReport::new(
            before,
            after,
            work,
            sr.loss.get() + br.loss.get() + link_loss + rad_loss,
            0.0,
        )?;
        let scale = before + after + work.abs() + total.loss.get() + ws.abs() + wb.abs();
        let vscale = 1.0 + vs.abs() + vb.abs() + vs_actual.abs() + vb_actual.abs();
        if !scale.is_finite()
            || !interface.is_finite()
            || !vscale.is_finite()
            || (vs - vs_actual).abs() + (vb - vb_actual).abs() > 1e-9 * vscale
            || interface.abs() > 1e-9 * scale.max(1e-24)
            || total.residual.get().abs() > 1e-9 * scale.max(1e-24)
        {
            return Err(PhysicsError::NumericalFailure);
        }
        let report = Report {
            total,
            string: sr,
            body: br,
            link_force: Newtons::new(f)?,
            string_velocity: MetersPerSecond::new(vs_actual)?,
            body_velocity: MetersPerSecond::new(vb_actual)?,
            link_energy_before: Joules::new(link_before)?,
            link_energy_after: Joules::new(link_after)?,
            link_loss: Joules::new(link_loss)?,
            radiation_loss: Joules::new(rad_loss)?,
            interface_residual: Joules::new(interface)?,
        };
        *state = trial;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oscillator::OperatingEnvelope;
    fn setup(k: f64, dt: f64, body_dt: f64, pos: f64) -> Result<(Model<1>, State<1>)> {
        let s = string::Model::prepare(string::Config {
            length: Meters::new(0.65)?,
            density: KilogramsPerMeter::new(0.004)?,
            tension: Newtons::new(20.0)?,
            rigidity: NewtonMetersSquared::new(0.0)?,
            sigma0: PerSecond::new(0.0)?,
            sigma1: SquareMetersPerSecond::new(0.0)?,
            left: string::Boundary::Pinned,
            right: string::Boundary::Free,
            intervals: 12,
            dt: Seconds::new(dt)?,
            max_displacement: Meters::new(0.05)?,
            max_velocity: MetersPerSecond::new(100.0)?,
            max_force: Newtons::new(10.0)?,
            max_slope: 0.2,
        })?;
        let b = mechanics::Model::prepare(
            [mechanics::Coordinate::mode(
                Kilograms::new(0.012)?,
                Hertz::new(82.0)?,
                0.0,
            )?],
            &[],
            OperatingEnvelope {
                max_displacement: Meters::new(0.05)?,
                max_velocity: MetersPerSecond::new(100.0)?,
                max_force: Newtons::new(0.1)?,
            },
            Seconds::new(body_dt)?,
        )?;
        let ss = s.initialize(&[0.0; 13], &[0.0; 13], &[])?;
        let bs = b.initialize([Meters::new(0.0)?], [MetersPerSecond::new(0.01)?])?;
        let m = Model::prepare(
            s,
            b,
            Link {
                position: Meters::new(pos)?,
                body_weights: [1.0],
                stiffness: NewtonsPerMeter::new(k)?,
                damping: NewtonSecondsPerMeter::new(0.02)?,
                radiation_resistance: NewtonSecondsPerMeter::new(0.03)?,
            },
        )?;
        let state = m.initialize(ss, bs)?;
        Ok((m, state))
    }
    #[test]
    fn bidirectional_and_atomic() {
        let (m, mut s) = setup(40.0, 0.0001, 0.0001, 0.65).unwrap();
        let mut rad = 0.0;
        for _ in 0..30 {
            let r = m.step(&mut s, &[], [Newtons::new(0.0).unwrap()]).unwrap();
            assert!(r.total.residual.get().abs() < 1e-12);
            assert!(r.interface_residual.get().abs() < 1e-12);
            rad += r.radiation_loss.get();
        }
        assert!(s.string().displacement().iter().any(|x| x.abs() > 1e-12));
        assert!(rad > 0.0);
        let original = s.clone();
        assert!(m.step(&mut s, &[], [Newtons::new(2.0).unwrap()]).is_err());
        assert_eq!(original, s);
        assert!(setup(40.0, 0.0001, 0.0002, 0.65).is_err());
        assert!(setup(40.0, 0.0001, 0.0001, 0.0).is_err());
        assert!(setup(-40.0, 0.0001, 0.0001, 0.65).is_err());
    }
}
