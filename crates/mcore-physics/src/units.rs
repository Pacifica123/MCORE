//! Finite SI quantities. Sign and range constraints belong to the physical model.
use crate::PhysicsError;

macro_rules! quantity {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
        pub struct $name(f64);

        impl $name {
            pub fn new(value: f64) -> Result<Self, PhysicsError> {
                if value.is_finite() {
                    Ok(Self(value))
                } else {
                    Err(PhysicsError::NonFinite)
                }
            }

            pub fn get(self) -> f64 {
                self.0
            }
        }
    };
}

quantity!(Seconds);
quantity!(Kilograms);
quantity!(Meters);
quantity!(MetersPerSecond);
quantity!(Newtons);
quantity!(NewtonsPerMeter);
quantity!(NewtonsPerCubicMeter);
quantity!(Hertz);
quantity!(NewtonSecondsPerMeter);
quantity!(Joules);
quantity!(Watts);
quantity!(Pascals);
quantity!(CubicMetersPerSecond);
quantity!(NewtonMeters);
quantity!(RadiansPerSecond);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_but_allows_signed_values() {
        assert_eq!(Newtons::new(f64::NAN), Err(PhysicsError::NonFinite));
        assert_eq!(Seconds::new(f64::INFINITY), Err(PhysicsError::NonFinite));
        assert_eq!(Meters::new(-0.5).unwrap().get(), -0.5);
    }
}

quantity!(KilogramsPerMeter);
quantity!(NewtonMetersSquared);
quantity!(PerSecond);
quantity!(SquareMetersPerSecond);

quantity!(SquareMeters);
quantity!(KilogramsPerCubicMeter);
