//! PH7: prescribed point bow, exact stick constraint, bounded memoryless
//! velocity weakening. No prescribed audio oscillator or articulation resets.
use crate::{PhysicsError, coupling, diagnostics::StepReport, mechanics, string, units::*};
type Result<T> = std::result::Result<T, PhysicsError>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Detached,
    Stick,
    Slip,
}

#[derive(Clone, Copy, Debug)]
pub struct Friction {
    static_mu: f64,
    dynamic_mu: f64,
    transition: MetersPerSecond,
}

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub mode: Mode,
    pub force: Newtons,
    pub velocity: MetersPerSecond,
    pub relative: MetersPerSecond,
}

impl Friction {
    pub fn new(static_mu: f64, dynamic_mu: f64, transition: MetersPerSecond) -> Result<Self> {
        if !static_mu.is_finite()
            || !dynamic_mu.is_finite()
            || dynamic_mu < 0.0
            || static_mu < dynamic_mu
            || transition.get() <= 0.0
        {
            return Err(PhysicsError::InvalidParameter);
        }
        Ok(Self {
            static_mu,
            dynamic_mu,
            transition,
        })
    }

    /// Solve v = free + mobility*F, r = vb-v. On the slip branch
    /// |F| = N*max(mu_d, mu_s-(mu_s-mu_d)*|r|/transition).
    /// Reject ambiguous/nonmonotone discrete contact, even if stick is possible.
    pub fn solve(
        &self,
        free: f64,
        mobility: f64,
        speed: MetersPerSecond,
        normal: Newtons,
    ) -> Result<Contact> {
        let n = normal.get();
        if !free.is_finite() || !mobility.is_finite() || mobility <= 0.0 || n < 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        let cap = n * self.static_mu;
        let floor = n * self.dynamic_mu;
        let slope = (cap - floor) / self.transition.get();
        let margin = 1.0 - mobility * slope;
        let delta = speed.get() - free;
        let stick_limit = mobility * cap;
        if !cap.is_finite()
            || !floor.is_finite()
            || !margin.is_finite()
            || !delta.is_finite()
            || !stick_limit.is_finite()
            || margin < 0.05
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let (mode, force) = if n == 0.0 {
            (Mode::Detached, 0.0)
        } else if delta.abs() <= stick_limit {
            (Mode::Stick, delta / mobility)
        } else {
            let relative = (delta.abs() - stick_limit) / margin;
            let magnitude = if relative >= self.transition.get() {
                floor
            } else {
                cap - slope * relative
            };
            (Mode::Slip, delta.signum() * magnitude)
        };
        let v = free + mobility * force;
        Ok(Contact {
            mode,
            force: Newtons::new(force)?,
            velocity: MetersPerSecond::new(v)?,
            relative: MetersPerSecond::new(speed.get() - v)?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Drive {
    /// Instantaneous transverse contact location, measured from left end.
    pub position: Meters,
    pub speed: MetersPerSecond,
    /// Zero detaches the bow without resetting mechanical state.
    pub normal: Newtons,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State<const N: usize> {
    Rigid(string::State),
    Loaded(coupling::State<N>),
}
impl<const N: usize> State<N> {
    pub fn string(&self) -> &string::State {
        match self {
            Self::Rigid(s) => s,
            Self::Loaded(s) => s.string(),
        }
    }
    pub fn body(&self) -> Option<&mechanics::State<N>> {
        match self {
            Self::Rigid(_) => None,
            Self::Loaded(s) => Some(s.body()),
        }
    }
}

#[derive(Clone, Debug)]
enum Resonator<const N: usize> {
    Rigid(string::Model),
    Loaded(coupling::Model<N>),
}
#[derive(Clone, Debug)]
pub struct Model<const N: usize> {
    resonator: Resonator<N>,
    initial: State<N>,
    friction: Friction,
    dt: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct Report {
    /// Source work includes relative friction loss, unlike resonator.input_work.
    pub total: StepReport,
    pub resonator: StepReport,
    pub contact: Contact,
    pub friction_loss: Joules,
    pub body_velocity: Option<MetersPerSecond>,
}

impl Model<0> {
    pub fn rigid(string: string::Model, friction: Friction) -> Result<Self> {
        let dt = string.time_step();
        let zero = vec![0.0; string.grid_intervals() + 1];
        let initial = State::Rigid(string.initialize(&zero, &zero, &[])?);
        Ok(Self {
            resonator: Resonator::Rigid(string),
            initial,
            friction,
            dt,
        })
    }
}
impl<const N: usize> Model<N> {
    pub fn loaded(
        string: string::Model,
        body: mechanics::Model<N>,
        link: coupling::Link<N>,
        friction: Friction,
    ) -> Result<Self> {
        let dt = string.time_step();
        let zero = vec![0.0; string.grid_intervals() + 1];
        let ss = string.initialize(&zero, &zero, &[])?;
        let bs = body.initialize([Meters::new(0.0)?; N], [MetersPerSecond::new(0.0)?; N])?;
        let model = coupling::Model::prepare(string, body, link)?;
        let initial = State::Loaded(model.initialize(ss, bs)?);
        Ok(Self {
            resonator: Resonator::Loaded(model),
            initial,
            friction,
            dt,
        })
    }
    pub fn rest(&self) -> State<N> {
        self.initial.clone()
    }
    pub fn energy(&self, state: &State<N>) -> Result<Joules> {
        match (&self.resonator, state) {
            (Resonator::Rigid(m), State::Rigid(s)) => m.energy(s),
            (Resonator::Loaded(m), State::Loaded(s)) => m.energy(s),
            _ => Err(PhysicsError::InvalidParameter),
        }
    }
    pub fn step(&self, state: &mut State<N>, drive: Drive) -> Result<Report> {
        // Solve against the complete same-step mechanical impedance. In the
        // loaded case this includes PH4 compliance, body modes and radiation.
        let (free, mobility) = match (&self.resonator, &*state) {
            (Resonator::Rigid(m), State::Rigid(s)) => m.port_response(s, drive.position, &[])?,
            (Resonator::Loaded(m), State::Loaded(s)) => {
                m.external_port_response(s, drive.position)?
            }
            _ => return Err(PhysicsError::InvalidParameter),
        };
        let mut contact = self
            .friction
            .solve(free, mobility, drive.speed, drive.normal)?;
        let load = [string::PointForce {
            position: drive.position,
            force: contact.force,
        }];
        let mut trial = state.clone();
        let (resonator, body_velocity) = match (&self.resonator, &mut trial) {
            (Resonator::Rigid(m), State::Rigid(s)) => (m.step(s, &load)?, None),
            (Resonator::Loaded(m), State::Loaded(s)) => {
                let r = m.step(s, &load, [Newtons::new(0.0)?; N])?;
                (r.total, Some(r.body_velocity))
            }
            _ => return Err(PhysicsError::InvalidParameter),
        };
        // Independent measurement from the actual two time layers at the same
        // spatial position. Motion of the contact in x is prescribed; no
        // longitudinal bow force or normal mechanical energy is represented.
        let before = match (&self.resonator, &*state) {
            (Resonator::Rigid(m), State::Rigid(s)) => m.port_half_position(s, drive.position)?,
            (Resonator::Loaded(m), State::Loaded(s)) => {
                m.external_port_half_position(s, drive.position)?
            }
            _ => return Err(PhysicsError::InvalidParameter),
        };
        let after = match (&self.resonator, &trial) {
            (Resonator::Rigid(m), State::Rigid(s)) => m.port_half_position(s, drive.position)?,
            (Resonator::Loaded(m), State::Loaded(s)) => {
                m.external_port_half_position(s, drive.position)?
            }
            _ => return Err(PhysicsError::InvalidParameter),
        };
        let v = (after - before) / self.dt;
        let rel = drive.speed.get() - v;
        let f = contact.force.get();
        let vtol = 1e-9 * (1.0 + v.abs() + contact.velocity.get().abs() + drive.speed.get().abs());
        if !v.is_finite() || (v - contact.velocity.get()).abs() > vtol {
            return Err(PhysicsError::NumericalFailure);
        }
        let heat = self.dt * f * rel;
        if heat < -self.dt * f.abs() * vtol || !heat.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        // Only roundoff at exact stick may be negative; no trajectory clipping.
        let heat = heat.max(0.0);
        let work = self.dt * f * drive.speed.get();
        let total = StepReport::new(
            resonator.energy_before.get(),
            resonator.energy_after.get(),
            work,
            resonator.loss.get() + heat,
            0.0,
        )?;
        let string_work = self.dt * f * v;
        let scale =
            (total.energy_before.get() + total.energy_after.get() + work.abs() + total.loss.get())
                .max(1e-24);
        if !scale.is_finite()
            || total.residual.get().abs() > 1e-8 * scale
            || (resonator.input_work.get() - string_work).abs() > 1e-8 * scale
        {
            return Err(PhysicsError::NumericalFailure);
        }
        contact.velocity = MetersPerSecond::new(v)?;
        contact.relative = MetersPerSecond::new(rel)?;
        let report = Report {
            total,
            resonator,
            contact,
            friction_loss: Joules::new(heat)?,
            body_velocity,
        };
        *state = trial;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detach_and_reject_preserve_state() -> Result<()> {
        let m = string::Model::prepare(string::Config {
            length: Meters::new(0.33)?,
            density: KilogramsPerMeter::new(0.0005)?,
            tension: Newtons::new(10.54152)?,
            rigidity: NewtonMetersSquared::new(0.0)?,
            sigma0: PerSecond::new(2.0)?,
            sigma1: SquareMetersPerSecond::new(0.01)?,
            left: string::Boundary::Pinned,
            right: string::Boundary::Pinned,
            intervals: 48,
            dt: Seconds::new(1.0 / 48000.0)?,
            max_displacement: Meters::new(0.03)?,
            max_velocity: MetersPerSecond::new(30.0)?,
            max_force: Newtons::new(5.0)?,
            max_slope: 0.25,
        })?;
        let model = Model::rigid(m, Friction::new(0.3, 0.15, MetersPerSecond::new(0.3)?)?)?;
        let mut state = model.rest();
        let drive = Drive {
            position: Meters::new(0.0396)?,
            speed: MetersPerSecond::new(0.1)?,
            normal: Newtons::new(0.4)?,
        };
        for _ in 0..100 {
            model.step(&mut state, drive)?;
        }
        let before = state.clone();
        assert!(
            model
                .step(
                    &mut state,
                    Drive {
                        normal: Newtons::new(-1.0)?,
                        ..drive
                    }
                )
                .is_err()
        );
        assert_eq!(state, before);
        assert!(
            model
                .step(
                    &mut state,
                    Drive {
                        normal: Newtons::new(100.0)?,
                        ..drive
                    }
                )
                .is_err()
        );
        assert_eq!(state, before);
        let e = model.energy(&state)?.get();
        let r = model.step(
            &mut state,
            Drive {
                normal: Newtons::new(0.0)?,
                ..drive
            },
        )?;
        assert_eq!(r.contact.mode, Mode::Detached);
        assert_eq!(r.contact.force.get(), 0.0);
        assert_eq!(r.total.input_work.get(), 0.0);
        assert!(r.total.energy_after.get() > 0.0 && r.total.energy_after.get() <= e + 1e-16);
        assert_ne!(state, model.rest());
        Ok(())
    }

    #[test]
    fn contact_laws() {
        let law = Friction::new(0.3, 0.15, MetersPerSecond::new(0.3).unwrap()).unwrap();
        for speed in [-2.0, -0.4, -0.01, 0.0, 0.01, 0.4, 2.0] {
            let c = law
                .solve(
                    0.0,
                    1.0,
                    MetersPerSecond::new(speed).unwrap(),
                    Newtons::new(0.4).unwrap(),
                )
                .unwrap();
            let r = c.relative.get();
            let f = c.force.get();
            assert!(f * r >= -1e-14);
            match c.mode {
                Mode::Stick => {
                    assert!(r.abs() < 1e-14 && f.abs() <= 0.12 + 1e-14);
                }
                Mode::Slip => {
                    assert!((f.abs() - 0.4 * (0.3 - 0.15 * r.abs() / 0.3).max(0.15)).abs() < 1e-14);
                }
                Mode::Detached => panic!("positive load"),
            }
        }
        assert!(
            law.solve(
                0.0,
                10.0,
                MetersPerSecond::new(0.1).unwrap(),
                Newtons::new(0.4).unwrap()
            )
            .is_err()
        );
        let c = law
            .solve(
                0.2,
                1.0,
                MetersPerSecond::new(0.1).unwrap(),
                Newtons::new(0.0).unwrap(),
            )
            .unwrap();
        assert_eq!(c.mode, Mode::Detached);
        assert_eq!(c.force.get(), 0.0);
    }
}
