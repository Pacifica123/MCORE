//! Hardening Duffing spring. Discrete gradient of the quartic potential,
//! implicit midpoint kinematics and damping, monotone bracketed root solve.
use crate::PhysicsError;
use crate::diagnostics::StepReport;
use crate::oscillator::OperatingEnvelope;
use crate::units::*;

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub mass: Kilograms,
    pub damping: NewtonSecondsPerMeter,
    pub stiffness: NewtonsPerMeter,
    pub cubic: NewtonsPerCubicMeter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub displacement: Meters,
    pub velocity: MetersPerSecond,
}

#[derive(Debug, Clone, Copy)]
pub struct Model {
    config: Config,
    envelope: OperatingEnvelope,
    dt: f64,
}

impl Model {
    pub fn prepare(
        config: Config,
        envelope: OperatingEnvelope,
        dt: Seconds,
    ) -> Result<Self, PhysicsError> {
        let m = config.mass.get();
        let b = config.damping.get();
        let k = config.stiffness.get();
        let alpha = config.cubic.get();
        let q = envelope.max_displacement.get();
        let dt = dt.get();
        if m <= 0.0 || b < 0.0 || k <= 0.0 || alpha < 0.0 || dt <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        if q <= 0.0 || envelope.max_velocity.get() <= 0.0 || envelope.max_force.get() <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        let omega_dt = ((k + 3.0 * alpha * q * q) / m).sqrt() * dt;
        let damping_dt = b / m * dt;
        if !omega_dt.is_finite() || !damping_dt.is_finite() || omega_dt <= 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        if omega_dt > 0.25 || damping_dt > 0.25 {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let model = Self {
            config,
            envelope,
            dt,
        };
        model.initialize(envelope.max_displacement, envelope.max_velocity)?;
        Ok(model)
    }

    pub fn initialize(
        &self,
        displacement: Meters,
        velocity: MetersPerSecond,
    ) -> Result<State, PhysicsError> {
        let state = State {
            displacement,
            velocity,
        };
        self.energy(&state)?;
        Ok(state)
    }

    pub fn energy(&self, state: &State) -> Result<Joules, PhysicsError> {
        let q = state.displacement.get();
        let v = state.velocity.get();
        if q.abs() > self.envelope.max_displacement.get()
            || v.abs() > self.envelope.max_velocity.get()
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let kinetic = 0.5 * self.config.mass.get() * v * v;
        let potential = 0.5 * self.config.stiffness.get() * q * q;
        let quartic = 0.25 * self.config.cubic.get() * q * q * q * q;
        Joules::new(kinetic + potential + quartic)
    }

    pub fn step(&self, state: &mut State, force: Newtons) -> Result<StepReport, PhysicsError> {
        let before = self.energy(state)?.get();
        let f = force.get();
        if f.abs() > self.envelope.max_force.get() {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let q = state.displacement.get();
        let v = state.velocity.get();
        let m = self.config.mass.get();
        let b = self.config.damping.get();
        let k = self.config.stiffness.get();
        let alpha = self.config.cubic.get();
        let dt = self.dt;
        // Solve for midpoint velocity u, q1 = q + dt*u. Residual is in N.
        let residual = |u: f64| {
            let q1 = q + dt * u;
            let gradient = (q + q1) * (0.5 * k + 0.25 * alpha * (q * q + q1 * q1));
            2.0 * m / dt * (u - v) + b * u + gradient - f
        };
        let max_v = self.envelope.max_velocity.get();
        let max_q = self.envelope.max_displacement.get();
        // Any admissible endpoint velocity has an admissible midpoint. Also
        // restrict q1; this is a root bracket, NOT a projection/clamp of state.
        let mut lo = ((v - max_v) * 0.5).max((-max_q - q) / dt);
        let mut hi = ((v + max_v) * 0.5).min((max_q - q) / dt);
        if lo > hi {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let rlo = residual(lo);
        let rhi = residual(hi);
        if !rlo.is_finite() || !rhi.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        if rlo > 0.0 || rhi < 0.0 {
            return Err(PhysicsError::OutsideEnvelope);
        }
        // Monotone residual for m,k>0, b,alpha>=0. Fixed iteration ceiling.
        // Force residual checked against actual terms, including roundoff in
        // u-v at small dt; no success merely because the bracket shrank.
        let mut mid = lo;
        for _ in 0..96 {
            mid = lo + (hi - lo) * 0.5;
            let r = residual(mid);
            if !r.is_finite() {
                return Err(PhysicsError::NumericalFailure);
            }
            if r == 0.0 || mid == lo || mid == hi {
                break;
            }
            if r > 0.0 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let q1 = q + dt * mid;
        let gradient = (q + q1) * (0.5 * k + 0.25 * alpha * (q * q + q1 * q1));
        let scale =
            2.0 * m / dt * (mid.abs() + v.abs()) + (b * mid).abs() + gradient.abs() + f.abs();
        let r = residual(mid);
        if !scale.is_finite() || !r.is_finite() || r.abs() > 1e-12 * scale + 1e-14 {
            return Err(PhysicsError::NumericalFailure);
        }
        let trial = self.initialize(Meters::new(q1)?, MetersPerSecond::new(2.0 * mid - v)?)?;
        let after = self.energy(&trial)?.get();
        let report = StepReport::new(before, after, dt * f * mid, dt * b * mid * mid, 0.0)?;
        *state = trial;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oscillator;

    fn config(alpha: f64) -> Config {
        Config {
            mass: Kilograms::new(0.02).unwrap(),
            damping: NewtonSecondsPerMeter::new(0.04).unwrap(),
            stiffness: NewtonsPerMeter::new(20.0).unwrap(),
            cubic: NewtonsPerCubicMeter::new(alpha).unwrap(),
        }
    }

    fn envelope() -> OperatingEnvelope {
        OperatingEnvelope {
            max_displacement: Meters::new(0.05).unwrap(),
            max_velocity: MetersPerSecond::new(10.0).unwrap(),
            max_force: Newtons::new(1.0).unwrap(),
        }
    }

    #[test]
    fn zero_cubic_matches_ph1() {
        let dt = Seconds::new(0.001).unwrap();
        let c = config(0.0);
        let linear = oscillator::Model::prepare(
            oscillator::Config {
                mass: c.mass,
                damping: c.damping,
                stiffness: c.stiffness,
            },
            envelope(),
            dt,
        )
        .unwrap();
        let nonlinear = Model::prepare(c, envelope(), dt).unwrap();
        let q = Meters::new(0.01).unwrap();
        let v = MetersPerSecond::new(0.0).unwrap();
        let f = Newtons::new(0.12).unwrap();
        let mut a = linear.initialize(q, v).unwrap();
        let mut b = nonlinear.initialize(q, v).unwrap();
        for _ in 0..1000 {
            linear.step(&mut a, f).unwrap();
            nonlinear.step(&mut b, f).unwrap();
            let obs = linear.observe(&a).unwrap();
            assert!((obs.displacement.get() - b.displacement.get()).abs() < 1e-12);
            assert!((obs.velocity.get() - b.velocity.get()).abs() < 1e-10);
        }
    }

    #[test]
    fn invalid_parameters_and_boundary_step_are_rejected() {
        let dt = Seconds::new(0.001).unwrap();
        let result = Model::prepare(config(-1.0), envelope(), dt);
        assert!(matches!(result, Err(PhysicsError::InvalidParameter)));
        let model = Model::prepare(config(20_000.0), envelope(), dt).unwrap();
        let mut state = model
            .initialize(
                Meters::new(0.05).unwrap(),
                MetersPerSecond::new(1.0).unwrap(),
            )
            .unwrap();
        let original = state;
        assert_eq!(
            model.step(&mut state, Newtons::new(0.0).unwrap()),
            Err(PhysicsError::OutsideEnvelope)
        );
        assert_eq!(state, original);
    }
}
