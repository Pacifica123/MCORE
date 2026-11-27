//! Fixed-parameter mass/spring/damper, implicit midpoint, one force port.
//! Input force is constant over the step. No parameter mutation in PH1.
use crate::PhysicsError;
use crate::diagnostics::StepReport;
use crate::ports::MechanicalPort;
use crate::units::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub mass: Kilograms,
    pub damping: NewtonSecondsPerMeter,
    pub stiffness: NewtonsPerMeter,
}

/// Bounds are absolute, inclusive, and strictly positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OperatingEnvelope {
    pub max_displacement: Meters,
    pub max_velocity: MetersPerSecond,
    pub max_force: Newtons,
}

/// State is independent of the model configuration, which is immutable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    displacement: Meters,
    velocity: MetersPerSecond,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    pub displacement: Meters,
    pub velocity: MetersPerSecond,
}

#[derive(Debug, Clone, Copy)]
pub struct Model {
    config: Config,
    envelope: OperatingEnvelope,
    dt: Seconds,
    denominator: f64,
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
        let h = dt.get() * 0.5;
        if m <= 0.0 || b < 0.0 || k <= 0.0 || h <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        if envelope.max_displacement.get() <= 0.0
            || envelope.max_velocity.get() <= 0.0
            || envelope.max_force.get() <= 0.0
        {
            return Err(PhysicsError::InvalidParameter);
        }
        // Accuracy guard, not a stability theorem. Stiff/highly damped regimes are
        // outside PH1's declared resolution envelope even though midpoint is A-stable.
        let omega_dt = (k / m).sqrt() * dt.get();
        let damping_dt = (b / m) * dt.get();
        if !omega_dt.is_finite() || !damping_dt.is_finite() || omega_dt <= 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        if omega_dt > 0.25 || damping_dt > 0.25 {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let denominator = m + h * b + h * (h * k);
        if !denominator.is_finite() || denominator <= 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        let model = Self {
            config,
            envelope,
            dt,
            denominator,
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
        self.validate_state(&state)?;
        self.energy(&state)?;
        Ok(state)
    }

    fn validate_state(&self, state: &State) -> Result<(), PhysicsError> {
        if state.displacement.get().abs() > self.envelope.max_displacement.get()
            || state.velocity.get().abs() > self.envelope.max_velocity.get()
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        Ok(())
    }

    pub fn observe(&self, state: &State) -> Result<Observation, PhysicsError> {
        self.validate_state(state)?;
        Ok(Observation {
            displacement: state.displacement,
            velocity: state.velocity,
        })
    }

    pub fn energy(&self, state: &State) -> Result<Joules, PhysicsError> {
        self.validate_state(state)?;
        let q = state.displacement.get();
        let v = state.velocity.get();
        let kinetic = (0.5 * self.config.mass.get() * v) * v;
        let potential = (0.5 * self.config.stiffness.get() * q) * q;
        Joules::new(kinetic + potential)
    }

    /// Compute a trial step and commit only after all domain/finite checks.
    /// The midpoint velocity is the flow paired with the applied force.
    pub fn step(&self, state: &mut State, force: Newtons) -> Result<StepReport, PhysicsError> {
        let before = self.energy(state)?.get();
        if force.get().abs() > self.envelope.max_force.get() {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let dt = self.dt.get();
        let q = state.displacement.get();
        let v = state.velocity.get();
        let m = self.config.mass.get();
        let k = self.config.stiffness.get();
        let b = self.config.damping.get();
        let mid = (m * v + 0.5 * dt * (force.get() - k * q)) / self.denominator;
        let flow = MetersPerSecond::new(mid)?;
        let displacement = Meters::new(q + dt * mid)?;
        let velocity = MetersPerSecond::new(2.0 * mid - v)?;
        let trial = self.initialize(displacement, velocity)?;
        let after = self.energy(&trial)?.get();
        let port = MechanicalPort {
            force,
            velocity: flow,
        };
        let power = port.power()?.get();
        let loss = (b * mid) * mid * dt;
        let report = StepReport::new(before, after, power * dt, loss, 0.0)?;
        *state = trial;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            mass: Kilograms::new(0.02).unwrap(),
            damping: NewtonSecondsPerMeter::new(0.04).unwrap(),
            stiffness: NewtonsPerMeter::new(20.0).unwrap(),
        }
    }

    fn envelope() -> OperatingEnvelope {
        OperatingEnvelope {
            max_displacement: Meters::new(1.0).unwrap(),
            max_velocity: MetersPerSecond::new(10.0).unwrap(),
            max_force: Newtons::new(2.0).unwrap(),
        }
    }

    fn model() -> Model {
        Model::prepare(config(), envelope(), Seconds::new(0.001).unwrap()).unwrap()
    }

    fn state(model: &Model, q: f64, v: f64) -> State {
        let q = Meters::new(q).unwrap();
        let v = MetersPerSecond::new(v).unwrap();
        model.initialize(q, v).unwrap()
    }

    #[test]
    fn invalid_parameters_and_resolution_are_rejected() {
        let dt = Seconds::new(0.001).unwrap();
        let mut invalid = config();
        invalid.mass = Kilograms::new(0.0).unwrap();
        assert!(matches!(
            Model::prepare(invalid, envelope(), dt),
            Err(PhysicsError::InvalidParameter)
        ));
        invalid = config();
        invalid.damping = NewtonSecondsPerMeter::new(-0.04).unwrap();
        assert!(matches!(
            Model::prepare(invalid, envelope(), dt),
            Err(PhysicsError::InvalidParameter)
        ));
        assert!(matches!(
            Model::prepare(config(), envelope(), Seconds::new(0.02).unwrap()),
            Err(PhysicsError::OutsideEnvelope)
        ));
    }

    #[test]
    fn rejected_step_does_not_commit_state() {
        let model = model();
        let mut state = state(&model, 0.01, 0.0);
        let original = state;
        assert_eq!(
            model.step(&mut state, Newtons::new(3.0).unwrap()),
            Err(PhysicsError::OutsideEnvelope)
        );
        assert_eq!(state, original);
        let mut boundary = model
            .initialize(
                Meters::new(1.0).unwrap(),
                MetersPerSecond::new(10.0).unwrap(),
            )
            .unwrap();
        let original = boundary;
        assert_eq!(
            model.step(&mut boundary, Newtons::new(0.0).unwrap()),
            Err(PhysicsError::OutsideEnvelope)
        );
        assert_eq!(boundary, original);
    }

    #[test]
    fn rest_and_driven_energy_balance() {
        let model = model();
        let mut rest = state(&model, 0.0, 0.0);
        let zero = Newtons::new(0.0).unwrap();
        let report = model.step(&mut rest, zero).unwrap();
        assert_eq!(rest, state(&model, 0.0, 0.0));
        assert_eq!(report.energy_after.get(), 0.0);
        let mut driven = state(&model, 0.01, 0.0);
        for n in 0..1000 {
            let force = Newtons::new(if n < 500 { 0.12 } else { -0.12 }).unwrap();
            let report = model.step(&mut driven, force).unwrap();
            assert!(report.loss.get() >= 0.0);
            assert!(report.residual.get().abs() < 1e-14);
            assert_eq!(report.parameter_work.get(), 0.0);
        }
    }
}
