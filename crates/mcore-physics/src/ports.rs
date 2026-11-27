//! Oriented port power: positive means energy enters the named subsystem.
//! These are typed observations, not a coupling solver (PH4).
use crate::PhysicsError;
use crate::units::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MechanicalPort {
    pub force: Newtons,
    pub velocity: MetersPerSecond,
}

impl MechanicalPort {
    pub fn power(self) -> Result<Watts, PhysicsError> {
        Watts::new(self.force.get() * self.velocity.get())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcousticPort {
    pub pressure: Pascals,
    pub volume_flow: CubicMetersPerSecond,
}

impl AcousticPort {
    pub fn power(self) -> Result<Watts, PhysicsError> {
        Watts::new(self.pressure.get() * self.volume_flow.get())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotationalPort {
    pub torque: NewtonMeters,
    pub angular_velocity: RadiansPerSecond,
}

impl RotationalPort {
    pub fn power(self) -> Result<Watts, PhysicsError> {
        Watts::new(self.torque.get() * self.angular_velocity.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_is_signed_and_checked() {
        let port = MechanicalPort {
            force: Newtons::new(-2.0).unwrap(),
            velocity: MetersPerSecond::new(3.0).unwrap(),
        };
        assert_eq!(port.power().unwrap().get(), -6.0);
        let port = AcousticPort {
            pressure: Pascals::new(100.0).unwrap(),
            volume_flow: CubicMetersPerSecond::new(0.002).unwrap(),
        };
        assert_eq!(port.power().unwrap().get(), 0.2);
        let port = RotationalPort {
            torque: NewtonMeters::new(2.0).unwrap(),
            angular_velocity: RadiansPerSecond::new(3.0).unwrap(),
        };
        assert_eq!(port.power().unwrap().get(), 6.0);
        let overflow = MechanicalPort {
            force: Newtons::new(f64::MAX).unwrap(),
            velocity: MetersPerSecond::new(2.0).unwrap(),
        };
        assert!(overflow.power().is_err());
    }
}
