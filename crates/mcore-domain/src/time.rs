use crate::ClockId;
use std::cmp::Ordering;
use std::error::Error;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RationalError {
    ZeroDenominator,
    DivisionByZero,
    Overflow,
}

impl fmt::Display for RationalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDenominator => write!(formatter, "rational denominator must not be zero"),
            Self::DivisionByZero => write!(formatter, "cannot divide by zero"),
            Self::Overflow => write!(formatter, "exact rational value exceeds its storage range"),
        }
    }
}

impl Error for RationalError {}

/// An exact reduced fraction.
///
/// MCORE uses this type for musical positions, durations, tempo values, and
/// cents. Conversion to floating point is allowed only at an output boundary.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rational {
    numerator: i64,
    denominator: u64,
}

impl Rational {
    pub const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };

    pub const ONE: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    pub fn new(numerator: i64, denominator: u64) -> Result<Self, RationalError> {
        Self::from_wide(i128::from(numerator), u128::from(denominator))
    }

    pub const fn from_integer(value: i64) -> Self {
        Self {
            numerator: value,
            denominator: 1,
        }
    }

    pub const fn numerator(self) -> i64 {
        self.numerator
    }

    pub const fn denominator(self) -> u64 {
        self.denominator
    }

    pub const fn is_zero(self) -> bool {
        self.numerator == 0
    }

    pub const fn is_positive(self) -> bool {
        self.numerator > 0
    }

    pub const fn is_negative(self) -> bool {
        self.numerator < 0
    }

    pub fn checked_add(self, other: Self) -> Result<Self, RationalError> {
        let common = gcd_u64(self.denominator, other.denominator);
        let left_factor = other.denominator / common;
        let right_factor = self.denominator / common;
        let left = i128::from(self.numerator)
            .checked_mul(i128::from(left_factor))
            .ok_or(RationalError::Overflow)?;
        let right = i128::from(other.numerator)
            .checked_mul(i128::from(right_factor))
            .ok_or(RationalError::Overflow)?;
        let numerator = left.checked_add(right).ok_or(RationalError::Overflow)?;
        let denominator = u128::from(self.denominator)
            .checked_mul(u128::from(left_factor))
            .ok_or(RationalError::Overflow)?;

        Self::from_wide(numerator, denominator)
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, RationalError> {
        let common = gcd_u64(self.denominator, other.denominator);
        let left_factor = other.denominator / common;
        let right_factor = self.denominator / common;
        let left = i128::from(self.numerator)
            .checked_mul(i128::from(left_factor))
            .ok_or(RationalError::Overflow)?;
        let right = i128::from(other.numerator)
            .checked_mul(i128::from(right_factor))
            .ok_or(RationalError::Overflow)?;
        let numerator = left.checked_sub(right).ok_or(RationalError::Overflow)?;
        let denominator = u128::from(self.denominator)
            .checked_mul(u128::from(left_factor))
            .ok_or(RationalError::Overflow)?;

        Self::from_wide(numerator, denominator)
    }

    pub fn checked_mul(self, other: Self) -> Result<Self, RationalError> {
        let numerator = i128::from(self.numerator)
            .checked_mul(i128::from(other.numerator))
            .ok_or(RationalError::Overflow)?;
        let denominator = u128::from(self.denominator)
            .checked_mul(u128::from(other.denominator))
            .ok_or(RationalError::Overflow)?;

        Self::from_wide(numerator, denominator)
    }

    pub fn checked_div(self, other: Self) -> Result<Self, RationalError> {
        if other.is_zero() {
            return Err(RationalError::DivisionByZero);
        }

        let mut numerator = i128::from(self.numerator)
            .checked_mul(i128::from(other.denominator))
            .ok_or(RationalError::Overflow)?;
        if other.is_negative() {
            numerator = numerator.checked_neg().ok_or(RationalError::Overflow)?;
        }
        let denominator = u128::from(self.denominator)
            .checked_mul(u128::from(other.numerator.unsigned_abs()))
            .ok_or(RationalError::Overflow)?;

        Self::from_wide(numerator, denominator)
    }

    pub fn to_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }

    fn from_wide(numerator: i128, denominator: u128) -> Result<Self, RationalError> {
        if denominator == 0 {
            return Err(RationalError::ZeroDenominator);
        }
        if numerator == 0 {
            return Ok(Self::ZERO);
        }

        let divisor = gcd_u128(numerator.unsigned_abs(), denominator);
        let numerator = numerator / i128::try_from(divisor).map_err(|_| RationalError::Overflow)?;
        let denominator = denominator / divisor;

        Ok(Self {
            numerator: i64::try_from(numerator).map_err(|_| RationalError::Overflow)?,
            denominator: u64::try_from(denominator).map_err(|_| RationalError::Overflow)?,
        })
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        let left = i128::from(self.numerator) * i128::from(other.denominator);
        let right = i128::from(other.numerator) * i128::from(self.denominator);
        left.cmp(&right)
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denominator == 1 {
            write!(formatter, "{}", self.numerator)
        } else {
            write!(formatter, "{}/{}", self.numerator, self.denominator)
        }
    }
}

const fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

const fn gcd_u128(mut left: u128, mut right: u128) -> u128 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TimeUnit {
    Beats,
    Cycles,
    Seconds,
    Samples,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MusicalTime {
    clock: ClockId,
    value: Rational,
    unit: TimeUnit,
}

impl MusicalTime {
    pub const fn new(clock: ClockId, value: Rational, unit: TimeUnit) -> Self {
        Self { clock, value, unit }
    }

    pub fn clock(&self) -> &ClockId {
        &self.clock
    }

    pub const fn value(&self) -> Rational {
        self.value
    }

    pub const fn unit(&self) -> TimeUnit {
        self.unit
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MusicalDuration {
    value: Rational,
    unit: TimeUnit,
}

impl MusicalDuration {
    pub fn new(value: Rational, unit: TimeUnit) -> Result<Self, TimeError> {
        if !value.is_positive() {
            return Err(TimeError::NonPositiveDuration(value));
        }
        Ok(Self { value, unit })
    }

    pub const fn value(self) -> Rational {
        self.value
    }

    pub const fn unit(self) -> TimeUnit {
        self.unit
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tempo {
    beats_per_minute: Rational,
}

impl Tempo {
    pub fn new(beats_per_minute: Rational) -> Result<Self, TimeError> {
        if !beats_per_minute.is_positive() {
            return Err(TimeError::NonPositiveTempo(beats_per_minute));
        }
        Ok(Self { beats_per_minute })
    }

    pub const fn beats_per_minute(self) -> Rational {
        self.beats_per_minute
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeError {
    NonPositiveDuration(Rational),
    NonPositiveTempo(Rational),
}

impl fmt::Display for TimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonPositiveDuration(value) => {
                write!(formatter, "duration must be positive, got {value}")
            }
            Self::NonPositiveTempo(value) => {
                write!(formatter, "tempo must be positive, got {value}")
            }
        }
    }
}

impl Error for TimeError {}

#[cfg(test)]
mod tests {
    use super::{MusicalTime, Rational, RationalError, TimeUnit};
    use crate::ClockId;

    #[test]
    fn fractions_are_reduced_without_losing_exactness() {
        assert_eq!(
            Rational::new(2, 6).expect("valid fraction"),
            Rational::new(1, 3).expect("valid fraction")
        );
    }

    #[test]
    fn unrelated_tuplet_grids_add_exactly() {
        let third = Rational::new(1, 3).expect("valid fraction");
        let fifth = Rational::new(1, 5).expect("valid fraction");
        assert_eq!(
            third.checked_add(fifth).expect("sum fits"),
            Rational::new(8, 15).expect("valid fraction")
        );
    }

    #[test]
    fn comparison_uses_integer_arithmetic() {
        let almost_one =
            Rational::new(i64::MAX - 1, i64::MAX as u64).expect("large fraction must fit");
        assert!(almost_one < Rational::ONE);
    }

    #[test]
    fn event_time_keeps_its_original_basis_and_clock() {
        let clock = ClockId::parse("clock:five-against-seven").expect("valid id");
        let time = MusicalTime::new(
            clock.clone(),
            Rational::new(2, 5).expect("valid fraction"),
            TimeUnit::Cycles,
        );
        assert_eq!(time.clock(), &clock);
        assert_eq!(time.unit(), TimeUnit::Cycles);
    }

    #[test]
    fn division_by_zero_is_rejected() {
        assert_eq!(
            Rational::ONE.checked_div(Rational::ZERO),
            Err(RationalError::DivisionByZero)
        );
    }
}
