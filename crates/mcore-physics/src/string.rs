//! PH3: one transverse polarization of a uniform string / pinned Euler-Bernoulli bar.
//! Reference FDTD; fixed parameters, centered losses, no audio normalization.
use crate::PhysicsError;
use crate::diagnostics::StepReport;
use crate::units::*;
use std::f64::consts::PI;

type Result<T> = std::result::Result<T, PhysicsError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    Pinned,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub length: Meters,
    pub density: KilogramsPerMeter,
    pub tension: Newtons,
    pub rigidity: NewtonMetersSquared,
    pub sigma0: PerSecond,
    pub sigma1: SquareMetersPerSecond,
    pub left: Boundary,
    pub right: Boundary,
    pub intervals: usize,
    pub dt: Seconds,
    pub max_displacement: Meters,
    pub max_velocity: MetersPerSecond,
    pub max_force: Newtons,
    pub max_slope: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct PointForce {
    pub position: Meters,
    pub force: Newtons,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    config: Config,
    previous: Vec<f64>,
    current: Vec<f64>,
}

impl State {
    pub fn displacement(&self) -> &[f64] {
        &self.current
    }

    pub fn previous_displacement(&self) -> &[f64] {
        &self.previous
    }
}

#[derive(Debug, Clone)]
pub struct Model {
    config: Config,
    h: f64,
    c2: f64,
    kappa2: f64,
    mass: Vec<f64>,
    // Tridiagonal factor of I + dt*sigma0 + dt*sigma1*(-Dxx).
    lower: Vec<f64>,
    diagonal: Vec<f64>,
    upper: Vec<f64>,
    cfl: f64,
}

/// Continuous pinned fundamental tuning; a positive tension is required.
pub fn tension_for_fundamental(
    length: Meters,
    density: KilogramsPerMeter,
    rigidity: NewtonMetersSquared,
    frequency: Hertz,
) -> Result<Newtons> {
    let (l, mu, ei, f) = (length.get(), density.get(), rigidity.get(), frequency.get());
    if l <= 0.0 || mu <= 0.0 || ei < 0.0 || f <= 0.0 {
        return Err(PhysicsError::InvalidParameter);
    }
    let tension = mu * (2.0 * l * f).powi(2) - ei * (PI / l).powi(2);
    if !tension.is_finite() || tension <= 0.0 {
        return Err(PhysicsError::OutsideEnvelope);
    }
    Newtons::new(tension)
}

