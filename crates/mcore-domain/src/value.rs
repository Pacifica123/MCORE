use crate::Rational;
use std::error::Error;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnitValue(Rational);

impl UnitValue {
    pub fn new(value: Rational) -> Result<Self, ValueError> {
        if value < Rational::ZERO || value > Rational::ONE {
            return Err(ValueError::OutsideUnitRange(value));
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> Rational {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BipolarValue(Rational);

impl BipolarValue {
    pub fn new(value: Rational) -> Result<Self, ValueError> {
        let minimum = Rational::from_integer(-1);
        if value < minimum || value > Rational::ONE {
            return Err(ValueError::OutsideBipolarRange(value));
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> Rational {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueError {
    OutsideUnitRange(Rational),
    OutsideBipolarRange(Rational),
}

impl fmt::Display for ValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideUnitRange(value) => {
                write!(formatter, "value must be between 0 and 1, got {value}")
            }
            Self::OutsideBipolarRange(value) => {
                write!(formatter, "value must be between -1 and 1, got {value}")
            }
        }
    }
}

impl Error for ValueError {}

#[cfg(test)]
mod tests {
    use super::{BipolarValue, UnitValue, ValueError};
    use crate::Rational;

    #[test]
    fn velocity_accepts_exact_fraction() {
        let velocity =
            UnitValue::new(Rational::new(4, 5).expect("valid fraction")).expect("inside range");
        assert_eq!(velocity.get(), Rational::new(4, 5).expect("valid fraction"));
    }

    #[test]
    fn pan_rejects_values_past_the_right_edge() {
        let value = Rational::new(11, 10).expect("valid fraction");
        assert_eq!(
            BipolarValue::new(value),
            Err(ValueError::OutsideBipolarRange(value))
        );
    }
}