impl Model {
    pub fn prepare(config: Config) -> Result<Self> {
        let n = config.intervals;
        let l = config.length.get();
        let mu = config.density.get();
        let t = config.tension.get();
        let ei = config.rigidity.get();
        let dt = config.dt.get();
        let s0 = config.sigma0.get();
        let s1 = config.sigma1.get();
        if !(4..=16384).contains(&n)
            || l <= 0.0
            || mu <= 0.0
            || dt <= 0.0
            || t < 0.0
            || ei < 0.0
            || (t == 0.0 && ei == 0.0)
            || s0 < 0.0
            || s1 < 0.0
            || config.max_displacement.get() <= 0.0
            || config.max_velocity.get() <= 0.0
            || config.max_force.get() <= 0.0
            || !config.max_slope.is_finite()
            || config.max_slope <= 0.0
            || config.max_slope > 0.25
            || (ei > 0.0 && (config.left != Boundary::Pinned || config.right != Boundary::Pinned))
        {
            return Err(PhysicsError::InvalidParameter);
        }
        let h = l / n as f64;
        let c2 = t / mu;
        let kappa2 = ei / mu;
        let cfl = c2 * (dt / h).powi(2) + 4.0 * kappa2 * (dt / h.powi(2)).powi(2);
        if !cfl.is_finite()
            || cfl > 0.81
            || h <= 0.0
            || !h.powi(2).is_normal()
            || (t > 0.0 && !c2.is_normal())
            || (ei > 0.0 && !kappa2.is_normal())
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let mass = (0..=n)
            .map(|i| mu * h * if i == 0 || i == n { 0.5 } else { 1.0 })
            .collect::<Vec<_>>();
        if mass.iter().any(|m| !m.is_normal() || *m <= 0.0) {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let mut model = Self {
            config,
            h,
            c2,
            kappa2,
            mass,
            lower: vec![0.0; n + 1],
            diagonal: vec![1.0; n + 1],
            upper: vec![0.0; n + 1],
            cfl,
        };
        let r = dt * s1 / h.powi(2);
        for i in 0..=n {
            if model.pinned(i) {
                continue;
            }
            model.diagonal[i] = 1.0 + dt * s0 + 2.0 * r;
            if i > 0 && !model.pinned(i - 1) {
                model.lower[i] = -r * if i == n { 2.0 } else { 1.0 };
            }
            if i < n && !model.pinned(i + 1) {
                model.upper[i] = -r * if i == 0 { 2.0 } else { 1.0 };
            }
        }
        for i in 1..=n {
            model.lower[i] /= model.diagonal[i - 1];
            model.diagonal[i] -= model.lower[i] * model.upper[i - 1];
        }
        if model.diagonal.iter().any(|d| !d.is_finite() || *d <= 0.0)
            || model
                .lower
                .iter()
                .chain(&model.upper)
                .any(|d| !d.is_finite())
        {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(model)
    }

    pub fn grid_spacing(&self) -> Meters {
        Meters::new(self.h).expect("validated spacing")
    }

    pub fn cfl_squared(&self) -> f64 {
        self.cfl
    }

    fn pinned(&self, i: usize) -> bool {
        (i == 0 && self.config.left == Boundary::Pinned)
            || (i == self.config.intervals && self.config.right == Boundary::Pinned)
    }

    // Positive discrete negative Laplacian. Free endpoints have half-cell mass.
    fn lap(&self, q: &[f64]) -> Vec<f64> {
        let n = self.config.intervals;
        let h2 = self.h * self.h;
        (0..=n)
            .map(|i| {
                if self.pinned(i) {
                    0.0
                } else if i == 0 {
                    2.0 * (q[0] - q[1]) / h2
                } else if i == n {
                    2.0 * (q[n] - q[n - 1]) / h2
                } else {
                    (2.0 * q[i] - q[i - 1] - q[i + 1]) / h2
                }
            })
            .collect()
    }

    fn elastic_acceleration(&self, q: &[f64]) -> Vec<f64> {
        let a = self.lap(q);
        if self.kappa2 == 0.0 {
            return a.iter().map(|x| self.c2 * x).collect();
        }
        let aa = self.lap(&a);
        a.iter()
            .zip(aa)
            .map(|(x, y)| self.c2 * x + self.kappa2 * y)
            .collect()
    }

    fn weights(&self, pos: Meters) -> Result<(usize, f64)> {
        let x = pos.get();
        if x < 0.0 || x > self.config.length.get() {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let z = x / self.h;
        let i = (z.floor() as usize).min(self.config.intervals - 1);
        Ok((i, (z - i as f64).clamp(0.0, 1.0)))
    }

    fn spread(&self, forces: &[PointForce]) -> Result<Vec<f64>> {
        let mut f = vec![0.0; self.mass.len()];
        let mut total = 0.0;
        for input in forces {
            let value = input.force.get();
            total += value.abs();
            if total > self.config.max_force.get() {
                return Err(PhysicsError::OutsideEnvelope);
            }
            let (i, r) = self.weights(input.position)?;
            if !self.pinned(i) {
                f[i] += (1.0 - r) * value;
            }
            if !self.pinned(i + 1) {
                f[i + 1] += r * value;
            }
        }
        Ok(f)
    }

    fn validate_layer(&self, q: &[f64]) -> Result<()> {
        if q.len() != self.mass.len() {
            return Err(PhysicsError::InvalidParameter);
        }
        for (i, &x) in q.iter().enumerate() {
            if !x.is_finite() {
                return Err(PhysicsError::NonFinite);
            }
            if self.pinned(i) && x != 0.0 {
                return Err(PhysicsError::InvalidParameter);
            }
            if x.abs() > self.config.max_displacement.get() {
                return Err(PhysicsError::OutsideEnvelope);
            }
        }
        if q.windows(2)
            .any(|w| (w[1] - w[0]).abs() / self.h > self.config.max_slope)
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        Ok(())
    }

    fn validate_velocity(&self, v: &[f64]) -> Result<()> {
        if v.len() != self.mass.len() {
            return Err(PhysicsError::InvalidParameter);
        }
        for (i, &x) in v.iter().enumerate() {
            if !x.is_finite() {
                return Err(PhysicsError::NonFinite);
            }
            if self.pinned(i) && x != 0.0 {
                return Err(PhysicsError::InvalidParameter);
            }
            if x.abs() > self.config.max_velocity.get() {
                return Err(PhysicsError::OutsideEnvelope);
            }
        }
        Ok(())
    }

    fn check_state(&self, state: &State) -> Result<()> {
        if state.config != self.config {
            return Err(PhysicsError::InvalidParameter);
        }
        Ok(())
    }

    /// Taylor startup from compatible displacement and velocity, using force at t=0.
    pub fn initialize(&self, q: &[f64], v: &[f64], forces: &[PointForce]) -> Result<State> {
        self.validate_layer(q)?;
        self.validate_velocity(v)?;
        let f = self.spread(forces)?;
        let a = self.elastic_acceleration(q);
        let av = self.lap(v);
        let dt = self.config.dt.get();
        let previous = (0..q.len())
            .map(|i| {
                if self.pinned(i) {
                    0.0
                } else {
                    let acc = f[i] / self.mass[i]
                        - a[i]
                        - 2.0 * self.config.sigma0.get() * v[i]
                        - 2.0 * self.config.sigma1.get() * av[i];
                    q[i] - dt * v[i] + 0.5 * dt * dt * acc
                }
            })
            .collect::<Vec<_>>();
        self.validate_layer(&previous)?;
        self.validate_velocity(
            &q.iter()
                .zip(&previous)
                .map(|(a, b)| (a - b) / dt)
                .collect::<Vec<_>>(),
        )?;
        let state = State {
            config: self.config,
            previous,
            current: q.to_vec(),
        };
        self.energy(&state)?;
        Ok(state)
    }

    fn pair_energy(&self, a: &[f64], b: &[f64]) -> Result<f64> {
        let dt = self.config.dt.get();
        let kinetic: f64 = a
            .iter()
            .zip(b)
            .zip(&self.mass)
            .map(|((a, b), m)| 0.5 * m * ((a - b) / dt).powi(2))
            .sum();
        let stretch: f64 = a
            .windows(2)
            .zip(b.windows(2))
            .map(|(a, b)| (a[1] - a[0]) * (b[1] - b[0]))
            .sum();
        let mut energy = kinetic + 0.5 * self.config.tension.get() / self.h * stretch;
        if self.kappa2 > 0.0 {
            let bend: f64 = self
                .lap(a)
                .iter()
                .zip(self.lap(b))
                .map(|(a, b)| a * b)
                .sum();
            energy += 0.5 * self.config.rigidity.get() * self.h * bend;
        }
        if !energy.is_finite() || energy < 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(energy)
    }

    /// Discrete energy at t_n - dt/2, not instantaneous continuum energy.
    pub fn energy(&self, state: &State) -> Result<Joules> {
        self.check_state(state)?;
        Joules::new(self.pair_energy(&state.current, &state.previous)?)
    }

    pub(crate) fn time_step(&self) -> f64 {
        self.config.dt.get()
    }
    pub(crate) fn grid_intervals(&self) -> usize {
        self.config.intervals
    }

    fn solve_centered(&self, mut v: Vec<f64>) -> Vec<f64> {
        for i in 1..v.len() {
            let correction = self.lower[i] * v[i - 1];
            v[i] -= correction;
        }
        let n = v.len() - 1;
        v[n] /= self.diagonal[n];
        for i in (0..n).rev() {
            v[i] = (v[i] - self.upper[i] * v[i + 1]) / self.diagonal[i];
        }
        v
    }

    fn centered_velocity(&self, state: &State, f: &[f64]) -> Vec<f64> {
        let a = self.elastic_acceleration(&state.current);
        let dt = self.time_step();
        let rhs = (0..a.len())
            .map(|i| {
                if self.pinned(i) {
                    0.0
                } else {
                    (state.current[i] - state.previous[i]) / dt
                        + 0.5 * dt * (f[i] / self.mass[i] - a[i])
                }
            })
            .collect();
        self.solve_centered(rhs)
    }

    // Affine centered port law v = v_free + Y F. Unit-force response is
    // algebraic, not a trial step subject to displacement/force limits.
    pub(crate) fn port_response(
        &self,
        state: &State,
        pos: Meters,
        forces: &[PointForce],
    ) -> Result<(f64, f64)> {
        self.check_state(state)?;
        let f = self.spread(forces)?;
        let (i, r) = self.weights(pos)?;
        let sample = |v: &[f64]| (1.0 - r) * v[i] + r * v[i + 1];
        let mut rhs = vec![0.0; self.mass.len()];
        if !self.pinned(i) {
            rhs[i] = 0.5 * self.time_step() * (1.0 - r) / self.mass[i];
        }
        if !self.pinned(i + 1) {
            rhs[i + 1] = 0.5 * self.time_step() * r / self.mass[i + 1];
        }
        let y = sample(&self.solve_centered(rhs));
        let free = sample(&self.centered_velocity(state, &f));
        if !y.is_finite() || y <= 0.0 || !free.is_finite() {
            return Err(PhysicsError::InvalidParameter);
        }
        Ok((free, y))
    }

    /// Cross mobility from a unit point force at `source` to the centered
    /// transverse velocity at `sensor`, with the same adjoint port weights.
    pub(crate) fn cross_mobility(&self, source: Meters, sensor: Meters) -> Result<f64> {
        let (i, r) = self.weights(source)?;
        let (j, t) = self.weights(sensor)?;
        let mut rhs = vec![0.0; self.mass.len()];
        if !self.pinned(i) {
            rhs[i] = 0.5 * self.time_step() * (1.0 - r) / self.mass[i];
        }
        if !self.pinned(i + 1) {
            rhs[i + 1] = 0.5 * self.time_step() * r / self.mass[i + 1];
        }
        let response = self.solve_centered(rhs);
        let y = (1.0 - t) * response[j] + t * response[j + 1];
        if !y.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(y)
    }

    pub(crate) fn port_half_position(&self, state: &State, pos: Meters) -> Result<f64> {
        let (q, v) = self.observe(state, pos)?;
        Ok(q.get() - 0.5 * self.time_step() * v.get())
    }

    /// Advance t_n -> t_(n+1) using forces at t_n. Failure leaves state unchanged.
    pub fn step(&self, state: &mut State, forces: &[PointForce]) -> Result<StepReport> {
        self.check_state(state)?;
        let f = self.spread(forces)?;
        let dt = self.config.dt.get();
        let v = self.centered_velocity(state, &f);
        self.validate_velocity(&v)?;
        let next = state
            .previous
            .iter()
            .zip(&v)
            .map(|(q, v)| q + 2.0 * dt * v)
            .collect::<Vec<_>>();
        self.validate_layer(&next)?;
        self.validate_velocity(
            &next
                .iter()
                .zip(&state.current)
                .map(|(a, b)| (a - b) / dt)
                .collect::<Vec<_>>(),
        )?;
        let before = self.pair_energy(&state.current, &state.previous)?;
        let after = self.pair_energy(&next, &state.current)?;
        let work = dt * f.iter().zip(&v).map(|(f, v)| f * v).sum::<f64>();
        let loss0 = 2.0
            * dt
            * self.config.sigma0.get()
            * v.iter()
                .zip(&self.mass)
                .map(|(v, m)| m * v * v)
                .sum::<f64>();
        let loss1 = 2.0 * dt * self.config.density.get() * self.config.sigma1.get() / self.h
            * v.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f64>();
        let report = StepReport::new(before, after, work, loss0 + loss1, 0.0)?;
        let scale = before + after + work.abs() + loss0 + loss1;
        if !scale.is_finite() || report.residual.get().abs() > 1e-9 * scale.max(1e-24) {
            return Err(PhysicsError::NumericalFailure);
        }
        state.previous = std::mem::replace(&mut state.current, next);
        Ok(report)
    }

    /// Displacement at t_n, backward-half-step velocity at t_n - dt/2.
    /// This is a mechanical pickup, not a pressure or radiated-audio signal.
    pub fn observe(&self, state: &State, position: Meters) -> Result<(Meters, MetersPerSecond)> {
        self.check_state(state)?;
        let (i, r) = self.weights(position)?;
        let sample = |q: &[f64]| (1.0 - r) * q[i] + r * q[i + 1];
        let q = sample(&state.current);
        let v = (q - sample(&state.previous)) / self.config.dt.get();
        Ok((Meters::new(q)?, MetersPerSecond::new(v)?))
    }

    /// Undamped continuum and discrete frequency for a pinned sine mode.
    pub fn pinned_mode_frequency(&self, mode: usize) -> Result<(Hertz, Hertz)> {
        if self.config.left != Boundary::Pinned
            || self.config.right != Boundary::Pinned
            || mode == 0
            || mode >= self.config.intervals
        {
            return Err(PhysicsError::InvalidParameter);
        }
        let k = mode as f64 * PI / self.config.length.get();
        let a = 4.0 * (0.5 * k * self.h).sin().powi(2) / self.h.powi(2);
        let omega = (self.c2 * k * k + self.kappa2 * k.powi(4)).sqrt();
        let wd = (self.c2 * a + self.kappa2 * a * a).sqrt();
        let numerical = 2.0 * (0.5 * self.config.dt.get() * wd).asin() / self.config.dt.get();
        Ok((
            Hertz::new(omega / (2.0 * PI))?,
            Hertz::new(numerical / (2.0 * PI))?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            length: Meters::new(0.65).unwrap(),
            density: KilogramsPerMeter::new(0.004).unwrap(),
            tension: Newtons::new(20.0).unwrap(),
            rigidity: NewtonMetersSquared::new(0.0005).unwrap(),
            sigma0: PerSecond::new(1.3).unwrap(),
            sigma1: SquareMetersPerSecond::new(0.002).unwrap(),
            left: Boundary::Pinned,
            right: Boundary::Pinned,
            intervals: 40,
            dt: Seconds::new(0.0001).unwrap(),
            max_displacement: Meters::new(0.05).unwrap(),
            max_velocity: MetersPerSecond::new(100.0).unwrap(),
            max_force: Newtons::new(1.0).unwrap(),
            max_slope: 0.2,
        }
    }

    #[test]
    fn rejects_unstable_grid_and_unsupported_bending_boundary() {
        let mut c = config();
        c.dt = Seconds::new(0.01).unwrap();
        assert!(Model::prepare(c).is_err());
        c = config();
        c.left = Boundary::Free;
        assert!(Model::prepare(c).is_err());
    }

    #[test]
    fn force_work_and_atomic_rejection() {
        let model = Model::prepare(config()).unwrap();
        let mut state = model.initialize(&[0.0; 41], &[0.0; 41], &[]).unwrap();
        let force = PointForce {
            position: Meters::new(0.213).unwrap(),
            force: Newtons::new(0.02).unwrap(),
        };
        for _ in 0..100 {
            let r = model.step(&mut state, &[force]).unwrap();
            assert!(r.loss.get() >= 0.0);
            assert!(r.residual.get().abs() < 1e-12);
        }
        // Superposition is not required of the input API; it is a property of this linear model.
        let mut a = state.clone();
        let mut b = state.clone();
        let other = PointForce {
            force: Newtons::new(-0.005).unwrap(),
            ..force
        };
        let combined = PointForce {
            force: Newtons::new(0.015).unwrap(),
            ..force
        };
        let ra = model.step(&mut a, &[force, other]).unwrap();
        let rb = model.step(&mut b, &[combined]).unwrap();
        assert!(
            a.current
                .iter()
                .zip(&b.current)
                .all(|(a, b)| (a - b).abs() < 1e-14)
        );
        assert!((ra.input_work.get() - rb.input_work.get()).abs() < 1e-14);
        let original = state.clone();
        let invalid = PointForce {
            position: Meters::new(-0.01).unwrap(),
            ..force
        };
        assert!(model.step(&mut state, &[invalid]).is_err());
        assert_eq!(state, original);
        let invalid = PointForce {
            force: Newtons::new(2.0).unwrap(),
            ..force
        };
        assert!(model.step(&mut state, &[invalid]).is_err());
        assert_eq!(state, original);
        let mut c = config();
        c.sigma0 = PerSecond::new(0.0).unwrap();
        assert!(Model::prepare(c).unwrap().step(&mut state, &[]).is_err());
        assert_eq!(state, original);
    }

    #[test]
    fn arbitrary_fundamental_and_impossible_tension() {
        let mut c = config();
        let f = 55.0 * 2.0_f64.powf(3.0 / 19.0);
        c.tension =
            tension_for_fundamental(c.length, c.density, c.rigidity, Hertz::new(f).unwrap())
                .unwrap();
        let model = Model::prepare(c).unwrap();
        let (physical, numerical) = model.pinned_mode_frequency(1).unwrap();
        assert!((physical.get() - f).abs() < 1e-10);
        assert!((numerical.get() / f - 1.0).abs() < 0.001);
        assert!(
            tension_for_fundamental(c.length, c.density, c.rigidity, Hertz::new(0.01).unwrap())
                .is_err()
        );
    }

    #[test]
    fn free_rigid_translation_has_no_elastic_force() {
        let mut c = config();
        c.left = Boundary::Free;
        c.right = Boundary::Free;
        c.rigidity = NewtonMetersSquared::new(0.0).unwrap();
        c.sigma0 = PerSecond::new(0.0).unwrap();
        let model = Model::prepare(c).unwrap();
        let mut state = model.initialize(&[0.001; 41], &[0.01; 41], &[]).unwrap();
        let before = model.energy(&state).unwrap().get();
        for _ in 0..100 {
            model.step(&mut state, &[]).unwrap();
        }
        assert!((state.current[0] - 0.0011).abs() < 1e-12);
        assert!((model.energy(&state).unwrap().get() - before).abs() < 1e-15);
    }
}
